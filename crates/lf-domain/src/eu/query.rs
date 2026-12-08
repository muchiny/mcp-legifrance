//! Requêtes typées et constructeurs SPARQL (CELLAR) / HUDOC sûrs par construction (ADR-0043).
//!
//! **Anti-injection par construction (G3)** :
//! - [`EuTerms`] normalise en NFC et découpe la requête sur tout caractère non alphanumérique
//!   Unicode (`char::is_alphanumeric`), en préservant les accents français (Virtuoso `bif:contains`
//!   y est sensible, V-290). Aucun guillemet, apostrophe, barre oblique, accolade, point-virgule,
//!   parenthèse ni caractère de contrôle ne peut jamais subsister dans un mot ;
//! - [`EuDocId`](super::id::EuDocId), [`EuLanguage`] et [`CivilDate`] n'émettent que des valeurs
//!   de grammaires fermées.

use std::fmt::Write as _;
use std::num::NonZeroU32;

use unicode_normalization::UnicodeNormalization;

use crate::date::CivilDate;
use crate::error::DomainError;

use super::id::EuDocId;
use super::language::EuLanguage;
use super::source::EuSourceFilter;

/// Longueur maximale d'une requête `query` brute, en caractères Unicode.
pub const EU_QUERY_MAX_CHARS: usize = 200;
/// Nombre maximal de mots conservés dans une requête (évite un `bif:contains` surchargé).
pub const EU_QUERY_MAX_WORDS: usize = 12;
/// Nombre maximal de résultats par page (`page_size`).
pub const EU_PAGE_SIZE_MAX: u32 = 50;
/// Numéro de page maximal (`page * page_size <= 500`, borne raisonnable pour `OFFSET` SPARQL).
pub const EU_OFFSET_MAX: u32 = 500;

/// Mots de recherche normalisés (NFC, alphanumériques Unicode seuls, accents conservés).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EuTerms {
    words: Vec<String>,
}

impl EuTerms {
    /// Valide et découpe `raw` en mots alphanumériques Unicode (NFC, accents préservés).
    ///
    /// # Errors
    ///
    /// - [`DomainError::QueryTooLong`] si `raw` dépasse [`EU_QUERY_MAX_CHARS`] caractères ;
    /// - [`DomainError::QueryWithoutWords`] s'il ne reste aucun mot après filtrage.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let len = raw.chars().count();
        if len > EU_QUERY_MAX_CHARS {
            return Err(DomainError::QueryTooLong { len, max: EU_QUERY_MAX_CHARS });
        }
        let nfc: String = raw.nfc().collect();
        let mut words: Vec<String> = Vec::new();
        for piece in nfc.split(|c: char| !c.is_alphanumeric()) {
            if piece.is_empty() {
                continue;
            }
            if !words.iter().any(|existing| existing == piece) {
                words.push(piece.to_owned());
            }
        }
        if words.is_empty() {
            return Err(DomainError::QueryWithoutWords);
        }
        // Écarte les élisions d'une seule lettre (`d'asile`, `l'article`) lorsque des mots plus
        // longs ou des chiffres existent : Virtuoso `bif:contains` rejette souvent les jetons
        // alphabétiques d'un caractère.
        let keep = |w: &String| w.chars().count() >= 2 || w.chars().any(|c| c.is_ascii_digit());
        if words.iter().any(keep) {
            words.retain(keep);
        }
        words.truncate(EU_QUERY_MAX_WORDS);
        Ok(Self { words })
    }

    /// Mots normalisés, dans leur ordre d'apparition, sans doublon.
    #[must_use]
    pub fn words(&self) -> &[String] {
        &self.words
    }
}

/// Requête complète de recherche sur le droit européen (`fr_search_eu`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EuSearchQuery {
    /// Mots cherchés.
    pub terms: EuTerms,
    /// Source visée (`all`, `eurlex`, `cjue`, `cedh`).
    pub source: EuSourceFilter,
    /// Langue préférée (`fr` par défaut, `en`).
    pub language: EuLanguage,
    /// Date minimale (incluse).
    pub date_from: Option<CivilDate>,
    /// Date maximale (incluse).
    pub date_to: Option<CivilDate>,
    /// Page demandée (base 1).
    pub page: NonZeroU32,
    /// Taille de page (`1..=50`).
    pub page_size: NonZeroU32,
}

