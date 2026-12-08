//! Client CELLAR (`publications.europa.eu`) pour EUR-Lex et la jurisprudence CJUE (ADR-0043,
//! V-290, V-291).
//!
//! - Recherche et métadonnées par SPARQL JSON (`https://publications.europa.eu/webapi/rdf/sparql`) ;
//! - Lecture directe du corps XHTML/HTML par assemblage du [`CellarItemPath`] validé sur l'origine
//!   HTTPS fixée `https://publications.europa.eu/resource/cellar/` (aucune URL HTTP RDF n'est
//!   suivie directement).

use std::collections::HashSet;

use lf_application::ports::EuLawError;
use lf_domain::{
    date::CivilDate,
    eu::{
        CelexId, CellarItemPath, EuDoc, EuDocId, EuEcli, EuLanguage, EuResourceKind, EuSearchHit,
        EuSource, EuSourceUrl, clean_eu_title, eu_citation,
    },
    text::LongText,
};
use reqwest::Url;
use serde::Deserialize;

/// Endpoint SPARQL officiel de l'Office des publications de l'UE (CELLAR).
pub const CELLAR_SPARQL_URL: &str = "https://publications.europa.eu/webapi/rdf/sparql";

/// Origine HTTPS fixe des ressources CELLAR (zéro `http://`, zéro redirection).
pub const CELLAR_RESOURCE_BASE_URL: &str = "https://publications.europa.eu/resource/cellar/";

#[derive(Debug, Deserialize)]
struct SparqlResponse {
    results: SparqlResults,
}

#[derive(Debug, Deserialize)]
struct SparqlResults {
    bindings: Vec<SparqlBinding>,
}

#[derive(Debug, Deserialize)]
struct SparqlBinding {
    celex: Option<SparqlValue>,
    ecli: Option<SparqlValue>,
    date: Option<SparqlValue>,
    #[serde(rename = "type")]
    resource_type: Option<SparqlValue>,
    title: Option<SparqlValue>,
    mtype: Option<SparqlValue>,
    item: Option<SparqlValue>,
}

#[derive(Debug, Deserialize)]
struct SparqlValue {
    value: String,
}

/// Métadonnées CELLAR résolues avant téléchargement du corps XHTML/HTML.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CellarDocMeta {
    pub(crate) id: EuDocId,
    pub(crate) source: EuSource,
    pub(crate) kind: EuResourceKind,
    pub(crate) title: String,
    pub(crate) date: Option<CivilDate>,
    pub(crate) ecli: Option<EuEcli>,
    pub(crate) celex: Option<CelexId>,
    pub(crate) language: EuLanguage,
    pub(crate) citation: String,
    pub(crate) source_url: EuSourceUrl,
    pub(crate) item_path: CellarItemPath,
}

/// Construit l'URL GET SPARQL à partir d'une base fixée et d'une requête sûre.
pub(crate) fn sparql_url(base: &str, sparql: &str) -> Result<Url, EuLawError> {
    Url::parse_with_params(base, &[("query", sparql)])
        .map_err(|_| EuLawError::Decode { detail: "invalid CELLAR SPARQL endpoint URL".to_owned() })
}

/// Joint un chemin CELLAR déjà validé sur la base HTTPS fixée.
pub(crate) fn resource_url(base: &str, path: &CellarItemPath) -> Result<Url, EuLawError> {
    let base_trimmed = base.trim_end_matches('/');
    Url::parse(&format!("{base_trimmed}/{}", path.as_str()))
        .map_err(|_| EuLawError::Decode { detail: "invalid CELLAR resource URL".to_owned() })
}

