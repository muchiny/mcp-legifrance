//! Page de résultats de `/search` vers `SearchPage` (04 §9.1 c, d, i ; §9.2 ; 03 §4.1).
//!
//! Chaque résultat est lu par son premier titre. Un résultat dont l'identifiant est absent,
//! invalide ou d'un autre fond que celui interrogé est écarté et compté (`dropped_hits`) : il
//! n'est lu ni plus loin ni propagé en erreur, et son suffixe n'est pas compté. Le suffixe de
//! version `_JJ-MM-AAAA` d'un `LEGITEXT` donne `version_start` ; celui d'un autre identifiant
//! retenu (résultat, `cid`, article d'un extrait) est retiré et compté. Hors `LODA` et `CODE`, le
//! `cid` fait l'URL de la citation : un `cid` d'une autre famille que le résultat est omis.
//! L'origine (`origin`) est contrôlée sans jamais écarter un résultat. Les textes courts passent
//! par `clean_field`, qui retire balises `<mark>` et caractères invisibles sans les compter (D17).
//!
//! La date, l'extrait et les articles d'un résultat ne sont lus qu'après son rejet éventuel.
//! La date est la première non nulle et hors sentinelle de `date`, `datePublication` puis
//! `dateSignature` (E-26) ; une date illisible est la seule erreur d'un résultat (`Decode`, chemin
//! du champ). L'extrait est le texte du résultat, à défaut le premier passage du premier extrait
//! utilisable. Les articles (`CODE` et `KALI`) viennent des extraits des sections.
//!
//! Aucune valeur du corps n'est journalisée ni propagée : toute erreur du domaine devient `None`,
//! sauf une date illisible, dont seul le chemin du champ est nommé.

use lf_application::ports::CorpusError;
use lf_domain::contract::Idcc;
use lf_domain::date::CivilDate;
use lf_domain::entity::{CodeArticleRef, SearchHit, SearchPage, Snippet};
use lf_domain::fond::{Fond, PaginationMode};
use lf_domain::id::{ArticleId, DocumentId};
use lf_domain::search::SearchQuery;
use lf_domain::status::status_of;
use lf_domain::text::{clean_field, flatten_whitespace};

use super::dates::first_civil;
use super::rules::{check_origin, note_suffix, restore_capped_title, suffix_start};
use super::{Diagnostics, Field, endpoint};
use crate::dto::search::{SearchExtractDto, SearchResponseDto, SearchResultDto, SearchSectionDto};
use crate::memo::received_mode;

/// Page de résultats de `query`, sans le mode de pagination reçu (tests seulement : la production
/// passe par [`search_page_with_mode`]).
///
/// Équivaut à [`search_page_with_mode`] dont on ignore le mode.
///
/// # Errors
///
/// Voir [`search_page_with_mode`].
#[cfg(test)]
pub(crate) fn search_page(
    dto: SearchResponseDto,
    query: &SearchQuery,
    diags: &mut Diagnostics,
) -> Result<SearchPage, CorpusError> {
    search_page_with_mode(dto, query, diags).map(|(page, _)| page)
}

/// Page de résultats de `query` et `typePagination` reconnu de la réponse (`None` s'il est
/// absent ou inconnu).
///
/// Exception documentée à la règle « un mapper ne journalise rien » (04 §9.3, D18) : la lecture
/// de `typePagination` est déléguée à `memo::received_mode`, qui émet un seul `warn!`
/// (`unknown typePagination in PISTE response`, avec la seule longueur de la valeur) quand la
/// valeur est inconnue ; c'est le seul journal d'un mapper. L'appelant reçoit le mode par le
/// retour et ne relit pas `typePagination`, sinon le `warn!` serait émis deux fois.
///
/// # Errors
///
/// [`CorpusError::Decode`] (`/search: results: more results than page size`) si la réponse porte
/// plus de résultats que la taille de page demandée ; les compteurs ne sont alors pas touchés.
/// Aussi `Decode` (`/search: results[].<champ>: unreadable date`) si la date d'un résultat
/// retenu est illisible.
pub(crate) fn search_page_with_mode(
    dto: SearchResponseDto,
    query: &SearchQuery,
    diags: &mut Diagnostics,
) -> Result<(SearchPage, Option<PaginationMode>), CorpusError> {
    dto.ensure_fits(endpoint::SEARCH, query.page_size())?;
    let fond = query.fond();
    let mut hits = Vec::with_capacity(dto.results.len());
    let mut dropped: u32 = 0;
    for result in dto.results {
        if let Some(hit) = map_hit(&result, fond, diags)? {
            hits.push(hit);
        } else {
            diags.note_dropped_hit();
            dropped = dropped.saturating_add(1);
        }
    }
    let received = received_mode(dto.type_pagination.as_deref());
    let page = SearchPage::new(
        fond,
        query.text().as_str(),
        dto.total_result_number,
        dto.total_article_result_number,
        hits,
        dropped,
        received.unwrap_or_default(),
    );
    Ok((page, received))
}

/// Résultat de `result` pour `fond`, ou `None` s'il est écarté.
///
/// L'identifiant est lu d'abord : un résultat écarté n'est jamais lu plus loin, pas même sa date.
/// Les textes courts n'ont pas d'erreur possible (`clean_field`, `status_of` et `Idcc::parse`
/// rendent `None`) ; seule une date illisible est une erreur.
///
/// # Errors
///
/// [`CorpusError::Decode`] si une date lue du résultat retenu est illisible.
fn map_hit(
    result: &SearchResultDto,
    fond: Fond,
    diags: &mut Diagnostics,
) -> Result<Option<SearchHit>, CorpusError> {
    let title = result.titles.first();
    let Some(mut hit) = start_hit(fond, title.and_then(|title| title.id.as_deref()), diags) else {
        return Ok(None);
    };
    check_origin(result.origin.as_deref(), hit.id.as_str(), diags);
    hit.cid = hit_cid(fond, &hit.id, title.and_then(|title| title.cid.as_deref()), diags);
    hit.title = restore_capped_title(fond, title.and_then(|title| title.title.as_deref()))
        .map(|title| flatten_whitespace(&title));
    hit.nature = clean_field(result.nature.as_deref());
    hit.etat = status_of(result.etat.as_deref(), None);
    hit.idcc = result.idcc.as_deref().and_then(Idcc::parse);
    hit.raison_sociale = clean_field(result.raison_sociale.as_deref());
    hit.date = hit_date(result, diags)?;
    hit.snippet = hit_snippet(result);
    hit.articles = hit_articles(fond, &result.sections, diags);
    Ok(Some(hit))
}

/// Date `date` du résultat.
const DATE: Field = Field { endpoint: endpoint::SEARCH, path: "results[].date" };
/// Date de publication du résultat.
const DATE_PUBLICATION: Field =
    Field { endpoint: endpoint::SEARCH, path: "results[].datePublication" };
/// Date de signature du résultat.
const DATE_SIGNATURE: Field = Field { endpoint: endpoint::SEARCH, path: "results[].dateSignature" };

/// Première date civile du résultat : `date`, `datePublication`, puis `dateSignature`.
///
/// Un champ absent ou à sentinelle est sauté ; les champs suivant la première date ne sont pas lus.
///
/// # Errors
///
/// [`CorpusError::Decode`] (`unreadable date`) du premier champ lu qui est illisible.
fn hit_date(
    result: &SearchResultDto,
    diags: &mut Diagnostics,
) -> Result<Option<CivilDate>, CorpusError> {
    first_civil(
        &[
            (DATE, result.date.as_ref()),
            (DATE_PUBLICATION, result.date_publication.as_ref()),
            (DATE_SIGNATURE, result.date_signature.as_ref()),
        ],
        diags,
    )
}

/// Extrait du résultat : son texte, à défaut le premier passage d'un extrait de section.
///
/// Un texte vide après nettoyage laisse la main aux extraits.
fn hit_snippet(result: &SearchResultDto) -> Option<Snippet> {
    result.text.as_deref().and_then(Snippet::new).or_else(|| extract_snippet(&result.sections))
}

/// Premier extrait utilisable des `sections` : le premier passage (`values`) de chaque extrait
/// est essayé dans l'ordre, les suivants ne sont jamais lus.
fn extract_snippet(sections: &[SearchSectionDto]) -> Option<Snippet> {
    sections
        .iter()
        .flat_map(|section| &section.extracts)
        .filter_map(|extract| extract.values.first())
        .find_map(|value| Snippet::new(value))
}

/// Articles trouvés dans les `sections`, dans l'ordre : seuls ceux du bon couple fond et famille
/// d'identifiant sont gardés, et le suffixe retiré de chaque article gardé est compté dans `diags`.
fn hit_articles(
    fond: Fond,
    sections: &[SearchSectionDto],
    diags: &mut Diagnostics,
) -> Vec<CodeArticleRef> {
    sections
        .iter()
        .flat_map(|section| &section.extracts)
        .filter_map(|extract| article_ref(fond, extract, diags))
        .collect()
}

/// Référence d'article d'un extrait, ou `None` si l'extrait n'en désigne pas un pour `fond`.
///
/// Un `CODE` ne garde que les `LEGIARTI` et leur numéro nettoyé ; un `KALI` que les `KALIARTI`,
/// sans numéro (texte libre non fiable). Tout autre fond n'a pas d'articles. L'extrait de
/// l'article est son premier passage, à défaut vide. Le suffixe de version retiré de
/// l'identifiant n'est compté (`note_suffix`) que pour un article gardé.
fn article_ref(
    fond: Fond,
    extract: &SearchExtractDto,
    diags: &mut Diagnostics,
) -> Option<CodeArticleRef> {
    let raw_id = extract.id.as_deref()?;
    let article_id = ArticleId::parse(raw_id).ok()?;
    let num = match (fond, &article_id) {
        (Fond::Code, ArticleId::Legi(_)) => clean_field(extract.num.as_deref()),
        (Fond::Kali, ArticleId::Kali(_)) => None,
        _ => return None,
    };
    note_suffix(raw_id, article_id.as_str(), diags);
    let raw = extract.values.first().map_or("", String::as_str);
    Some(CodeArticleRef::new(article_id, num, raw))
}