/// Types de ressources CELLAR retenus pour la législation et les traités (EUR-Lex, V-290).
const EURLEX_TYPES: &str = "\
<http://publications.europa.eu/resource/authority/resource-type/REG>, \
<http://publications.europa.eu/resource/authority/resource-type/DIR>, \
<http://publications.europa.eu/resource/authority/resource-type/DEC>, \
<http://publications.europa.eu/resource/authority/resource-type/TREATY>, \
<http://publications.europa.eu/resource/authority/resource-type/CONS_TEXT>";

/// Types de ressources CELLAR retenus pour la jurisprudence CJUE (hors `ABSTRACT_JUR`, V-290).
const CJUE_TYPES: &str = "\
<http://publications.europa.eu/resource/authority/resource-type/JUDG>, \
<http://publications.europa.eu/resource/authority/resource-type/ORDER>, \
<http://publications.europa.eu/resource/authority/resource-type/OPIN_AG>, \
<http://publications.europa.eu/resource/authority/resource-type/OPIN_JUR>, \
<http://publications.europa.eu/resource/authority/resource-type/VIEW_AG>, \
<http://publications.europa.eu/resource/authority/resource-type/RULING>";

/// Construit une requête SPARQL sûre pour la recherche CELLAR (`eurlex`, `cjue` ou `all`).
///
/// Renvoie `None` si `query.source` est [`EuSourceFilter::Cedh`] (servi par HUDOC seul).
#[must_use]
pub fn build_cellar_search_sparql(
    query: &EuSearchQuery,
    limit: u32,
    offset: u32,
) -> Option<String> {
    let type_filter = match query.source {
        EuSourceFilter::Cedh => return None,
        EuSourceFilter::EurLex => EURLEX_TYPES.to_owned(),
        EuSourceFilter::Cjue => CJUE_TYPES.to_owned(),
        EuSourceFilter::All => format!("{EURLEX_TYPES}, {CJUE_TYPES}"),
    };
    let bif_expr =
        query.terms.words().iter().map(|w| format!("'{w}'")).collect::<Vec<_>>().join(" AND ");
    let mut date_filters = String::new();
    if let Some(from) = query.date_from {
        let _ = write!(date_filters, "\n  FILTER(?date >= \"{from}\"^^xsd:date)");
    }
    if let Some(to) = query.date_to {
        let _ = write!(date_filters, "\n  FILTER(?date <= \"{to}\"^^xsd:date)");
    }
    let date_triple = if query.date_from.is_some() || query.date_to.is_some() {
        "?work cdm:work_date_document ?date ."
    } else {
        "OPTIONAL { ?work cdm:work_date_document ?date . }"
    };
    let lang_uri = query.language.cellar_uri();
    Some(format!(
        "PREFIX cdm: <http://publications.europa.eu/ontology/cdm#>\n\
         PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>\n\
         SELECT DISTINCT ?celex ?ecli ?date ?type ?title WHERE {{\n\
           ?expr cdm:expression_title ?title .\n\
           ?title bif:contains \"{bif_expr}\" .\n\
           ?expr cdm:expression_uses_language <{lang_uri}> ;\n\
                 cdm:expression_belongs_to_work ?work .\n\
           ?work cdm:resource_legal_id_celex ?celex ;\n\
                 cdm:work_has_resource-type ?type .\n\
           FILTER(?type IN ({type_filter}))\n\
           OPTIONAL {{ ?work cdm:case-law_ecli ?ecli . }}\n\
           {date_triple}{date_filters}\n\
         }}\n\
         ORDER BY DESC(?date) ASC(?celex)\n\
         LIMIT {limit} OFFSET {offset}"
    ))
}