/// Décode une réponse SPARQL de recherche (`limit = page_size + 1`), dédoublonne par identifiant
/// et détermine `has_more` sur le nombre brut de liaisons avant dédoublonnage (CR #4).
pub(crate) fn parse_search(
    body: &[u8],
    language: EuLanguage,
    page_size: usize,
) -> Result<(Vec<EuSearchHit>, bool), EuLawError> {
    let parsed: SparqlResponse = serde_json::from_slice(body)
        .map_err(|_| EuLawError::Decode { detail: "invalid CELLAR SPARQL JSON".to_owned() })?;
    let has_more = parsed.results.bindings.len() > page_size;
    let mut hits = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for row in parsed.results.bindings {
        if hits.len() == page_size {
            break;
        }
        let Some(celex_raw) = row.celex.as_ref().map(|v| v.value.as_str()) else { continue };
        let Ok(celex) = CelexId::parse(celex_raw) else { continue };
        let kind = row
            .resource_type
            .as_ref()
            .map_or(EuResourceKind::Other, |v| EuResourceKind::from_cellar_uri(&v.value));
        let ecli = row.ecli.as_ref().and_then(|v| EuEcli::parse(&v.value).ok());
        let date = row.date.as_ref().and_then(|v| CivilDate::parse(&v.value).ok());
        let title = row.title.as_ref().map_or_else(String::new, |v| clean_eu_title(&v.value));

        let source = kind.source().unwrap_or_else(|| celex.source());
        let (id, source_url) = match (source, &ecli) {
            (EuSource::Cjue, Some(e)) => {
                (EuDocId::Ecli(e.clone()), EuSourceUrl::for_cjue_ecli(e, language))
            }
            _ => (EuDocId::Celex(celex.clone()), EuSourceUrl::for_celex(&celex, language)),
        };
        let key = id.canonical();
        if !seen.insert(key) {
            continue;
        }
        let citation = eu_citation(source, &id, &title, date, ecli.as_ref(), Some(&celex));
        hits.push(EuSearchHit {
            id,
            source,
            kind,
            title,
            date,
            ecli,
            language,
            citation,
            source_url,
        });
    }
    Ok((hits, has_more))
}

/// Décode la réponse SPARQL de lecture (`get`), rejette les résumés `ABSTRACT_JUR`, vérifie la
/// cohérence d'identifiant amont, rejette toute URI hors origine CELLAR et classe les candidats
/// de façon déterministe (`xhtml` > `html`, nature connue > `Other`, `/DOC_1` > annexe).
pub(crate) fn parse_get_meta(
    body: &[u8],
    requested: &EuDocId,
    language: EuLanguage,
) -> Result<CellarDocMeta, EuLawError> {
    let parsed: SparqlResponse = serde_json::from_slice(body)
        .map_err(|_| EuLawError::Decode { detail: "invalid CELLAR SPARQL JSON".to_owned() })?;
    if parsed.results.bindings.is_empty() {
        return Err(EuLawError::NotFound);
    }

    let mut chosen: Option<((bool, bool, bool), CellarDocMeta)> = None;
    let mut rejected_uri = false;
    let mut mismatched_id = false;

    for row in parsed.results.bindings {
        if row.resource_type.as_ref().is_some_and(|v| v.value.ends_with("/ABSTRACT_JUR")) {
            continue;
        }
        let Some(item_raw) = row.item.as_ref().map(|v| v.value.as_str()) else { continue };
        let Some(item_path) = CellarItemPath::parse_rdf_uri(item_raw) else {
            rejected_uri = true;
            continue;
        };
        let row_celex = row.celex.as_ref().and_then(|v| CelexId::parse(&v.value).ok());
        let row_ecli = row.ecli.as_ref().and_then(|v| EuEcli::parse(&v.value).ok());
        if matches!(requested, EuDocId::Celex(req) if row_celex.as_ref().is_some_and(|c| c != req))
            || matches!(requested, EuDocId::Ecli(req) if row_ecli.as_ref().is_some_and(|e| e != req))
        {
            mismatched_id = true;
            continue;
        }
        let is_xhtml = row.mtype.as_ref().is_some_and(|v| v.value.eq_ignore_ascii_case("xhtml"));
        let celex = row_celex.or_else(|| match requested {
            EuDocId::Celex(c) => Some(c.clone()),
            _ => None,
        });
        let ecli = row_ecli.or_else(|| match requested {
            EuDocId::Ecli(e) => Some(e.clone()),
            _ => None,
        });
        let kind = row
            .resource_type
            .as_ref()
            .map_or(EuResourceKind::Other, |v| EuResourceKind::from_cellar_uri(&v.value));
        let date = row.date.as_ref().and_then(|v| CivilDate::parse(&v.value).ok());
        let title = row.title.as_ref().map_or_else(String::new, |v| clean_eu_title(&v.value));
        let source = kind.source().unwrap_or_else(|| requested.source());
        let (id, source_url) = match (source, &ecli, &celex) {
            (EuSource::Cjue, Some(e), _) => {
                (EuDocId::Ecli(e.clone()), EuSourceUrl::for_cjue_ecli(e, language))
            }
            (_, _, Some(c)) => (EuDocId::Celex(c.clone()), EuSourceUrl::for_celex(c, language)),
            _ => continue,
        };
        let rank =
            (is_xhtml, kind != EuResourceKind::Other, item_path.as_str().ends_with("/DOC_1"));
        let citation = eu_citation(source, &id, &title, date, ecli.as_ref(), celex.as_ref());
        let meta = CellarDocMeta {
            id,
            source,
            kind,
            title,
            date,
            ecli,
            celex,
            language,
            citation,
            source_url,
            item_path,
        };
        if chosen.as_ref().is_none_or(|(prev_rank, _)| rank > *prev_rank) {
            chosen = Some((rank, meta));
        }
    }

    if let Some((_, meta)) = chosen {
        Ok(meta)
    } else if rejected_uri {
        Err(EuLawError::Decode { detail: "cellar item URI rejected".to_owned() })
    } else if mismatched_id {
        Err(EuLawError::Decode { detail: "cellar response id mismatch".to_owned() })
    } else {
        Err(EuLawError::NotFound)
    }
}