/// Résultat vide de `fond` pour l'identifiant brut `raw_id`, ou `None` s'il est écarté.
///
/// L'identifiant est lu par le domaine (casse, blancs et suffixe tolérés) puis rapproché du fond
/// par `SearchHit::new` ; la date du suffixe d'un `LEGITEXT` devient `version_start`. Le suffixe
/// retiré n'est compté (`note_suffix`) que pour un résultat retenu : celui d'un résultat écarté
/// désigne un identifiant jamais employé. Toute erreur du domaine devient `None` : sa valeur
/// n'est ni gardée ni journalisée.
fn start_hit(fond: Fond, raw_id: Option<&str>, diags: &mut Diagnostics) -> Option<SearchHit> {
    let raw = raw_id?;
    let id = DocumentId::parse(raw).ok()?;
    let hit = SearchHit::new(fond, id, suffix_start(raw)).ok()?;
    note_suffix(raw, hit.id.as_str(), diags);
    Some(hit)
}

/// Identifiant chronologique d'un résultat retenu de `fond` et d'identifiant `id`.
///
/// Un `cid` illisible laisse le résultat sans `cid` : il ne l'écarte pas. Là où le contrat de
/// citation fait du `cid` la clé de l'URL ([`cid_keys_the_url`]), un `cid` d'une autre famille
/// que `id` est omis : il désignerait une autre route (écart à D19, plan 2f). Le suffixe retiré
/// d'un `cid` gardé est compté dans `diags`.
fn hit_cid(
    fond: Fond,
    id: &DocumentId,
    raw: Option<&str>,
    diags: &mut Diagnostics,
) -> Option<DocumentId> {
    let raw = raw?;
    let cid = DocumentId::parse(raw).ok().filter(|cid| cid_fits(fond, id, cid))?;
    note_suffix(raw, cid.as_str(), diags);
    Some(cid)
}

/// Vrai si le contrat de citation d'un résultat de `fond` prend son `cid` comme clé de l'URL : tous
/// les fonds sauf `LODA` et `CODE`, dont l'URL suit l'identifiant du résultat
/// (`SearchHit::contract`).
fn cid_keys_the_url(fond: Fond) -> bool {
    !matches!(fond, Fond::Loda | Fond::Code)
}