/// Construit une requête SPARQL sûre pour charger les métadonnées et l'item XHTML/HTML CELLAR
/// d'un identifiant CELEX ou ECLI CJUE dans `language`.
///
/// Renvoie `None` si `id` vise HUDOC/CEDH.
#[must_use]
pub fn build_cellar_get_sparql(id: &EuDocId, language: EuLanguage) -> Option<String> {
    let lookup_clause = match id {
        EuDocId::Celex(celex) => {
            format!(
                "?work cdm:resource_legal_id_celex \"{celex}\"^^xsd:string .\n  \
                 BIND(\"{celex}\"^^xsd:string AS ?celex)\n  \
                 FILTER(?type != <http://publications.europa.eu/resource/authority/resource-type/ABSTRACT_JUR>)\n  \
                 OPTIONAL {{ ?work cdm:case-law_ecli ?ecli . }}"
            )
        }
        EuDocId::Ecli(ecli) if ecli.source() == super::source::EuSource::Cjue => {
            format!(
                "?work cdm:case-law_ecli \"{ecli}\"^^xsd:string .\n  \
                 BIND(\"{ecli}\"^^xsd:string AS ?ecli)\n  \
                 OPTIONAL {{ ?work cdm:resource_legal_id_celex ?celex . }}\n  \
                 FILTER(?type IN ({CJUE_TYPES}))"
            )
        }
        EuDocId::Ecli(_) | EuDocId::Hudoc(_) => return None,
    };
    let lang_uri = language.cellar_uri();
    Some(format!(
        "PREFIX cdm: <http://publications.europa.eu/ontology/cdm#>\n\
         PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>\n\
         SELECT DISTINCT ?celex ?ecli ?date ?type ?title ?mtype ?item WHERE {{\n\
           ?work cdm:work_has_resource-type ?type .\n\
           {lookup_clause}\n\
           OPTIONAL {{ ?work cdm:work_date_document ?date . }}\n\
           ?expr cdm:expression_belongs_to_work ?work ;\n\
                 cdm:expression_uses_language <{lang_uri}> ;\n\
                 cdm:expression_title ?title .\n\
           ?manif cdm:manifestation_manifests_expression ?expr ;\n\
                  cdm:manifestation_type ?mtype .\n\
           FILTER(?mtype IN (\"xhtml\"^^xsd:string, \"html\"^^xsd:string))\n\
           ?item cdm:item_belongs_to_manifestation ?manif .\n\
         }}\n\
         ORDER BY DESC(?mtype) ASC(?item)\n\
         LIMIT 10"
    ))
}

/// Filtre HUDOC de jurisprudence réelle (exclut communiqués `003-*` et affaires communiquées
/// non encore tranchées, V-292).
const HUDOC_CASELAW_FILTER: &str = "contentsitename:ECHR AND documentcollectionid2:\"CASELAW\" \
    AND (documentcollectionid2:\"JUDGMENTS\" OR documentcollectionid2:\"DECISIONS\" \
    OR documentcollectionid2:\"ADVISORYOPINIONS\")";

/// Construit une requête HUDOC sûre pour la recherche CEDH (`cedh` ou `all`).
///
/// Renvoie `None` si `query.source` vise uniquement `eurlex` ou `cjue`.
#[must_use]
pub fn build_hudoc_search_query(query: &EuSearchQuery) -> Option<String> {
    if !matches!(query.source, EuSourceFilter::All | EuSourceFilter::Cedh) {
        return None;
    }
    let words_expr =
        query.terms.words().iter().map(|w| format!("\"{w}\"")).collect::<Vec<_>>().join(" AND ");
    let mut out = format!(
        "{HUDOC_CASELAW_FILTER} AND (languageisocode=\"{}\") AND ({words_expr})",
        query.language.hudoc_code()
    );
    if let Some(from) = query.date_from {
        let _ = write!(out, " AND kpdate>=\"{from}T00:00:00.0Z\"");
    }
    if let Some(to) = query.date_to {
        let _ = write!(out, " AND kpdate<=\"{to}T23:59:59.0Z\"");
    }
    Some(out)
}