/// Convertit le corps XHTML/HTML CELLAR en [`EuDoc`] canonique via `LongText::from_html`.
pub(crate) fn build_doc(meta: CellarDocMeta, html_bytes: &[u8]) -> EuDoc {
    let html = String::from_utf8_lossy(html_bytes);
    // `html_bytes` est plafonné à 8 Mio (`GET_MAX_BYTES`), donc son texte est toujours <= 8 388 608
    // caractères (< 16 000 000, garde de `LongText`).
    let text = LongText::from_html(&html).unwrap_or_default();
    EuDoc {
        id: meta.id,
        source: meta.source,
        kind: meta.kind,
        title: meta.title,
        date: meta.date,
        ecli: meta.ecli,
        celex: meta.celex,
        language: meta.language,
        fallback_from: None,
        respondent: None,
        articles: Vec::new(),
        citation: meta.citation,
        source_url: meta.source_url,
        text,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::testing::fixture;

    #[test]
    fn parses_real_cellar_search_fixtures_and_detects_has_more() {
        let eurlex = fixture("cellar-search-eurlex.json");
        let (hits, has_more) = parse_search(&eurlex, EuLanguage::Fr, 5).unwrap();
        assert_eq!(hits.len(), 5);
        assert!(has_more);
        assert_eq!(hits[0].id.canonical(), "CELEX:32026R1165");
        assert_eq!(hits[0].source, EuSource::EurLex);
        assert_eq!(hits[0].kind, EuResourceKind::Regulation);
        assert_eq!(hits[0].date, CivilDate::new(2026, 5, 20));

        let (exact_hits, exact_more) = parse_search(&eurlex, EuLanguage::Fr, 10).unwrap();
        assert_eq!((exact_hits.len(), exact_more), (10, false));
        let (all_hits, no_more) = parse_search(&eurlex, EuLanguage::Fr, 20).unwrap();
        assert_eq!(all_hits.len(), 10);
        assert!(!no_more);

        let cjue = fixture("cellar-search-cjue.json");
        let (cjue_hits, _) = parse_search(&cjue, EuLanguage::Fr, 10).unwrap();
        assert_ne!(cjue_hits.len(), 0);
        assert_eq!(cjue_hits[0].source, EuSource::Cjue);
        assert!(cjue_hits[0].id.canonical().starts_with("ECLI:EU:"));
        assert!(!cjue_hits[0].title.contains('#'));

        // Dédoublonnage + ligne sans celex ignorée + has_more sur liaisons brutes + JSON invalide.
        let dup = br#"{"results":{"bindings":[
            {"title":{"value":"no celex"}},
            {"celex":{"value":"BAD"}},
            {"celex":{"value":"62018CJ0311"},"type":{"value":"http://x/OTHER"},"title":{"value":"A"}},
            {"celex":{"value":"62018CJ0311"},"type":{"value":"http://x/OTHER"},"title":{"value":"A"}}
        ]}}"#;
        let (deduped, more) = parse_search(dup, EuLanguage::Fr, 5).unwrap();
        assert_eq!((deduped.len(), more), (1, false));
        assert_eq!(deduped[0].source, EuSource::Cjue);
        let (deduped_has_more, more_raw) = parse_search(dup, EuLanguage::Fr, 3).unwrap();
        assert_eq!((deduped_has_more.len(), more_raw), (1, true));
        assert!(parse_search(b"not json", EuLanguage::Fr, 5).is_err());
    }

    #[test]
    fn parses_real_cellar_get_fixtures_filters_abstracts_and_blocks_ssrf_uri() {
        let tfue_id = EuDocId::parse("12012E063").unwrap();
        let meta =
            parse_get_meta(&fixture("cellar-get-celex.json"), &tfue_id, EuLanguage::Fr).unwrap();
        assert_eq!(meta.kind, EuResourceKind::Treaty);
        assert_eq!(meta.item_path.as_str(), "036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1");
        let doc = build_doc(meta, &fixture("cellar-tfue63.xhtml"));
        assert!(doc.text.as_str().contains("mouvements de capitaux"));

        // ECLI fixture contient JUDG et ABSTRACT_JUR -> choisit JUDG.
        let schrems = EuDocId::parse("ECLI:EU:C:2020:559").unwrap();
        let meta =
            parse_get_meta(&fixture("cellar-get-ecli.json"), &schrems, EuLanguage::Fr).unwrap();
        assert_eq!(meta.kind, EuResourceKind::CjueJudgment);
        assert_eq!(meta.id, schrems);
        assert_eq!(meta.celex.as_ref().map(CelexId::as_str), Some("62018CJ0311"));

        // Requête par CELEX CJUE avec colonne `ecli` présente -> promeut l'ECLI.
        let celex_with_ecli = br#"{"results":{"bindings":[
            {"celex":{"value":"62018CJ0311"},"ecli":{"value":"ECLI:EU:C:2020:559"},"type":{"value":"http://x/JUDG"},"mtype":{"value":"xhtml"},"item":{"value":"http://publications.europa.eu/resource/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1"}}
        ]}}"#;
        let promoted = parse_get_meta(
            celex_with_ecli,
            &EuDocId::parse("62018CJ0311").unwrap(),
            EuLanguage::Fr,
        )
        .unwrap();
        assert_eq!(promoted.id, schrems);
        assert_eq!(promoted.ecli.as_ref().map(EuEcli::as_str), Some("ECLI:EU:C:2020:559"));

        // ECLI sans colonne celex + type inconnu -> garde source CJUE de l'id demandé.
        let no_celex = br#"{"results":{"bindings":[
            {"type":{"value":"http://x/OTHER"},"mtype":{"value":"xhtml"},"item":{"value":"http://publications.europa.eu/resource/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1"}}
        ]}}"#;
        let ecli_only = parse_get_meta(no_celex, &schrems, EuLanguage::Fr).unwrap();
        assert_eq!((ecli_only.source, ecli_only.celex), (EuSource::Cjue, None));
        // Requested HUDOC sans celex ni ecli dans la ligne -> continue -> NotFound.
        let hudoc_req = EuDocId::parse("HUDOC:001-145240").unwrap();
        assert_eq!(parse_get_meta(no_celex, &hudoc_req, EuLanguage::Fr), Err(EuLawError::NotFound));

        // Directive consolidée sans colonne celex -> reprend l'id demandé.
        let cons = EuDocId::parse("02006L0112-20250414").unwrap();
        let meta = parse_get_meta(&fixture("cellar-get-cons.json"), &cons, EuLanguage::Fr).unwrap();
        assert_eq!(meta.id, cons);
        assert_eq!(meta.kind, EuResourceKind::ConsolidatedText);

        // Classement déterministe : xhtml > html, nature connue > Other, /DOC_1 > annexe.
        let pref = br#"{"results":{"bindings":[
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/REG"},"mtype":{"value":"html"},"item":{"value":"http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0001.01/DOC_1"}},
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/OTHER"},"mtype":{"value":"xhtml"},"item":{"value":"http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0002.01/DOC_1"}},
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/REG"},"mtype":{"value":"xhtml"},"item":{"value":"http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0009.03/DOC_2"}},
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/REG"},"mtype":{"value":"xhtml"},"item":{"value":"http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0009.03/DOC_1"}},
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/REG"},"mtype":{"value":"xhtml"},"item":{"value":"http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0099.99/DOC_1"}},
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/REG"},"mtype":{"value":"html"},"item":{"value":"http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0001.02/DOC_2"}}
        ]}}"#;
        let chosen =
            parse_get_meta(pref, &EuDocId::parse("32016R0679").unwrap(), EuLanguage::Fr).unwrap();
        assert_eq!(chosen.kind, EuResourceKind::Regulation);
        assert!(chosen.item_path.as_str().ends_with(".0009.03/DOC_1"));

        // Cohérence d'identifiant amont : la fixture contient 12012E063 et 32011D0833 ; un autre
        // CELEX ou ECLI échoue en Decode.
        let dec_id = EuDocId::parse("32011D0833").unwrap();
        let dec_meta =
            parse_get_meta(&fixture("cellar-get-celex.json"), &dec_id, EuLanguage::Fr).unwrap();
        assert_eq!(dec_meta.id, dec_id);
        assert_eq!(
            parse_get_meta(
                &fixture("cellar-get-celex.json"),
                &EuDocId::parse("32016R0679").unwrap(),
                EuLanguage::Fr,
            ),
            Err(EuLawError::Decode { detail: "cellar response id mismatch".to_owned() })
        );
        let wrong_ecli = br#"{"results":{"bindings":[
            {"celex":{"value":"62018CJ0311"},"ecli":{"value":"ECLI:EU:C:2020:559"},"type":{"value":"http://x/JUDG"},"mtype":{"value":"xhtml"},"item":{"value":"http://publications.europa.eu/resource/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1"}}
        ]}}"#;
        assert_eq!(
            parse_get_meta(
                wrong_ecli,
                &EuDocId::parse("ECLI:EU:C:2015:123").unwrap(),
                EuLanguage::Fr,
            ),
            Err(EuLawError::Decode { detail: "cellar response id mismatch".to_owned() })
        );

        // SSRF : URI hors publications.europa.eu -> Decode, jamais suivie.
        let ssrf = br#"{"results":{"bindings":[
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/REG"},"mtype":{"value":"xhtml"},"item":{"value":"http://169.254.169.254/latest/meta-data"}}
        ]}}"#;
        assert_eq!(
            parse_get_meta(ssrf, &EuDocId::parse("32016R0679").unwrap(), EuLanguage::Fr),
            Err(EuLawError::Decode { detail: "cellar item URI rejected".to_owned() })
        );

        // Bindings vides ou ABSTRACT_JUR seul -> NotFound.
        assert_eq!(
            parse_get_meta(br#"{"results":{"bindings":[]}}"#, &tfue_id, EuLanguage::Fr),
            Err(EuLawError::NotFound)
        );
        let abs_only = br#"{"results":{"bindings":[
            {"type":{"value":"http://x/ABSTRACT_JUR"},"item":{"value":"http://publications.europa.eu/resource/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1"}},
            {"type":{"value":"http://x/OTHER"}}
        ]}}"#;
        assert_eq!(parse_get_meta(abs_only, &schrems, EuLanguage::Fr), Err(EuLawError::NotFound));
        assert!(parse_get_meta(b"{bad", &tfue_id, EuLanguage::Fr).is_err());

        // URL builders (valide + invalide).
        assert!(
            sparql_url(CELLAR_SPARQL_URL, "SELECT 1")
                .unwrap()
                .as_str()
                .starts_with(CELLAR_SPARQL_URL)
        );
        assert!(sparql_url("not a url", "SELECT 1").is_err());
        let path = CellarItemPath::parse_rdf_uri("http://publications.europa.eu/resource/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1").unwrap();
        assert_eq!(
            resource_url(CELLAR_RESOURCE_BASE_URL, &path).unwrap().as_str(),
            "https://publications.europa.eu/resource/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1"
        );
        assert!(resource_url("not a url", &path).is_err());
    }
}