/// Vrai si `cid` peut rester le `cid` d'un résultat de `fond` d'identifiant `id` : toujours si
/// l'URL ne le lit pas, sinon seulement s'il est de la famille de `id`.
fn cid_fits(fond: Fond, id: &DocumentId, cid: &DocumentId) -> bool {
    !cid_keys_the_url(fond) || cid.prefix() == id.prefix()
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use lf_domain::contract::Citable;
    use lf_domain::date::CivilDate;
    use lf_domain::entity::{CodeArticleRef, Snippet};
    use lf_domain::fond::PaginationMode;
    use lf_domain::search::{MatchMode, PageSize, QueryText};
    use lf_domain::status::LegalStatus;
    use lf_domain::text::encoding::repair_latin1_mojibake;
    use serde_json::{Value, json};
    use tracing::Level;

    use super::*;
    use crate::dto::de::RawDate;
    use crate::dto::decode::decode;
    use crate::dto::search::SearchSectionDto;
    use crate::map::fixtures::{self, d};
    use crate::testing::capture_at;

    /// Requête de `fond` sur « responsabilité civile », page 1, de taille `page_size`.
    fn query(fond: Fond, page_size: u32) -> SearchQuery {
        query_of(fond, "responsabilité civile", page_size)
    }

    /// Requête de `fond` sur `text`, page 1, de taille `page_size`.
    fn query_of(fond: Fond, text: &str, page_size: u32) -> SearchQuery {
        SearchQuery::new(
            fond,
            QueryText::parse(text).unwrap(),
            NonZeroU32::new(1).unwrap(),
            PageSize::new(page_size).unwrap(),
            MatchMode::Any,
            None,
            None,
        )
        .unwrap()
    }

    /// `json` lu comme le fait la production.
    fn dto(json: &str) -> SearchResponseDto {
        decode(json, "/search").unwrap()
    }

    /// Page de `json` pour `fond` (taille de page 100) et les compteurs relevés.
    fn page_of(fond: Fond, json: &str) -> (SearchPage, Diagnostics) {
        let mut diags = Diagnostics::default();
        let page = search_page(dto(json), &query(fond, 100), &mut diags).unwrap();
        (page, diags)
    }

    /// Page d'un seul résultat `result` en LODA.
    fn loda_hit(result: &Value) -> SearchHit {
        let json = json!({ "results": [result] }).to_string();
        let (mut page, _) = page_of(Fond::Loda, &json);
        assert_eq!(page.hits.len(), 1, "{json}");
        page.hits.remove(0)
    }

    /// Résultat LODA valide de titre `titles[0]` complété par `extra`.
    fn loda_result(extra: &Value) -> Value {
        let mut result = json!({ "titles": [{ "id": "LEGITEXT000006070721" }] });
        for (key, value) in extra.as_object().unwrap() {
            result[key] = value.clone();
        }
        result
    }

    /// Relevé de la page 9901 à 10000 de `JURI` : le hit `JURITEXT000027366470` a un titre coupé
    /// à 256 caractères par l'amont, au milieu d'un numéro de pourvoi (« 11-19. »).
    const JURI_CAPPED_PAGE: &str =
        include_str!("../../tests/fixtures/recorded/search/pagination/juri-9901-10000.json");
    /// Relevé de `CONSTIT` dont deux titres légitimes font 256 caractères.
    const CONSTIT_256_PAGE: &str =
        include_str!("../../tests/fixtures/recorded/search/identifiants/search-CONSTIT-100.json");

    /// Titre du hit `id` de la page `json` de `fond`.
    fn title_of(fond: Fond, json: &str, id: &str) -> String {
        let (page, _) = page_of(fond, json);
        let hit = page.hits.into_iter().find(|hit| hit.id.as_str() == id).unwrap();
        hit.title.unwrap()
    }

    /// L3-05 voisin, L3-06 (search-4) : un titre JURI de 256 caractères est coupé par l'amont ;
    /// le dernier jeton partiel disparaît et une marque est ajoutée.
    #[test]
    fn a_juri_title_cut_at_256_loses_its_partial_token() {
        let title = title_of(Fond::Juri, JURI_CAPPED_PAGE, "JURITEXT000027366470");
        assert!(title.ends_with(" 11-19.130 …"), "{title}");
        assert!(!title.contains("11-19. "), "{title}");
    }

    /// Relevé C15 : recherche CNIL dont un titre porte des sauts de ligne.
    const CNIL_C15_PAGE: &str = include_str!(
        "../../tests/fixtures/recorded/search/c101/C15-cnil-search-protection-donnees-2021.json"
    );
    /// Relevé C15 : recherche ACCO « télétravail » dont les extraits portent des sauts de ligne.
    const ACCO_C15_PAGE: &str =
        include_str!("../../tests/fixtures/recorded/search/c101/C15-acco-search-teletravail.json");

    /// L3-07 (search-15) : le titre de CNILTEXT000044033275, relevé sur trois lignes, tient sur une
    /// ligne (et suit donc la citation repliée).
    #[test]
    fn hit_title_is_one_line() {
        let title = title_of(Fond::Cnil, CNIL_C15_PAGE, "CNILTEXT000044033275");
        assert!(!title.contains('\n'), "{title:?}");
        assert!(title.ends_with("(rectificatif) (demande d’approbation n° 20005213)"), "{title:?}");
    }

    /// Les extraits ACCO relevés (les 4 portent des sauts de ligne dans le relevé) tiennent sur une ligne.
    #[test]
    fn acco_snippets_are_one_line() {
        let (page, _) = page_of(Fond::Acco, ACCO_C15_PAGE);
        let mut seen = 0_usize;
        for hit in page.hits {
            seen += 1;
            let snippet = hit.snippet.expect("extrait");
            assert!(!snippet.as_str().contains(['\n', '\r', '\t']), "{snippet:?}");
        }
        assert_eq!(seen, 4, "extraits relevés");
    }

    /// Relevé C17 : recherche CONSTIT, champ ALL, exacte « 2010-14 », page 1 de taille 10.
    const CONSTIT_C17_PAGE: &str = include_str!(
        "../../tests/fixtures/recorded/search/c101/C17-constit-all-exacte-2010-14.json"
    );

    /// V-154 (relevé C17) : la recherche plein texte exacte « 2010-14 » ne renvoie pas la décision
    /// jointe 2010-14/22 QPC (CONSTEXT000022762681) mais un seul résultat sans rapport, la
    /// décision 2015-4948 SEN, dont le texte cite la loi du pays n° 2010-14.
    #[test]
    fn the_joined_decision_is_absent_from_the_full_text_search_of_its_first_number() {
        let (page, diags) = page_of(Fond::Constit, CONSTIT_C17_PAGE);
        assert_eq!(diags, Diagnostics::default());
        assert_eq!((page.hits.len(), page.dropped), (1, 0));
        let hit = &page.hits[0];
        assert_eq!(hit.id.as_str(), "CONSTEXT000031554429");
        assert_eq!(
            hit.title.as_deref(),
            Some("Décision 2015-4948 SEN - 19 novembre 2015 - Polynésie française - Rejet")
        );
        assert!(page.hits.iter().all(|hit| hit.id.as_str() != "CONSTEXT000022762681"));
    }

    /// U11 (verify_citations-2) : le titre d'une décision du Conseil d'État à numéros joints, tel
    /// que PISTE le rend (deux numéros séparés par une espace, mention du Lebon), traverse le
    /// mapping de `/search` sans perdre un numéro ; les blancs de mise en page (espace insécable,
    /// saut de ligne) se replient en une espace. Réponse construite à la main d'après les titres
    /// relevés en production le 2026-11-02 : elle ne prouve pas la forme amont.
    #[test]
    fn a_joined_ce_title_survives_the_search_mapping() {
        let json = json!({
            "results": [{
                "titles": [{
                    "id": "CETATEXT000008000361",
                    "cid": "CETATEXT000008000361",
                    "title": "Conseil d'Etat, Assemblée,\n du 5 mars 1999, 194658\u{a0}196116, publié au recueil Lebon",
                }],
                "text": "Le <mark>194658</mark> est joint au 196116.",
                "origin": "CETAT",
            }]
        })
        .to_string();
        let mut diags = Diagnostics::default();
        let query = query_of(Fond::Cetat, "194658", 10);
        let page = search_page(dto(&json), &query, &mut diags).unwrap();
        assert_eq!(diags, Diagnostics::default());
        assert_eq!(page.hits.len(), 1);
        assert_eq!(
            page.hits[0].title.as_deref(),
            Some(
                "Conseil d'Etat, Assemblée, du 5 mars 1999, 194658 196116, publié au recueil Lebon"
            )
        );
        assert_eq!(page.hits[0].id.as_str(), "CETATEXT000008000361");
    }

    /// Jumeau : un titre déjà sur une ligne est inchangé ; les blancs multiples et les sauts de
    /// ligne d'un titre LODA se replient en une espace.
    #[test]
    fn a_one_line_title_is_unchanged_and_blank_runs_are_folded() {
        let one = loda_hit(
            &json!({ "titles": [{ "id": "LEGITEXT000006070721", "title": "LOI n° 1 (2)" }] }),
        );
        assert_eq!(one.title.as_deref(), Some("LOI n° 1 (2)"));
        let many = loda_hit(
            &json!({ "titles": [{ "id": "LEGITEXT000006070721", "title": "LOI n° 1\n\n(2)" }] }),
        );
        assert_eq!(many.title.as_deref(), Some("LOI n° 1 (2)"));
    }

    /// Jumeau : un titre CONSTIT de 256 caractères est légitime et reste tel quel.
    #[test]
    fn a_constit_title_of_256_characters_is_left_alone() {
        for id in ["CONSTEXT000051347309", "CONSTEXT000053915381"] {
            let title = title_of(Fond::Constit, CONSTIT_256_PAGE, id);
            assert_eq!(title.chars().count(), 256, "{id}");
            assert!(!title.ends_with('…'), "{id}");
        }
    }

    #[test]
    fn results_beyond_the_page_size_are_a_decode_error() {
        let two = r#"{"results":[{},{}]}"#;
        let three = r#"{"results":[{},{},{}]}"#;
        let mut diags = Diagnostics::default();
        assert!(search_page(dto(two), &query(Fond::Juri, 2), &mut diags).is_ok());
        let mut diags = Diagnostics::default();
        assert_eq!(
            search_page(dto(three), &query(Fond::Juri, 2), &mut diags),
            Err(CorpusError::Decode {
                detail: "/search: results: more results than page size".into()
            })
        );
        assert_eq!(diags, Diagnostics::default());
    }

    #[test]
    fn invalid_hit_is_dropped_and_counted() {
        let json = json!({
            "totalResultNumber": 50,
            "results": [
                { "titles": [{ "id": "JURITEXT000051743650", "title": "Un" }] },
                { "titles": [{ "id": "CNILTEXT000053352643" }] },
                { "titles": [] },
                { "titles": [{ "id": "JURITEXT12" }] },
                { "titles": [{
                    "id": " juritext000048465611_01-01-2000 ",
                    "title": "Suffixe toléré"
                }] },
                { "titles": [{ "id": "JURITEXT000048465611_31-02-2000" }] },
                { "titles": [{ "title": "Sans id" }] },
            ]
        })
        .to_string();
        let (page, diags) = page_of(Fond::Juri, &json);
        let kept: Vec<_> = page
            .hits
            .iter()
            .map(|hit| (hit.id.as_str(), hit.title.as_deref(), hit.version_start))
            .collect();
        assert_eq!(
            kept,
            [
                ("JURITEXT000051743650", Some("Un"), None),
                ("JURITEXT000048465611", Some("Suffixe toléré"), None),
            ]
        );
        assert_eq!(page.dropped, 5);
        assert_eq!(page.total, 50);
        assert_eq!(
            diags,
            Diagnostics { dropped_hits: 5, upstream_suffix_stripped: 1, ..Diagnostics::default() }
        );
    }

    #[test]
    fn a_dropped_hit_is_not_read_further() {
        let json = r#"{"results":[{"titles":[{"id":"CNILTEXT000053352643"}],"date":"hier",
            "origin":"JURI","idcc":"12a"}]}"#;
        let (page, diags) = page_of(Fond::Juri, json);
        assert_eq!((page.hits.len(), page.dropped), (0, 1));
        assert_eq!(diags, Diagnostics { dropped_hits: 1, ..Diagnostics::default() });

        // Le suffixe d'un résultat écarté n'est pas compté : l'identifiant n'est jamais employé.
        let json = r#"{"results":[{"titles":[{"id":"CNILTEXT000053352643_08-01-2026"}]}]}"#;
        let (page, diags) = page_of(Fond::Juri, json);
        assert_eq!((page.hits.len(), page.dropped), (0, 1));
        assert_eq!(diags, Diagnostics { dropped_hits: 1, ..Diagnostics::default() });
    }

    /// Page JURI d'un seul résultat `JURITEXT000051743650` de `cid` donné.
    fn juri_with_cid(cid: &str) -> (SearchPage, Diagnostics) {
        let json = json!({ "results": [{
            "titles": [{ "id": "JURITEXT000051743650", "cid": cid }]
        }] });
        page_of(Fond::Juri, &json.to_string())
    }

    #[test]
    fn a_cid_of_another_family_is_dropped_where_it_keys_the_url() {
        let (page, diags) = juri_with_cid("JORFTEXT000033202746");
        assert_eq!(page.hits[0].cid, None);
        assert_eq!(
            page.hits[0].contract().source_url.as_str(),
            "https://www.legifrance.gouv.fr/juri/id/JURITEXT000051743650"
        );
        assert_eq!(diags, Diagnostics::default());

        // Écarté, son suffixe n'est pas compté ; retenu, il l'est.
        let (page, diags) = juri_with_cid("JORFTEXT000033202746_08-10-2016");
        assert_eq!((page.hits[0].cid.as_ref(), diags), (None, Diagnostics::default()));
        let (page, diags) = juri_with_cid("juritext000051743650_01-01-2020");
        assert_eq!(page.hits[0].cid, Some(doc_id("JURITEXT000051743650")));
        assert_eq!(diags, Diagnostics { upstream_suffix_stripped: 1, ..Diagnostics::default() });

        // LODA et CODE gardent leur cid : leur URL suit l'identifiant du résultat.
        for (fond, id, cid) in [
            (Fond::Loda, "LEGITEXT000033205014", "JORFTEXT000033202746_08-10-2016"),
            (Fond::Code, "LEGITEXT000006070721", "LEGITEXT000006070721"),
        ] {
            let json = json!({ "results": [{ "titles": [{ "id": id, "cid": cid }] }] });
            let (page, diags) = page_of(fond, &json.to_string());
            assert_eq!(page.hits[0].cid, DocumentId::parse(cid).ok(), "{fond:?}");
            let stripped = u32::from(cid.contains('_'));
            assert_eq!(diags.upstream_suffix_stripped, stripped, "{fond:?}");
        }
    }

    #[test]
    fn a_kept_article_suffix_is_counted_and_a_dropped_one_is_not() {
        let json = json!({ "results": [{
            "titles": [{ "id": "LEGITEXT000006070721" }],
            "sections": [{ "extracts": [
                { "id": "LEGIARTI000006419290_01-01-2020" },
                { "id": "KALIARTI000005805295_01-01-2020" },
                { "id": "LEGIARTI000006419288" },
            ] }],
        }] });
        let (page, diags) = page_of(Fond::Code, &json.to_string());
        let ids: Vec<&str> =
            page.hits[0].articles.iter().map(|article| article.article_id.as_str()).collect();
        assert_eq!(ids, ["LEGIARTI000006419290", "LEGIARTI000006419288"]);
        assert_eq!(diags, Diagnostics { upstream_suffix_stripped: 1, ..Diagnostics::default() });

        let json = json!({ "results": [{
            "titles": [{ "id": "KALITEXT000005661929" }],
            "sections": [{ "extracts": [
                { "id": "LEGIARTI000006419290_01-01-2020" },
                { "id": "KALIARTI000005805295_01-01-2020" },
            ] }],
        }] });
        let (page, diags) = page_of(Fond::Kali, &json.to_string());
        let ids: Vec<&str> =
            page.hits[0].articles.iter().map(|article| article.article_id.as_str()).collect();
        assert_eq!(ids, ["KALIARTI000005805295"]);
        assert_eq!(diags, Diagnostics { upstream_suffix_stripped: 1, ..Diagnostics::default() });
    }

    #[test]
    fn dropped_hits_accumulate_in_the_diagnostics() {
        let json = r#"{"results":[{"titles":[{"id":"x"}]},{}]}"#;
        let mut diags = Diagnostics { dropped_hits: 5, ..Diagnostics::default() };
        let page = search_page(dto(json), &query(Fond::Juri, 10), &mut diags).unwrap();
        assert_eq!(page.dropped, 2);
        assert_eq!(diags.dropped_hits, 7);
    }

    #[test]
    fn degenerate_responses_map_without_panic() {
        for json in ["{}", r#"{"results":null}"#, r#"{"results":[]}"#] {
            let (page, diags) = page_of(Fond::Loda, json);
            assert_eq!(page.hits, [], "{json}");
            assert_eq!((page.total, page.total_articles, page.dropped), (0, None, 0), "{json}");
            assert_eq!(page.pagination, PaginationMode::Defaut, "{json}");
            assert_eq!(diags, Diagnostics::default(), "{json}");
        }
        for json in [
            r#"{"results":[{}]}"#,
            r#"{"results":[{"titles":[{}]}]}"#,
            r#"{"results":[{"titles":[{"id":""}]}]}"#,
            r#"{"results":[{"titles":[{"id":"   "}]}]}"#,
        ] {
            let (page, diags) = page_of(Fond::Loda, json);
            assert_eq!((page.hits.len(), page.dropped, diags.dropped_hits), (0, 1, 1), "{json}");
        }
    }

    #[test]
    fn start_hit_checks_the_family_of_the_fond() {
        for fond in Fond::ALL {
            let mut diags = Diagnostics::default();
            let own = format!("{}000012345678", fond.hit_prefix());
            let hit = start_hit(fond, Some(&own), &mut diags).unwrap();
            assert_eq!((hit.fond, hit.id.as_str()), (fond, own.as_str()));
            let other = Fond::ALL.iter().find(|f| f.hit_prefix() != fond.hit_prefix()).unwrap();
            let foreign = format!("{}000012345678", other.hit_prefix());
            assert_eq!(start_hit(fond, Some(&foreign), &mut diags), None, "{fond:?}");
            assert_eq!(diags, Diagnostics::default());
        }
        let mut diags = Diagnostics::default();
        assert_eq!(start_hit(Fond::Loda, Some("LEGIARTI000006419288"), &mut diags), None);
        assert_eq!(start_hit(Fond::Loda, None, &mut diags), None);
        for fond in [Fond::Code, Fond::Loda] {
            let hit = start_hit(fond, Some("LEGITEXT000033205014_08-09-2023"), &mut diags).unwrap();
            assert_eq!(hit.id.as_str(), "LEGITEXT000033205014");
            assert_eq!(hit.version_start, Some(d(2023, 9, 8)));
            assert_eq!(start_hit(fond, Some("LEGITEXT000033205014_31-02-2023"), &mut diags), None);
        }
        assert_eq!(diags, Diagnostics::default());
    }

    #[test]
    fn hit_origin_is_checked_and_never_drops() {
        let result = |origin: &str| {
            json!({ "results": [{
                "titles": [{ "id": "JURITEXT000051743650" }],
                "origin": origin
            }] })
            .to_string()
        };
        let (page, diags) = page_of(Fond::Juri, &result("CETAT"));
        assert_eq!(page.hits.len(), 1);
        assert_eq!(diags, Diagnostics { origin_mismatch: 1, ..Diagnostics::default() });
        let (page, diags) = page_of(Fond::Juri, &result("JURI"));
        assert_eq!(page.hits.len(), 1);
        assert_eq!(diags, Diagnostics::default());
    }

    /// `hit_cid` d'un résultat LODA `LEGITEXT000006070721`, avec ses diagnostics.
    fn loda_cid(raw: Option<&str>) -> (Option<String>, Diagnostics) {
        let mut diags = Diagnostics::default();
        let id = doc_id("LEGITEXT000006070721");
        let cid = hit_cid(Fond::Loda, &id, raw, &mut diags);
        (cid.map(|cid| cid.as_str().to_owned()), diags)
    }

    #[test]
    fn hit_cid_is_parsed_and_checked_only_where_it_keys_the_url() {
        let kept = |cid: &str| (Some(cid.to_owned()), Diagnostics::default());
        assert_eq!(loda_cid(Some("JORFTEXT000033202746")), kept("JORFTEXT000033202746"));
        assert_eq!(loda_cid(Some("  legitext000006070721 ")), kept("LEGITEXT000006070721"));
        for raw in [Some("xx"), Some(""), None] {
            assert_eq!(loda_cid(raw), (None, Diagnostics::default()), "{raw:?}");
        }
        let hit = loda_hit(&json!({ "titles": [{ "id": "LEGITEXT000006070721", "cid": "xx" }] }));
        assert_eq!(hit.cid, None);
        let hit = loda_hit(&json!({
            "titles": [{ "id": "LEGITEXT000006070721", "cid": "JORFTEXT000033202746" }]
        }));
        assert_eq!(hit.cid, Some(doc_id("JORFTEXT000033202746")));

        let mut diags = Diagnostics::default();
        let juri = doc_id("JURITEXT000051743650");
        assert_eq!(hit_cid(Fond::Juri, &juri, Some("JORFTEXT000033202746"), &mut diags), None);
        assert_eq!(
            hit_cid(Fond::Juri, &juri, Some("JURITEXT000051743650"), &mut diags),
            Some(juri.clone())
        );
        assert_eq!(diags, Diagnostics::default());
    }

    #[test]
    fn the_cid_rule_follows_the_citation_contract() {
        for fond in Fond::ALL {
            let id = doc_id(&format!("{}000012345678", fond.hit_prefix()));
            let cid = format!("{}000087654321", fond.hit_prefix());
            let mut hit = SearchHit::new(fond, id.clone(), None).unwrap();
            hit.cid = Some(doc_id(&cid));
            let url_uses_cid = hit.contract().source_url.as_str().ends_with(&cid);
            assert_eq!(cid_keys_the_url(fond), url_uses_cid, "{fond:?}");
            let foreign = if fond == Fond::Jorf {
                doc_id("LEGITEXT000006070721")
            } else {
                doc_id("JORFTEXT000033202746")
            };
            assert_eq!(cid_fits(fond, &id, &foreign), !url_uses_cid, "{fond:?}");
            assert!(cid_fits(fond, &id, &doc_id(&cid)), "{fond:?}");
        }
    }

    #[test]
    fn hit_text_fields_are_cleaned_and_typed() {
        let hit = loda_hit(&json!({
            "titles": [{ "id": "LEGITEXT000006070721", "title": "LOI <mark>numérique</mark>  (1)" }],
            "nature": " <mark>LOI</mark> ",
            "etat": " vigueur_eten ",
            "raisonSociale": " ACME  <mark>SA</mark> ",
        }));
        assert_eq!(hit.title.as_deref(), Some("LOI numérique (1)"));
        assert_eq!(hit.nature.as_deref(), Some("LOI"));
        assert_eq!(hit.etat, Some(LegalStatus::VigueurEtendue));
        assert_eq!(hit.raison_sociale.as_deref(), Some("ACME SA"));

        let hit = loda_hit(&json!({
            "titles": [{ "id": "LEGITEXT000006070721", "title": "" }],
            "nature": "  ",
            "etat": "",
            "raisonSociale": "<mark> </mark>",
        }));
        assert_eq!((hit.title, hit.nature, hit.etat, hit.raison_sociale), (None, None, None, None));

        let hit = loda_hit(&loda_result(&json!({ "etat": "FOO_BAR" })));
        assert_eq!(hit.etat, Some(LegalStatus::Other("FOO_BAR".into())));
    }

    #[test]
    fn idcc_accepts_string_and_number_in_a_hit() {
        let cases = [
            (json!("275"), Some(275)),
            (json!(1486), Some(1486)),
            (json!("0000000000002121"), Some(2121)),
            (json!("10000"), None),
            (json!("12a"), None),
            (json!(0), None),
            (json!(2.5), None),
            (Value::Null, None),
        ];
        for (idcc, expected) in cases {
            let hit = loda_hit(&loda_result(&json!({ "idcc": idcc })));
            assert_eq!(hit.idcc.map(Idcc::get), expected, "{idcc}");
        }
        assert_eq!(loda_hit(&loda_result(&json!({}))).idcc, None);
    }

    #[test]
    fn invisible_characters_are_removed_from_hit_texts() {
        let (page, diags) = page_of(
            Fond::Loda,
            &json!({ "results": [{
                "titles": [{ "id": "LEGITEXT000006070721", "title": "A\u{202e}B\u{200b}C" }],
                "nature": "L\u{202e}OI",
                "raisonSociale": "X\u{ad}Y",
            }] })
            .to_string(),
        );
        let hit = &page.hits[0];
        assert_eq!(hit.title.as_deref(), Some("ABC"));
        assert_eq!(hit.nature.as_deref(), Some("LOI"));
        assert_eq!(hit.raison_sociale.as_deref(), Some("XY"));
        assert_eq!(diags.invisible_chars_removed, 0);
    }

    #[test]
    fn total_comes_from_the_response_or_the_kept_hits() {
        let one = r#"{"titles":[{"id":"JURITEXT000051743650"}]}"#;
        let json = |total: &str, results: &str| format!(r#"{{{total}"results":[{results}]}}"#);
        let cases = [
            (json(r#""totalResultNumber":7,"#, ""), 7),
            (json(r#""totalResultNumber":0,"#, ""), 0),
            (json("", one), 1),
            (json("", &format!("{one},{{}}")), 1),
        ];
        for (body, expected) in cases {
            assert_eq!(page_of(Fond::Juri, &body).0.total, expected, "{body}");
        }
    }

    #[test]
    fn total_articles_keeps_only_positive_counts() {
        let cases = [
            (r#"{"totalArticleResultNumber":3}"#, Some(3)),
            (r#"{"totalArticleResultNumber":"3"}"#, Some(3)),
            (r#"{"totalArticleResultNumber":0}"#, None),
            ("{}", None),
        ];
        for (body, expected) in cases {
            assert_eq!(page_of(Fond::Code, body).0.total_articles, expected, "{body}");
        }
    }

    #[test]
    fn search_page_with_mode_returns_the_received_mode() {
        let cases = [
            (
                r#"{"typePagination":"DEFAUT"}"#,
                PaginationMode::Defaut,
                Some(PaginationMode::Defaut),
            ),
            (
                r#"{"typePagination":"ARTICLE"}"#,
                PaginationMode::Article,
                Some(PaginationMode::Article),
            ),
            (
                r#"{"typePagination":" article "}"#,
                PaginationMode::Article,
                Some(PaginationMode::Article),
            ),
            (r#"{"typePagination":"WEIRD"}"#, PaginationMode::Defaut, None),
            ("{}", PaginationMode::Defaut, None),
            (r#"{"typePagination":null}"#, PaginationMode::Defaut, None),
            (r#"{"typePagination":7}"#, PaginationMode::Defaut, None),
        ];
        for (body, pagination, received) in cases {
            let mut diags = Diagnostics::default();
            let (page, mode) =
                search_page_with_mode(dto(body), &query(Fond::Code, 10), &mut diags).unwrap();
            assert_eq!((page.pagination, mode), (pagination, received), "{body}");
        }
    }

    /// D18 : le `warn!` de `received_mode` est la seule ligne qu'émet le mapping d'une page,
    /// une fois par page, sans la valeur ; une page à mode connu n'émet rien, même avec des
    /// anomalies comptées.
    #[test]
    fn an_unknown_type_pagination_is_the_only_line_a_mapper_logs() {
        let body = r#"{"typePagination":"SECRET_MODE","results":[
            {"titles":[{"id":"LEGITEXT000006070721"}]},{}]}"#;
        let unknown = dto(body);
        let known = dto(r#"{"typePagination":"ARTICLE","results":[
            {"titles":[{"id":"LEGITEXT000006070721"}],"origin":"JURI"},{}]}"#);
        let (capture, _guard) = capture_at(Level::TRACE);

        let mut diags = Diagnostics::default();
        let (_, mode) = search_page_with_mode(unknown, &query(Fond::Code, 10), &mut diags).unwrap();
        assert_eq!((mode, diags.dropped_hits), (None, 1));
        let log = capture.text();
        assert_eq!(log.lines().count(), 1, "{log}");
        assert!(log.contains("WARN") && log.contains("unknown typePagination"), "{log}");
        assert!(log.contains("len=11") && !log.contains("SECRET"), "{log}");

        let mut diags = Diagnostics::default();
        let (_, mode) = search_page_with_mode(known, &query(Fond::Code, 10), &mut diags).unwrap();
        assert_eq!(
            (mode, diags.dropped_hits, diags.origin_mismatch),
            (Some(PaginationMode::Article), 1, 1)
        );
        assert_eq!(capture.text(), log);
    }

    #[test]
    fn search_page_is_search_page_with_mode_without_the_mode() {
        let body = r#"{"typePagination":"ARTICLE","totalResultNumber":9,
            "results":[{"titles":[{"id":"LEGITEXT000006070721"}]},{}]}"#;
        let mut with_mode_diags = Diagnostics::default();
        let (with_mode, _) =
            search_page_with_mode(dto(body), &query(Fond::Code, 10), &mut with_mode_diags).unwrap();
        let mut diags = Diagnostics::default();
        let page = search_page(dto(body), &query(Fond::Code, 10), &mut diags).unwrap();
        assert_eq!(page, with_mode);
        assert_eq!(diags, with_mode_diags);
        assert_eq!(diags.dropped_hits, 1);
    }

    #[test]
    fn the_page_carries_the_fond_and_the_query() {
        let mut diags = Diagnostics::default();
        let page = search_page(
            dto("{}"),
            &query_of(Fond::Juri, "  responsabilité   civile ", 10),
            &mut diags,
        )
        .unwrap();
        assert_eq!((page.fond, page.query.as_str()), (Fond::Juri, "responsabilité civile"));
    }

    #[test]
    fn recorded_jorf_search_fixtures_map_with_dates_and_urls() {
        use lf_domain::contract::Citable;
        const TAUX: &str = include_str!(
            "../../tests/fixtures/recorded/search/mjo/search-jorf-taux-interet-legal.json"
        );
        const LOI: &str = include_str!(
            "../../tests/fixtures/recorded/search/mjo/search-jorf-loi-finances-2025.json"
        );
        const AVIS: &str =
            include_str!("../../tests/fixtures/recorded/search/mjo/search-jorf-avis-usure.json");

        for (name, raw) in [("taux", TAUX), ("loi", LOI), ("avis", AVIS)] {
            let (page, diags) = page_of(Fond::Jorf, raw);
            assert_eq!(page.fond, Fond::Jorf, "{name}");
            assert!(!page.hits.is_empty(), "{name}");
            assert_eq!(page.dropped, 0, "{name}");
            assert_eq!(diags.dropped_hits, 0, "{name}");
            for hit in &page.hits {
                let url = hit.contract().source_url;
                assert!(hit.id.as_str().starts_with("JORFTEXT"), "{name}: {}", hit.id);
                assert!(hit.date.is_some(), "{name}: datePublication should map");
                assert!(
                    url.as_str().starts_with("https://www.legifrance.gouv.fr/jorf/id/JORFTEXT"),
                    "{name}: {url}"
                );
            }
        }
    }

    /// Date lue de `result` par `hit_date`, avec ses compteurs.
    fn date_of(result: &SearchResultDto) -> Result<Option<CivilDate>, CorpusError> {
        hit_date(result, &mut Diagnostics::default())
    }

    /// Résultat dont les trois dates sont `date`, `publication` et `signature`.
    fn dated(
        date: Option<RawDate>,
        publication: Option<RawDate>,
        signature: Option<RawDate>,
    ) -> SearchResultDto {
        SearchResultDto {
            date,
            date_publication: publication,
            date_signature: signature,
            ..Default::default()
        }
    }

    /// Date en texte, à minuit UTC : une macro et non une fonction, que
    /// `clippy::unnecessary_wraps` refuserait.
    macro_rules! at {
        ($day:expr) => {
            Some(RawDate::Text(format!("{}T00:00:00.000+0000", $day)))
        };
    }

    #[test]
    fn hit_date_takes_the_first_date_out_of_the_sentinel_zone() {
        let cases = [
            (dated(at!("2016-10-09"), at!("2016-10-08"), None), Some(d(2016, 10, 9))),
            (dated(None, at!("2026-01-14"), None), Some(d(2026, 1, 14))),
            (dated(None, None, at!("2025-12-19")), Some(d(2025, 12, 19))),
            (dated(at!("2999-01-01"), at!("2016-10-08"), None), Some(d(2016, 10, 8))),
            (dated(None, at!("2999-01-01"), None), None),
            (
                dated(
                    Some(RawDate::Millis(32_503_680_000_000)),
                    None,
                    Some(RawDate::Millis(1_475_884_800_000)),
                ),
                Some(d(2016, 10, 8)),
            ),
            (dated(Some(RawDate::Millis(-5_231_606_400_000)), None, None), Some(d(1804, 3, 21))),
            (dated(None, None, None), None),
        ];
        for (result, expected) in cases {
            assert_eq!(date_of(&result), Ok(expected));
        }
    }

    #[test]
    fn an_unreadable_date_is_a_decode_error_with_its_path() {
        for text in ["hier", "2024-13-45"] {
            let bad = || Some(RawDate::Text(text.to_owned()));
            let cases = [
                (dated(bad(), None, None), "date"),
                (dated(None, bad(), None), "datePublication"),
                (dated(None, None, bad()), "dateSignature"),
            ];
            for (result, field) in cases {
                assert_eq!(
                    date_of(&result),
                    Err(CorpusError::Decode {
                        detail: format!("/search: results[].{field}: unreadable date")
                    }),
                    "{text} {field}"
                );
            }
        }
        let result = dated(Some(RawDate::Text("hier".into())), at!("2016-10-08"), None);
        assert!(date_of(&result).is_err());
    }

    #[test]
    fn no_date_text_appears_in_the_decode_error() {
        let result = dated(Some(RawDate::Text("SECRET-DATE-VALUE".into())), None, None);
        let error = date_of(&result).unwrap_err();
        let shown = format!("{error:?} {error}");
        assert!(!shown.contains("SECRET"), "{shown}");
    }

    #[test]
    fn later_dates_are_not_read_once_one_is_found() {
        let result = dated(at!("2016-10-09"), None, Some(RawDate::Text("hier".into())));
        assert_eq!(date_of(&result), Ok(Some(d(2016, 10, 9))));
    }

    #[test]
    fn an_unreadable_date_fails_the_page_but_only_for_a_kept_hit() {
        let hit = |date: &str| {
            format!(
                r#"{{"results":[{{"titles":[{{"id":"JURITEXT000051743650"}}],"date":"{date}"}}]}}"#
            )
        };
        let mut diags = Diagnostics::default();
        assert_eq!(
            search_page(dto(&hit("hier")), &query(Fond::Juri, 10), &mut diags),
            Err(CorpusError::Decode { detail: "/search: results[].date: unreadable date".into() })
        );
        let (page, _) = page_of(Fond::Juri, &hit("2024-03-15"));
        assert_eq!(page.hits[0].date, Some(d(2024, 3, 15)));
    }

    /// Relevé v78 : un résultat CNIL (`datePublication` seule), fond `CNIL`.
    const CNIL_DATES_PAGE: &str =
        include_str!("../../tests/fixtures/recorded/search/dates/v78-CNIL-DATE_DELIB-2020.json");
    /// Relevé v78 : un résultat KALI dont `datePublication` est la sentinelle 2999.
    const KALI_DATES_PAGE: &str = include_str!(
        "../../tests/fixtures/recorded/search/dates/v78-KALI-DATE_SIGNATURE-2020.json"
    );
    /// Relevé v78 : un résultat LODA avec `date` (entrée en vigueur) et `datePublication`.
    const LODA_DATES_PAGE: &str = include_str!(
        "../../tests/fixtures/recorded/search/dates/v78-LODA_DATE-DATE_SIGNATURE-2020.json"
    );
    /// Relevé v78 : un résultat ACCO avec `dateSignature` seule.
    const ACCO_DATES_PAGE: &str = include_str!(
        "../../tests/fixtures/recorded/search/dates/v78-ACCO-DATE_SIGNATURE-2020.json"
    );
    /// Relevé : recherche `CODE` (dix codes), `date` = date du texte initial, publication 2999.
    const CODE_DATES_PAGE: &str =
        include_str!("../../tests/fixtures/recorded/search/pagination/code-page1-defaut.json");

    /// Titre et date du premier hit de la page `json` de `fond`.
    fn first_title_and_date(fond: Fond, json: &str) -> (String, Option<CivilDate>) {
        let (page, _) = page_of(fond, json);
        let hit = page.hits.into_iter().next().unwrap();
        (hit.title.unwrap(), hit.date)
    }

    /// L3-08 (search-2) : le champ `date` d'un hit est la date que Légifrance donne pour le fond,
    /// pas la date de l'acte ni celle que filtrent `date_from`/`date_to`. CNIL : la publication.
    #[test]
    fn a_cnil_hit_date_is_the_publication_not_the_deliberation() {
        let (title, date) = first_title_and_date(Fond::Cnil, CNIL_DATES_PAGE);
        assert!(title.contains("du 10 novembre 2020"), "{title}");
        assert_eq!(date, Some(d(2020, 11, 17)));
    }

    /// L3-08 (search-2), relevé C15 : la recherche CNIL « 2021 » rend des délibérations de 2021
    /// datées de leur publication, dont une en 2022 ; aucune n'a la date de sa séance.
    #[test]
    fn the_cnil_search_of_2021_shows_publication_dates() {
        let (page, _) = page_of(Fond::Cnil, CNIL_C15_PAGE);
        let shown: Vec<_> = page
            .hits
            .iter()
            .map(|hit| {
                let title = hit.title.as_deref().unwrap_or("");
                (title.split(" portant ").next().unwrap_or("").to_owned(), hit.date)
            })
            .collect();
        let expected = [
            ("Délibération n° 2021-147 du 9 décembre 2021", d(2021, 12, 31)),
            ("Délibération n° 2021-088 du 22 juillet 2021", d(2021, 9, 10)),
            ("Délibération n° 2021-087 du 22 juillet 2021", d(2021, 9, 10)),
            ("Délibération n° 2021-130 du 23 septembre 2021", d(2022, 4, 12)),
            ("Délibération n°2021-065 du 3 juin 2021", d(2021, 6, 11)),
        ];
        let expected: Vec<_> =
            expected.into_iter().map(|(title, date)| (title.to_owned(), Some(date))).collect();
        assert_eq!(shown, expected);
    }

    /// L3-08 (search-2) : CODE = date du texte initial du code (la publication, sentinelle 2999,
    /// est ignorée) ; LODA = `date` (entrée en vigueur) avant la publication.
    #[test]
    fn code_and_loda_hit_dates_are_the_initial_text_and_the_entry_into_force() {
        let (page, _) = page_of(Fond::Code, CODE_DATES_PAGE);
        assert_eq!(page.hits[0].title.as_deref(), Some("Code des transports"));
        assert_eq!(page.hits[0].date, Some(d(2010, 12, 1)));
        assert_eq!(page.hits[1].title.as_deref(), Some("Code du travail"));
        assert_eq!(page.hits[1].date, Some(d(1973, 1, 3)));

        let (title, date) = first_title_and_date(Fond::Loda, LODA_DATES_PAGE);
        assert!(title.contains("du 24 décembre 2020"), "{title}");
        assert_eq!(date, Some(d(2020, 12, 27)), "date, avant datePublication du 26");
    }

    /// L3-08 (search-2) : KALI n'a pas de date de hit (publication sentinelle) ; ACCO donne la
    /// date de signature, la seule qui soit celle de l'acte.
    #[test]
    fn kali_hits_have_no_date_and_acco_hits_carry_the_signature() {
        let (title, date) = first_title_and_date(Fond::Kali, KALI_DATES_PAGE);
        assert!(title.contains("du 13 octobre 2020"), "{title}");
        assert_eq!(date, None);

        let (_, date) = first_title_and_date(Fond::Acco, ACCO_DATES_PAGE);
        assert_eq!(date, Some(d(2020, 9, 11)));
    }

    /// D-08, relevés `c110/D08-*` : la réponse filtrée ne porte que des états « en vigueur », la
    /// réponse sans filtre en porte d'autres (le vrai positif, sans lequel le premier test serait vide).
    const KALI_CC_ALL: &str =
        include_str!("../../tests/fixtures/recorded/search/c110/D08-kali-cc-sans-filtre.json");
    const KALI_CC_IN_FORCE: &str =
        include_str!("../../tests/fixtures/recorded/search/c110/D08-kali-cc-vigueur-3.json");
    const KALI_SYNTEC_ALL: &str =
        include_str!("../../tests/fixtures/recorded/search/c110/D08-kali-syntec-sans-filtre.json");
    const KALI_SYNTEC_IN_FORCE: &str =
        include_str!("../../tests/fixtures/recorded/search/c110/D08-kali-syntec-vigueur-3.json");

    fn states_of(json: &str) -> Vec<LegalStatus> {
        let (page, _) = page_of(Fond::Kali, json);
        page.hits.iter().filter_map(|hit| hit.etat.clone()).collect()
    }

    fn ids_of(json: &str) -> Vec<String> {
        let (page, _) = page_of(Fond::Kali, json);
        page.hits.iter().map(|hit| hit.id.as_str().to_owned()).collect()
    }

    #[test]
    fn the_filtered_kali_page_holds_only_in_force_states() {
        let (page, _) = page_of(Fond::Kali, KALI_CC_IN_FORCE);
        assert_eq!(page.total, 17_733);
        let states = states_of(KALI_CC_IN_FORCE);
        assert_eq!(states.len(), 100);
        let allowed =
            [LegalStatus::Vigueur, LegalStatus::VigueurEtendue, LegalStatus::VigueurNonEtendue];
        assert!(states.iter().all(|state| allowed.contains(state)), "{states:?}");
    }

    #[test]
    fn the_unfiltered_kali_page_does_hold_other_states() {
        let (page, _) = page_of(Fond::Kali, KALI_CC_ALL);
        assert_eq!(page.total, 27_589);
        assert!(states_of(KALI_CC_ALL).contains(&LegalStatus::Abroge));
    }

    #[test]
    fn the_filter_drops_the_repealed_syntec_of_1987_and_keeps_the_one_of_2021() {
        let (repealed, in_force) = ("KALITEXT000005679895", "KALITEXT000044253019");
        let all = ids_of(KALI_SYNTEC_ALL);
        assert!(
            all.iter().any(|id| id == repealed) && all.iter().any(|id| id == in_force),
            "{all:?}"
        );
        let kept = ids_of(KALI_SYNTEC_IN_FORCE);
        assert!(!kept.iter().any(|id| id == repealed), "{kept:?}");
        assert!(kept.iter().any(|id| id == in_force), "{kept:?}");
    }

    /// Résultat de `json`, lu comme la production.
    fn result_of(json: &Value) -> SearchResultDto {
        decode(&json.to_string(), "/search").unwrap()
    }

    /// Texte d'un extrait, ou `None`.
    fn text_of(snippet: Option<Snippet>) -> Option<String> {
        snippet.map(|snippet| snippet.as_str().to_owned())
    }

    #[test]
    fn snippet_prefers_the_text() {
        let result = result_of(&json!({
            "text": "a <mark>b</mark> c",
            "sections": [{ "extracts": [{ "values": ["zzz"] }] }],
        }));
        assert_eq!(text_of(hit_snippet(&result)).as_deref(), Some("a b c"));
    }

    #[test]
    fn snippet_falls_back_to_the_first_extract_value() {
        let result = result_of(&json!({ "sections": [
            { "extracts": [] },
            { "extracts": [
                { "values": [] },
                { "values": ["", "x"] },
                { "values": ["<mark>y</mark>", "z"] },
            ] },
        ] }));
        assert_eq!(text_of(hit_snippet(&result)).as_deref(), Some("y"));
    }

    #[test]
    fn blank_text_falls_back_to_the_extracts() {
        let result = result_of(&json!({
            "text": " <mark> </mark> ",
            "sections": [{ "extracts": [{ "values": ["u"] }] }],
        }));
        assert_eq!(text_of(hit_snippet(&result)).as_deref(), Some("u"));
    }

    #[test]
    fn snippet_is_none_without_text_or_usable_extract() {
        for result in [
            json!({}),
            json!({ "text": "" }),
            json!({ "text": "<mark></mark>", "sections": [] }),
            json!({ "sections": [{ "extracts": [{ "values": ["", "x"] }, { "values": [] }, {}] }] }),
        ] {
            assert_eq!(hit_snippet(&result_of(&result)), None, "{result}");
        }
    }

    #[test]
    fn snippet_is_truncated_to_280_chars() {
        let count = |n: usize| {
            let result = result_of(&json!({ "text": "a".repeat(n) }));
            text_of(hit_snippet(&result)).unwrap()
        };
        assert_eq!(count(280), "a".repeat(280));
        assert_eq!(count(281), format!("{}…", "a".repeat(279)));
    }

    /// Sections de `json`, lues comme la production.
    fn sections_of(json: &Value) -> Vec<SearchSectionDto> {
        result_of(&json!({ "sections": json })).sections
    }

    /// `(identifiant, numéro, extrait)` des références de `articles`.
    fn flat(articles: &[CodeArticleRef]) -> Vec<(String, Option<String>, Option<String>)> {
        articles
            .iter()
            .map(|article| {
                (
                    article.article_id.as_str().to_owned(),
                    article.num.clone(),
                    text_of(article.snippet.clone()),
                )
            })
            .collect()
    }

    /// `Some(texte.to_owned())` : une macro, pour la même raison que `at!`.
    macro_rules! some {
        ($text:expr) => {
            Some($text.to_owned())
        };
    }

    #[test]
    fn code_article_refs_come_from_the_extracts() {
        let sections = sections_of(&json!([
            { "extracts": [
                { "id": "LEGIARTI000006419288", "num": " 9 <mark>bis</mark> ",
                  "values": ["[...]Chacun <mark>a</mark> droit[...]", "second"] },
                { "num": "7", "values": ["sans id"] },
                { "id": "KALIARTI000005805295", "num": "1", "values": ["kali"] },
                { "id": "LEGIARTI12", "num": "2", "values": ["court"] },
                { "id": "LEGIARTI000006419289" },
            ] },
            { "extracts": [
                { "id": "LEGIARTI000006419290_01-01-2020", "num": "4", "values": ["<mark> </mark>"] },
            ] },
        ]));
        let mut diags = Diagnostics::default();
        let articles = hit_articles(Fond::Code, &sections, &mut diags);
        assert_eq!(diags, Diagnostics { upstream_suffix_stripped: 1, ..Diagnostics::default() });
        assert_eq!(
            flat(&articles),
            [
                (
                    "LEGIARTI000006419288".to_owned(),
                    some!("9 bis"),
                    some!("[...]Chacun a droit[...]")
                ),
                ("LEGIARTI000006419289".to_owned(), None, None),
                ("LEGIARTI000006419290".to_owned(), some!("4"), None),
            ]
        );
        let result = result_of(&json!({ "sections": [
            { "extracts": [{ "id": "LEGIARTI000006419288", "values": ["premier", "second"] }] },
        ] }));
        assert_eq!(text_of(hit_snippet(&result)).as_deref(), Some("premier"));
    }

    #[test]
    fn kali_article_refs_have_no_num() {
        let sections = sections_of(&json!([{ "extracts": [
            { "id": "KALIARTI000005805295", "num": "8.4 de la convention)", "values": ["v1"] },
            { "id": "LEGIARTI000006419288", "num": "1", "values": ["legi"] },
            { "id": "KALIARTI000005805297", "num": "", "values": [] },
        ] }]));
        assert_eq!(
            flat(&hit_articles(Fond::Kali, &sections, &mut Diagnostics::default())),
            [
                ("KALIARTI000005805295".to_owned(), None, some!("v1")),
                ("KALIARTI000005805297".to_owned(), None, None),
            ]
        );
    }

    #[test]
    fn other_fonds_have_no_article_refs() {
        let both = sections_of(&json!([{ "extracts": [
            { "id": "LEGIARTI000006419288", "num": "1", "values": ["a"] },
            { "id": "KALIARTI000005805295", "num": "2", "values": ["b"] },
        ] }]));
        for fond in [Fond::Juri, Fond::Constit, Fond::Cetat, Fond::Cnil, Fond::Acco, Fond::Loda] {
            assert_eq!(hit_articles(fond, &both, &mut Diagnostics::default()), [], "{fond:?}");
        }
        let kali_only = sections_of(&json!([{ "extracts": [{ "id": "KALIARTI000005805295" }] }]));
        assert_eq!(hit_articles(Fond::Code, &kali_only, &mut Diagnostics::default()), []);
        let legi_only = sections_of(&json!([{ "extracts": [{ "id": "LEGIARTI000006419288" }] }]));
        assert_eq!(hit_articles(Fond::Kali, &legi_only, &mut Diagnostics::default()), []);
        assert_eq!(hit_articles(Fond::Code, &[], &mut Diagnostics::default()), []);
    }

    #[test]
    fn a_kept_hit_carries_its_date_snippet_and_articles() {
        let json = json!({ "results": [{
            "titles": [{ "id": "LEGITEXT000006070721" }],
            "date": "2016-10-09T00:00:00.000+0000",
            "sections": [{ "extracts": [
                { "id": "LEGIARTI000006419288", "num": "3", "values": ["<mark>x</mark>"] },
            ] }],
        }] })
        .to_string();
        let (page, _) = page_of(Fond::Code, &json);
        let hit = &page.hits[0];
        assert_eq!(hit.date, Some(d(2016, 10, 9)));
        assert_eq!(text_of(hit.snippet.clone()).as_deref(), Some("x"));
        assert_eq!(
            flat(&hit.articles),
            [("LEGIARTI000006419288".to_owned(), some!("3"), some!("x"))]
        );
    }
    /// Page de la fixture `name` pour `fond` (taille de page 10) et les compteurs relevés.
    fn fixture(fond: Fond, name: &str) -> (SearchPage, Diagnostics) {
        let mut diags = Diagnostics::default();
        let page = search_page(
            fixtures::decode_as::<SearchResponseDto>(name),
            &query(fond, 10),
            &mut diags,
        )
        .unwrap();
        (page, diags)
    }

    /// Page de la fixture `name` après les contrôles communs : rien d'écarté, aucun compteur,
    /// chaque résultat du fond demandé et sans suffixe de version.
    fn checked(fond: Fond, name: &str, hits: usize) -> SearchPage {
        let (page, diags) = fixture(fond, name);
        assert_eq!(page.dropped, 0, "{name}");
        assert_eq!(diags, Diagnostics::default(), "{name}");
        assert_eq!(page.fond, fond, "{name}");
        assert_eq!(page.hits.len(), hits, "{name}");
        for hit in &page.hits {
            assert_eq!(hit.fond, fond, "{name}");
            assert_eq!(hit.id.as_str().find('_'), None, "{name}");
        }
        page
    }

    /// Identifiant de document `raw`.
    fn doc_id(raw: &str) -> DocumentId {
        DocumentId::parse(raw).unwrap()
    }

    /// Identifiant d'article `raw`.
    fn art_id(raw: &str) -> ArticleId {
        ArticleId::parse(raw).unwrap()
    }

    /// Texte de l'extrait du résultat.
    fn snippet_str(hit: &SearchHit) -> &str {
        hit.snippet.as_ref().unwrap().as_str()
    }

    /// Nombre de caractères de l'extrait du résultat.
    fn snippet_len(hit: &SearchHit) -> usize {
        snippet_str(hit).chars().count()
    }

    #[test]
    fn search_loda_fixture_maps() {
        let page = checked(Fond::Loda, "search_loda", 2);
        assert_eq!(page.total, 1786);
        assert_eq!(page.total_articles, None);
        assert_eq!(page.pagination, PaginationMode::Defaut);
        let first = &page.hits[0];
        assert_eq!(first.id, doc_id("LEGITEXT000033205014"));
        assert_eq!(first.version_start, Some(d(2023, 9, 8)));
        assert_eq!(first.cid, Some(doc_id("JORFTEXT000033202746")));
        assert_eq!(
            first.title.as_deref(),
            Some("LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique (1)")
        );
        assert_eq!(first.date, Some(d(2016, 10, 9)));
        assert_eq!(first.nature.as_deref(), Some("LOI"));
        assert_eq!(first.etat, Some(LegalStatus::Vigueur));
        assert_eq!((&first.snippet, &first.idcc, &first.raison_sociale), (&None, &None, &None));
        assert_eq!(first.articles, []);
        let second = &page.hits[1];
        assert_eq!(second.id, doc_id("LEGITEXT000033696785"));
        assert_eq!(second.version_start, Some(d(2016, 12, 28)));
        assert_eq!(second.cid, Some(doc_id("JORFTEXT000033691882")));
        let title = second.title.as_deref().unwrap();
        assert_eq!(title.chars().count(), 293);
        assert!(title.starts_with(
            "Décret n° 2016-1849 du 23 décembre 2016 relatif à la carte mobilité inclusion"
        ));
        assert!(title.ends_with("relative à l'Imprimerie nationale"));
        assert_eq!(second.date, Some(d(2016, 12, 28)));
        assert_eq!(second.nature.as_deref(), Some("DECRET"));
    }

    #[test]
    fn search_code_fixture_maps() {
        let page = checked(Fond::Code, "search_code", 1);
        assert_eq!(page.total, 1);
        assert_eq!(page.total_articles, Some(1));
        assert_eq!(page.pagination, PaginationMode::Article);
        let snippet = Snippet::new(
            "[...]Chacun a droit au respect de sa vie privée. Les juges peuvent, sans préjudice de la réparation [...]",
        );
        assert!(snippet.is_some());
        assert_eq!(
            page.hits[0],
            SearchHit {
                fond: Fond::Code,
                id: doc_id("LEGITEXT000006070721"),
                version_start: Some(d(2026, 4, 9)),
                cid: Some(doc_id("LEGITEXT000006070721")),
                title: some!("Code civil"),
                date: Some(d(1804, 3, 21)),
                nature: some!("code"),
                etat: Some(LegalStatus::Vigueur),
                snippet: snippet.clone(),
                idcc: None,
                raison_sociale: None,
                articles: vec![CodeArticleRef::new(
                    art_id("LEGIARTI000006419288"),
                    some!("9"),
                    snippet_text(snippet.as_ref()).as_str(),
                )],
            }
        );
    }

    /// Texte de `snippet`.
    fn snippet_text(snippet: Option<&Snippet>) -> String {
        snippet.unwrap().as_str().to_owned()
    }

    #[test]
    fn search_juri_fixture_maps() {
        let page = checked(Fond::Juri, "search_juri", 2);
        assert_eq!(page.total, 122_147);
        let titles = [
            "Cour de cassation, civile, Chambre civile 1, 4 juin 2025, 24-13.470, Publié au bulletin",
            "Cour de cassation, civile, Chambre commerciale, 22 novembre 2023, 22-17.843, Publié au bulletin",
        ];
        let ids = ["JURITEXT000051743650", "JURITEXT000048465611"];
        for ((hit, id), title) in page.hits.iter().zip(ids).zip(titles) {
            assert_eq!(hit.id, doc_id(id));
            assert_eq!(hit.cid, Some(doc_id(id)));
            assert_eq!(hit.title.as_deref(), Some(title));
            assert_eq!(hit.nature.as_deref(), Some("arret"));
            assert_eq!((hit.etat.as_ref(), hit.date), (None, None));
        }
        let first = snippet_str(&page.hits[0]);
        assert_eq!(snippet_len(&page.hits[0]), 277);
        assert!(first.starts_with("[...] Les consorts [E] font grief à l'arrêt"));
        assert!(first.ends_with("es, les actions en responsab"));
        assert!(!first.contains('…'));
        let second = snippet_str(&page.hits[1]);
        assert_eq!(snippet_len(&page.hits[1]), 275);
        assert!(second.ends_with("du code des…"));
    }

    #[test]
    fn search_constit_fixture_maps() {
        let page = checked(Fond::Constit, "search_constit", 3);
        assert_eq!(page.total, 1817);
        let natures = ["dc", "dc", "qpc"];
        let titles = [
            "Décision 2021-817 DC - 20 mai 2021 - Loi pour une sécurité globale préservant les libertés - Non conformité partielle - réserve",
            "Décision 2018-769 DC - 04 septembre 2018 - Loi pour la liberté de choisir son avenir professionnel - Non conformité partielle",
            "Décision 2025-1173 QPC - 07 novembre 2025 - M. Amine G. [Absence de publicité des débats devant le juge des libertés et de la détention statuant sur la détention provisoire du prévenu] - Conformité",
        ];
        let lengths = [277, 278, 277];
        let ends = ["du code de…", "légalement conclues…", "aucun autre…"];
        for (index, hit) in page.hits.iter().enumerate() {
            assert_eq!(hit.nature.as_deref(), Some(natures[index]), "{index}");
            assert_eq!(hit.title.as_deref(), Some(titles[index]), "{index}");
            assert_eq!(snippet_len(hit), lengths[index], "{index}");
            assert!(snippet_str(hit).ends_with(ends[index]), "{index}");
        }
        assert!(!titles[2].contains('\u{a0}'));
    }

    #[test]
    fn search_cetat_fixture_maps() {
        let page = checked(Fond::Cetat, "search_cetat", 3);
        assert_eq!(page.total, 51_531);
        let ids = ["CETATEXT000054242861", "CETATEXT000051655317", "CETATEXT000054178503"];
        let titles = [
            "CAA de MARSEILLE, 4ème chambre, 09/06/2026, 24MA02429",
            "CAA de NANCY, 3ème chambre, 22/05/2025, 22NC02259",
            "Conseil d'État, 2ème - 7ème chambres réunies, 29/05/2026, 506507",
        ];
        let lengths = [239, 275, 277];
        for (index, hit) in page.hits.iter().enumerate() {
            assert_eq!(hit.id, doc_id(ids[index]), "{index}");
            assert_eq!(hit.nature.as_deref(), Some("texte"), "{index}");
            assert_eq!(hit.title.as_deref(), Some(titles[index]), "{index}");
            assert_eq!(snippet_len(hit), lengths[index], "{index}");
        }
        assert!(snippet_str(&page.hits[0]).ends_with("l'urbanisme \". 10. [...]"));
        assert!(!snippet_str(&page.hits[0]).contains('…'));
    }

    #[test]
    fn search_cnil_fixture_maps() {
        let page = checked(Fond::Cnil, "search_cnil", 2);
        assert_eq!(page.total, 1134);
        let ids = ["CNILTEXT000053352643", "CNILTEXT000053408671"];
        let dates = [d(2026, 1, 14), d(2026, 1, 29)];
        let lengths = [155, 249];
        let ends = ["de la sanction 202. [...]", "de la sanction 145. [...]"];
        // Le tiret demi-cadratin du numéro de la seconde délibération est gardé.
        assert!(page.hits[1].title.as_deref().unwrap().contains("SAN\u{2013}2026-003"));
        assert!(page.hits[0].title.as_deref().unwrap().contains("SAN-2026-002"));
        for (index, hit) in page.hits.iter().enumerate() {
            assert_eq!(hit.id, doc_id(ids[index]), "{index}");
            assert_eq!(hit.nature.as_deref(), Some("deliberation"), "{index}");
            assert_eq!(hit.etat, Some(LegalStatus::Vigueur), "{index}");
            assert_eq!(hit.date, Some(dates[index]), "{index}");
            assert_eq!(snippet_len(hit), lengths[index], "{index}");
            assert!(snippet_str(hit).ends_with(ends[index]), "{index}");
        }
    }

    #[test]
    fn search_kali_fixture_maps() {
        let page = checked(Fond::Kali, "search_kali", 2);
        assert_eq!(page.total, 27_337);
        let first = &page.hits[0];
        assert_eq!(first.id, doc_id("KALITEXT000005661929"));
        assert_eq!(first.nature.as_deref(), Some("lettre d'adhesion"));
        assert_eq!(first.etat, Some(LegalStatus::Vigueur));
        assert_eq!(first.date, None);
        assert_eq!(snippet_len(first), 275);
        assert!(snippet_str(first).ends_with("ensemble de ses…"));
        assert_eq!(
            first.articles,
            [CodeArticleRef::new(art_id("KALIARTI000005807044"), None, snippet_str(first))]
        );
        let second = &page.hits[1];
        assert_eq!(second.id, doc_id("KALITEXT000005661030"));
        assert_eq!(second.nature.as_deref(), Some("avenant"));
        assert_eq!(second.etat, Some(LegalStatus::Abroge));
        assert_eq!(second.date, None);
        assert_eq!(
            snippet_str(second),
            "[...] Le présent avenant est codifié sous l'article 8.4 de la convention collective de la manutention portuaire. [...]"
        );
        let articles: Vec<(&str, Option<&String>, usize)> = second
            .articles
            .iter()
            .map(|article| {
                (
                    article.article_id.as_str(),
                    article.num.as_ref(),
                    snippet_text(article.snippet.as_ref()).chars().count(),
                )
            })
            .collect();
        assert_eq!(
            articles,
            [
                ("KALIARTI000005805295", None, 118),
                ("KALIARTI000005805297", None, 218),
                ("KALIARTI000005805296", None, 213),
            ]
        );
    }

    #[test]
    fn search_acco_fixture_maps() {
        let page = checked(Fond::Acco, "search_acco", 2);
        assert_eq!(page.total, 54_491);
        let ids = ["ACCOTEXT000053643828", "ACCOTEXT000051888026"];
        let titles = ["Accord d'entreprise relatif au télétravail", "Accord Télétravail Hopium"];
        let companies = ["CORSAIR (Télétravail)", "HOPIUM (Télétravail)"];
        let idccs = [275, 1486];
        let dates = [d(2025, 12, 19), d(2025, 2, 7)];
        let lengths = [215, 212];
        // L3-07 (search-15) : l'extrait est aplati sur une ligne (il portait 5 et 4 sauts).
        let starts = [
            "[...]définitions liées au télétravail 4 3.1. Définition du Télétravail 4",
            "[...]ACCORD TELETRAVAIL HOPIUM PRÉAMBULE 3",
        ];
        for (index, hit) in page.hits.iter().enumerate() {
            assert_eq!(hit.id, doc_id(ids[index]), "{index}");
            assert_eq!(hit.title.as_deref(), Some(titles[index]), "{index}");
            assert_eq!(hit.idcc.map(|idcc| idcc.to_string()), Some(idccs[index].to_string()));
            assert_eq!(hit.raison_sociale.as_deref(), Some(companies[index]), "{index}");
            assert_eq!(hit.date, Some(dates[index]), "{index}");
            assert_eq!((hit.nature.as_ref(), hit.etat.as_ref()), (None, None), "{index}");
            assert_eq!(snippet_len(hit), lengths[index], "{index}");
            assert!(!snippet_str(hit).contains('\n'), "{index}");
            assert!(snippet_str(hit).starts_with(starts[index]), "{index}");
        }
    }

    /// Les huit pages de fixtures, avec le nom de leur fixture.
    fn all_pages() -> Vec<(&'static str, SearchPage)> {
        [
            (Fond::Acco, "search_acco"),
            (Fond::Cetat, "search_cetat"),
            (Fond::Cnil, "search_cnil"),
            (Fond::Code, "search_code"),
            (Fond::Constit, "search_constit"),
            (Fond::Juri, "search_juri"),
            (Fond::Kali, "search_kali"),
            (Fond::Loda, "search_loda"),
        ]
        .map(|(fond, name)| (name, fixture(fond, name).0))
        .into()
    }

    #[test]
    fn search_fixtures_keep_every_hit_and_drop_none() {
        let pages = all_pages();
        let hits: usize = pages.iter().map(|(_, page)| page.hits.len()).sum();
        assert_eq!(hits, 17);
        for (name, page) in &pages {
            assert_eq!(page.dropped, 0, "{name}");
            for hit in &page.hits {
                for text in [hit.title.as_deref(), hit.snippet.as_ref().map(Snippet::as_str)]
                    .into_iter()
                    .flatten()
                {
                    assert!(!text.contains('<') && !text.contains('\u{a0}'), "{name}");
                }
            }
        }
    }

    /// Blancs repliés en un espace, bords retirés.
    fn folded(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn search_fixtures_match_the_golden_on_shared_fields() {
        let golden = fixtures::golden();
        for (name, page) in all_pages() {
            let expected = &golden["tool_output"][format!("{name}.json")];
            assert_eq!(Some(page.total), expected["total"].as_u64(), "{name}");
            let expected_hits = expected["hits"].as_array().unwrap();
            assert_eq!(page.hits.len(), expected_hits.len(), "{name}");
            for (hit, golden_hit) in page.hits.iter().zip(expected_hits) {
                let id = hit.id.as_str();
                assert_eq!(Some(id), golden_hit["id"].as_str(), "{name}");
                assert_eq!(hit.cid.as_ref().map(DocumentId::as_str), golden_hit["cid"].as_str());
                assert_eq!(hit.nature.as_deref(), golden_hit["nature"].as_str(), "{id}");
                assert_eq!(
                    hit.etat.as_ref().map(LegalStatus::as_api_code),
                    golden_hit["etat"].as_str(),
                    "{id}"
                );
                assert_eq!(
                    hit.idcc.map(|idcc| idcc.to_string()).as_deref(),
                    golden_hit["idcc"].as_str(),
                    "{id}"
                );
                assert_eq!(
                    hit.raison_sociale.as_deref(),
                    golden_hit["raison_sociale"].as_str(),
                    "{id}"
                );
                assert_eq!(
                    Some(hit.contract().source_url.as_str()),
                    golden_hit["source_url"].as_str(),
                    "{id}"
                );
                let golden_title = repair_latin1_mojibake(golden_hit["title"].as_str().unwrap());
                assert_eq!(folded(hit.title.as_deref().unwrap()), folded(&golden_title), "{id}");
                let golden_articles = golden_hit["articles"].as_array().unwrap().len();
                if page.fond == Fond::Kali {
                    assert_eq!(golden_articles, 0, "{id}");
                    let expected = if id == "KALITEXT000005661929" { 1 } else { 3 };
                    assert_eq!(hit.articles.len(), expected, "{id}");
                } else {
                    assert_eq!(hit.articles.len(), golden_articles, "{id}");
                }
            }
        }
    }
}