/// Construit une requête HUDOC sûre pour charger les métadonnées d'un document CEDH par
/// `HUDOC:<itemid>` ou `ECLI:CE:ECHR:…` (demande `FRE` et `ENG` pour permettre le repli explicite
/// en anglais si le français manque, ADR-0043).
///
/// Renvoie `None` si `id` vise CELLAR.
#[must_use]
pub fn build_hudoc_get_query(id: &EuDocId) -> Option<String> {
    match id {
        EuDocId::Hudoc(hudoc) => Some(format!("contentsitename:ECHR AND itemid:\"{hudoc}\"")),
        EuDocId::Ecli(ecli) if ecli.source() == super::source::EuSource::Cedh => Some(format!(
            "{HUDOC_CASELAW_FILTER} AND ecli:\"{ecli}\" \
             AND (languageisocode=\"FRE\" OR languageisocode=\"ENG\")"
        )),
        EuDocId::Celex(_) | EuDocId::Ecli(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    use super::*;

    fn sample_query(source: EuSourceFilter) -> EuSearchQuery {
        EuSearchQuery {
            terms: EuTerms::parse("protection des données!").unwrap(),
            source,
            language: EuLanguage::Fr,
            date_from: None,
            date_to: None,
            page: NonZeroU32::MIN,
            page_size: NonZeroU32::new(10).unwrap(),
        }
    }

    #[test]
    fn eu_terms_preserves_accents_dedups_and_strips_injection_chars() {
        let terms = EuTerms::parse("données \"OR\" '1=1' ; DROP } données TVA").unwrap();
        assert_eq!(terms.words(), ["données", "OR", "1", "DROP", "TVA"]);

        // Élisions françaises d'une lettre écartées quand des mots plus longs ou des chiffres
        // existent, conservées quand la requête ne contient que des lettres isolées.
        let elided = EuTerms::parse("droit d'asile à l'article 8").unwrap();
        assert_eq!(elided.words(), ["droit", "asile", "article", "8"]);
        assert_eq!(EuTerms::parse("a b").unwrap().words(), ["a", "b"]);

        // Dépassement du nombre de mots : tronqué à EU_QUERY_MAX_WORDS.
        let many = (1..=20).map(|i| format!("mot{i}")).collect::<Vec<_>>().join(" ");
        assert_eq!(EuTerms::parse(&many).unwrap().words().len(), EU_QUERY_MAX_WORDS);

        // Sans mot ou trop long -> erreurs typées ; longueur exacte EU_QUERY_MAX_CHARS -> Ok.
        assert_eq!(EuTerms::parse("   \"';{}()  "), Err(DomainError::QueryWithoutWords));
        let exact_max = "a".repeat(EU_QUERY_MAX_CHARS);
        assert_eq!(EuTerms::parse(&exact_max).unwrap().words(), [exact_max.as_str()]);
        let too_long = "a".repeat(EU_QUERY_MAX_CHARS + 1);
        assert_eq!(
            EuTerms::parse(&too_long),
            Err(DomainError::QueryTooLong { len: EU_QUERY_MAX_CHARS + 1, max: EU_QUERY_MAX_CHARS })
        );
    }

    #[test]
    fn cellar_sparql_builders_cover_all_sources_dates_and_ids() {
        assert_eq!(build_cellar_search_sparql(&sample_query(EuSourceFilter::Cedh), 10, 0), None);

        let eurlex =
            build_cellar_search_sparql(&sample_query(EuSourceFilter::EurLex), 11, 0).unwrap();
        assert!(eurlex.contains("bif:contains \"'protection' AND 'des' AND 'données'\""));
        assert!(eurlex.contains("resource-type/REG"));
        assert!(!eurlex.contains("resource-type/JUDG"));
        assert!(eurlex.contains("OPTIONAL { ?work cdm:case-law_ecli ?ecli . }"));
        assert!(eurlex.contains("OPTIONAL { ?work cdm:work_date_document ?date . }"));
        assert!(eurlex.contains("ORDER BY DESC(?date) ASC(?celex)"));
        assert!(eurlex.contains("LIMIT 11 OFFSET 0"));

        let mut cjue_q = sample_query(EuSourceFilter::Cjue);
        cjue_q.date_from = CivilDate::new(2020, 1, 1);
        cjue_q.date_to = CivilDate::new(2025, 12, 31);
        cjue_q.language = EuLanguage::En;
        let cjue = build_cellar_search_sparql(&cjue_q, 6, 5).unwrap();
        assert!(cjue.contains("resource-type/JUDG"));
        assert!(!cjue.contains("resource-type/REG"));
        assert!(cjue.contains("OPTIONAL { ?work cdm:case-law_ecli ?ecli . }"));
        assert!(cjue.contains("/language/ENG>"));
        assert!(cjue.contains("FILTER(?date >= \"2020-01-01\"^^xsd:date)"));
        assert!(cjue.contains("FILTER(?date <= \"2025-12-31\"^^xsd:date)"));
        assert!(!cjue.contains("OPTIONAL { ?work cdm:work_date_document ?date . }"));
        assert!(cjue.contains("LIMIT 6 OFFSET 5"));

        // Une seule borne de date suffit à exiger le triple de date (pas OPTIONAL).
        let mut from_only = sample_query(EuSourceFilter::EurLex);
        from_only.date_from = CivilDate::new(2020, 1, 1);
        let built_from = build_cellar_search_sparql(&from_only, 10, 0).unwrap();
        assert!(!built_from.contains("OPTIONAL { ?work cdm:work_date_document ?date . }"));
        assert!(built_from.contains("?work cdm:work_date_document ?date ."));

        let all = build_cellar_search_sparql(&sample_query(EuSourceFilter::All), 11, 0).unwrap();
        assert!(all.contains("resource-type/REG") && all.contains("resource-type/JUDG"));

        let get_celex =
            build_cellar_get_sparql(&EuDocId::parse("32016R0679").unwrap(), EuLanguage::Fr)
                .unwrap();
        assert!(get_celex.contains("\"32016R0679\"^^xsd:string"));
        assert!(get_celex.contains("FILTER(?type != <http://publications.europa.eu/resource/authority/resource-type/ABSTRACT_JUR>)"));
        assert!(
            get_celex.contains("FILTER(?mtype IN (\"xhtml\"^^xsd:string, \"html\"^^xsd:string))")
        );
        assert!(get_celex.contains("ORDER BY DESC(?mtype) ASC(?item)"));

        let get_ecli =
            build_cellar_get_sparql(&EuDocId::parse("ECLI:EU:C:2020:559").unwrap(), EuLanguage::En)
                .unwrap();
        assert!(get_ecli.contains("\"ECLI:EU:C:2020:559\"^^xsd:string"));
        assert!(get_ecli.contains("resource-type/JUDG"));

        assert_eq!(
            build_cellar_get_sparql(
                &EuDocId::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap(),
                EuLanguage::Fr,
            ),
            None
        );
        assert_eq!(
            build_cellar_get_sparql(&EuDocId::parse("HUDOC:001-145240").unwrap(), EuLanguage::Fr),
            None
        );
    }

    #[test]
    fn hudoc_query_builders_cover_search_dates_and_ids() {
        assert_eq!(build_hudoc_search_query(&sample_query(EuSourceFilter::EurLex)), None);
        assert_eq!(build_hudoc_search_query(&sample_query(EuSourceFilter::Cjue)), None);

        let mut q = sample_query(EuSourceFilter::Cedh);
        q.date_from = CivilDate::new(2025, 1, 1);
        q.date_to = CivilDate::new(2025, 12, 31);
        let built = build_hudoc_search_query(&q).unwrap();
        assert!(built.contains("documentcollectionid2:\"CASELAW\""));
        assert!(built.contains("languageisocode=\"FRE\""));
        assert!(built.contains("(\"protection\" AND \"des\" AND \"données\")"));
        assert!(built.contains("kpdate>=\"2025-01-01T00:00:00.0Z\""));
        assert!(built.contains("kpdate<=\"2025-12-31T23:59:59.0Z\""));

        let all = build_hudoc_search_query(&sample_query(EuSourceFilter::All)).unwrap();
        assert!(!all.contains("kpdate>="));

        let by_item = build_hudoc_get_query(&EuDocId::parse("HUDOC:001-145240").unwrap()).unwrap();
        assert_eq!(by_item, "contentsitename:ECHR AND itemid:\"001-145240\"");
        let by_ecli =
            build_hudoc_get_query(&EuDocId::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap())
                .unwrap();
        assert!(by_ecli.contains("ecli:\"ECLI:CE:ECHR:2014:0701JUD004383511\""));
        assert!(by_ecli.contains("languageisocode=\"FRE\" OR languageisocode=\"ENG\""));

        assert_eq!(build_hudoc_get_query(&EuDocId::parse("32016R0679").unwrap()), None);
        assert_eq!(build_hudoc_get_query(&EuDocId::parse("ECLI:EU:C:2020:559").unwrap()), None);
    }

    proptest! {
        #[test]
        fn eu_terms_never_emits_non_alphanumeric_characters(raw in "\\PC{0,120}") {
            if let Ok(terms) = EuTerms::parse(&raw) {
                prop_assert!(!terms.words().is_empty());
                prop_assert!(terms.words().len() <= EU_QUERY_MAX_WORDS);
                for w in terms.words() {
                    prop_assert!(w.chars().all(char::is_alphanumeric));
                }
            }
        }
    }
}
