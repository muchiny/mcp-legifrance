//! Client HUDOC (`hudoc.echr.coe.int`) pour la jurisprudence de la Cour européenne des droits de
//! l'homme (ADR-0043, V-292).
//!
//! - Recherche et métadonnées par `GET /app/query/results` avec `sort=kpdate Descending`
//!   **obligatoire** (sinon HUDOC répond HTTP 404, V-292) ;
//! - Corps HTML complet par `GET /app/conversion/docx/html/body?library=ECHR&id=<itemid>` (méthode
//!   `GET` seule ; converti par `LongText::from_html` qui retire `<style>…</style>`).

use std::collections::HashSet;

use lf_application::ports::EuLawError;
use lf_domain::{
    date::CivilDate,
    eu::{
        EU_ARTICLE_MAX_CHARS, EU_MAX_ARTICLES, EU_RESPONDENT_MAX_CHARS, EuDoc, EuDocId, EuEcli,
        EuLanguage, EuResourceKind, EuSearchHit, EuSource, EuSourceUrl, HudocId, clean_eu_meta,
        clean_eu_title, eu_citation,
    },
    text::LongText,
};
use reqwest::Url;
use serde::Deserialize;

/// Endpoint JSON de recherche et métadonnées HUDOC.
pub const HUDOC_QUERY_URL: &str = "https://hudoc.echr.coe.int/app/query/results";

/// Endpoint HTML du corps de décision HUDOC (`GET` seul).
pub const HUDOC_BODY_URL: &str = "https://hudoc.echr.coe.int/app/conversion/docx/html/body";

/// Colonnes demandées à HUDOC.
const HUDOC_SELECT: &str =
    "itemid,docname,ecli,kpdate,kpdateastext,doctype,languageisocode,respondent,article";

/// Tri obligatoire pour `/app/query/results` (sans `sort`, HUDOC répond HTTP 404).
const HUDOC_SORT: &str = "kpdate Descending";

#[derive(Debug, Deserialize)]
struct HudocResponse {
    resultcount: Option<u64>,
    #[serde(default)]
    results: Vec<HudocRow>,
}

#[derive(Debug, Deserialize)]
struct HudocRow {
    columns: HudocColumns,
}

#[derive(Debug, Deserialize)]
struct HudocColumns {
    itemid: Option<String>,
    docname: Option<String>,
    ecli: Option<String>,
    kpdate: Option<String>,
    kpdateastext: Option<String>,
    doctype: Option<String>,
    languageisocode: Option<String>,
    respondent: Option<String>,
    article: Option<String>,
}

/// Métadonnées HUDOC résolues avant téléchargement du corps HTML.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct HudocDocMeta {
    pub(crate) itemid: HudocId,
    pub(crate) id: EuDocId,
    pub(crate) kind: EuResourceKind,
    pub(crate) title: String,
    pub(crate) date: Option<CivilDate>,
    pub(crate) ecli: Option<EuEcli>,
    pub(crate) language: EuLanguage,
    pub(crate) fallback_from: Option<EuLanguage>,
    pub(crate) respondent: Option<String>,
    pub(crate) articles: Vec<String>,
    pub(crate) citation: String,
    pub(crate) source_url: EuSourceUrl,
}

/// Construit l'URL GET `/app/query/results` avec `sort=kpdate Descending`.
pub(crate) fn query_url(
    base: &str,
    query: &str,
    start: u32,
    length: u32,
) -> Result<Url, EuLawError> {
    let start_s = start.to_string();
    let len_s = length.to_string();
    Url::parse_with_params(
        base,
        &[
            ("query", query),
            ("select", HUDOC_SELECT),
            ("sort", HUDOC_SORT),
            ("start", start_s.as_str()),
            ("length", len_s.as_str()),
        ],
    )
    .map_err(|_| EuLawError::Decode { detail: "invalid HUDOC query URL".to_owned() })
}

/// Construit l'URL GET `/app/conversion/docx/html/body?library=ECHR&id=<itemid>`.
pub(crate) fn body_url(base: &str, id: &HudocId) -> Result<Url, EuLawError> {
    Url::parse_with_params(base, &[("library", "ECHR"), ("id", id.as_str())])
        .map_err(|_| EuLawError::Decode { detail: "invalid HUDOC body URL".to_owned() })
}

/// Parse une date HUDOC (`kpdate` ISO `YYYY-MM-DD…` d'abord, puis `kpdateastext` `DD/MM/YYYY…`).
fn parse_hudoc_date(kpdate: Option<&str>, kpdateastext: Option<&str>) -> Option<CivilDate> {
    if let Some(iso) = kpdate.and_then(|s| s.get(..10))
        && let Ok(date) = CivilDate::parse(iso)
    {
        return Some(date);
    }
    let first_token = kpdateastext?.split_whitespace().next()?;
    CivilDate::from_french(first_token)
}

/// Parse, nettoie (invisibles/bidi/contrôles), dédoublonne et borne à [`EU_MAX_ARTICLES`] la
/// liste `article` séparée par `;`.
fn parse_articles(raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw else { return Vec::new() };
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for part in raw.split(';') {
        let cleaned = clean_eu_meta(part, EU_ARTICLE_MAX_CHARS);
        if cleaned.is_empty() || !seen.insert(cleaned.clone()) {
            continue;
        }
        out.push(cleaned);
        if out.len() == EU_MAX_ARTICLES {
            break;
        }
    }
    out
}

/// Décode une page de recherche HUDOC (ne retient que la vraie jurisprudence : arrêts, décisions
/// et avis consultatifs ; écarte communiqués et affaires communiquées) et retourne aussi le
/// nombre brut de lignes reçues (`raw_count`) pour le calcul exact de `has_more`.
pub(crate) fn parse_search(
    body: &[u8],
    page_size: usize,
) -> Result<(Vec<EuSearchHit>, Option<u64>, usize), EuLawError> {
    let parsed: HudocResponse = serde_json::from_slice(body)
        .map_err(|_| EuLawError::Decode { detail: "invalid HUDOC JSON".to_owned() })?;
    let raw_count = parsed.results.len();
    let mut hits = Vec::new();
    for row in parsed.results {
        if hits.len() == page_size {
            break;
        }
        let cols = row.columns;
        let kind = cols
            .doctype
            .as_deref()
            .map_or(EuResourceKind::Other, EuResourceKind::from_hudoc_doctype);
        if kind == EuResourceKind::Other {
            continue;
        }
        let Some(itemid) = cols.itemid.as_deref().and_then(|s| HudocId::parse(s).ok()) else {
            continue;
        };
        let language = cols
            .languageisocode
            .as_deref()
            .and_then(EuLanguage::from_hudoc_code)
            .unwrap_or(EuLanguage::Fr);
        let ecli = cols.ecli.as_deref().and_then(|s| EuEcli::parse(s).ok());
        let date = parse_hudoc_date(cols.kpdate.as_deref(), cols.kpdateastext.as_deref());
        let title = cols.docname.as_deref().map_or_else(String::new, clean_eu_title);
        let id = EuDocId::Hudoc(itemid.clone());
        let source_url = EuSourceUrl::for_hudoc(&itemid, language);
        let citation = eu_citation(EuSource::Cedh, &id, &title, date, ecli.as_ref(), None);
        hits.push(EuSearchHit {
            id,
            source: EuSource::Cedh,
            kind,
            title,
            date,
            ecli,
            language,
            citation,
            source_url,
        });
    }
    Ok((hits, parsed.resultcount, raw_count))
}

/// Sélectionne le document HUDOC correspondant à l'identifiant et à la langue demandés, ou se
/// replie explicitement sur l'autre langue (`fr` ↔ `en`) en renseignant `fallback_from`.
pub(crate) fn select_get_meta(
    body: &[u8],
    requested_id: &EuDocId,
    requested_lang: EuLanguage,
) -> Result<HudocDocMeta, EuLawError> {
    let parsed: HudocResponse = serde_json::from_slice(body)
        .map_err(|_| EuLawError::Decode { detail: "invalid HUDOC JSON".to_owned() })?;
    let mut best: Option<HudocDocMeta> = None;
    let mut mismatched = false;

    for row in parsed.results {
        let cols = row.columns;
        let Some(itemid) = cols.itemid.as_deref().and_then(|s| HudocId::parse(s).ok()) else {
            continue;
        };
        let Some(lang) = cols.languageisocode.as_deref().and_then(EuLanguage::from_hudoc_code)
        else {
            continue;
        };
        let ecli = cols.ecli.as_deref().and_then(|s| EuEcli::parse(s).ok());
        let id_matches = match requested_id {
            EuDocId::Hudoc(req) => &itemid == req,
            EuDocId::Ecli(req) => ecli.as_ref() == Some(req),
            EuDocId::Celex(_) => false,
        };
        if !id_matches {
            mismatched = true;
            continue;
        }
        let kind = cols
            .doctype
            .as_deref()
            .map_or(EuResourceKind::Other, EuResourceKind::from_hudoc_doctype);
        let date = parse_hudoc_date(cols.kpdate.as_deref(), cols.kpdateastext.as_deref());
        let title = cols.docname.as_deref().map_or_else(String::new, clean_eu_title);
        let respondent = cols
            .respondent
            .as_deref()
            .map(|s| clean_eu_meta(s, EU_RESPONDENT_MAX_CHARS))
            .filter(|s| !s.is_empty());
        let articles = parse_articles(cols.article.as_deref());
        let id = EuDocId::Hudoc(itemid.clone());
        let source_url = EuSourceUrl::for_hudoc(&itemid, lang);
        let citation = eu_citation(EuSource::Cedh, &id, &title, date, ecli.as_ref(), None);
        let fallback_from = (lang != requested_lang).then_some(requested_lang);
        let candidate = HudocDocMeta {
            itemid,
            id,
            kind,
            title,
            date,
            ecli,
            language: lang,
            fallback_from,
            respondent,
            articles,
            citation,
            source_url,
        };
        if lang == requested_lang {
            return Ok(candidate);
        }
        if best.is_none() {
            best = Some(candidate);
        }
    }

    if let Some(doc) = best {
        Ok(doc)
    } else if mismatched {
        Err(EuLawError::Decode { detail: "hudoc response id mismatch".to_owned() })
    } else {
        Err(EuLawError::NotFound)
    }
}

/// Convertit le corps HTML HUDOC en [`EuDoc`] canonique via `LongText::from_html`.
pub(crate) fn build_doc(meta: HudocDocMeta, html_bytes: &[u8]) -> EuDoc {
    let html = String::from_utf8_lossy(html_bytes);
    // `html_bytes` est plafonné à 8 Mio (`GET_MAX_BYTES`), donc <= 16 000 000 caractères.
    let text = LongText::from_html(&html).unwrap_or_default();
    EuDoc {
        id: meta.id,
        source: EuSource::Cedh,
        kind: meta.kind,
        title: meta.title,
        date: meta.date,
        ecli: meta.ecli,
        celex: None,
        language: meta.language,
        fallback_from: meta.fallback_from,
        respondent: meta.respondent,
        articles: meta.articles,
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
    fn parses_real_hudoc_search_fixture_and_excludes_communicated_cases() {
        // hudoc-search-fr.json contient 2 HFJUD + 1 HFCOM -> le HFCOM est écarté, raw_count = 3.
        let (hits, total, raw_count) = parse_search(&fixture("hudoc-search-fr.json"), 10).unwrap();
        assert_eq!((total, raw_count), (Some(3), 3));
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id.canonical(), "HUDOC:001-247437");
        assert_eq!(hits[0].date, CivilDate::new(2025, 12, 11));
        assert_eq!(hits[0].kind, EuResourceKind::EchrJudgment);
        assert_eq!(
            hits[0].ecli.as_ref().map(EuEcli::as_str),
            Some("ECLI:CE:ECHR:2025:1211JUD001558710")
        );
        assert_eq!(hits[1].id.canonical(), "HUDOC:001-243190");

        let (capped, _, capped_raw) = parse_search(&fixture("hudoc-search-fr.json"), 1).unwrap();
        assert_eq!((capped.len(), capped_raw), (1, 3));

        let bad_id =
            br#"{"resultcount":1,"results":[{"columns":{"doctype":"HFJUD","itemid":"BAD"}}]}"#;
        assert_eq!(parse_search(bad_id, 5).unwrap().0.len(), 0);
        assert!(parse_search(b"{bad", 5).is_err());
    }

    #[test]
    fn selects_requested_language_or_explicit_fallback_and_parses_html_body() {
        let sas_ecli = EuDocId::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap();
        // hudoc-ecli-both.json contient ENG puis FRE : demande FR -> choisit FRE sans repli.
        let fr =
            select_get_meta(&fixture("hudoc-ecli-both.json"), &sas_ecli, EuLanguage::Fr).unwrap();
        assert_eq!(fr.itemid.as_str(), "001-145240");
        assert_eq!(fr.language, EuLanguage::Fr);
        assert_eq!(fr.fallback_from, None);
        assert_eq!(fr.date, CivilDate::new(2014, 7, 1));
        assert_eq!(fr.respondent.as_deref(), Some("FRA"));
        assert!(fr.articles.contains(&"8".to_owned()));
        let doc = build_doc(fr, &fixture("hudoc-body-fr.html"));
        assert!(!doc.text.as_str().contains("<style"));
        assert!(!doc.text.as_str().contains("cloudflareinsights"));
        assert!(doc.text.as_str().contains("La Cour européenne des droits de l’homme"));

        // Demande EN -> choisit ENG sans repli.
        let en =
            select_get_meta(&fixture("hudoc-ecli-both.json"), &sas_ecli, EuLanguage::En).unwrap();
        assert_eq!(en.itemid.as_str(), "001-145466");
        assert_eq!(en.fallback_from, None);
        let en_doc = build_doc(en, &fixture("hudoc-body-en.html"));
        assert!(!en_doc.text.as_str().contains("cloudflareinsights"));
        assert!(en_doc.text.as_str().contains("The European Court of Human Rights"));

        // Repli explicite FR -> EN, nettoyage bidi/contrôle, dédoublonnage et plafond articles.
        let many_articles = (1..=80).map(|i| format!("{i}")).collect::<Vec<_>>().join(";");
        let eng_only = format!(
            r#"{{"resultcount":1,"results":[
            {{"columns":{{"itemid":"BAD","languageisocode":"ENG"}}}},
            {{"columns":{{"itemid":"001-999999","languageisocode":"RUM"}}}},
            {{"columns":{{"itemid":"001-145466","ecli":"ECLI:CE:ECHR:2014:0701JUD004383511","languageisocode":"ENG","doctype":"HEJUD","docname":"CASE","kpdateastext":"01/07/2014 00:00:00","respondent":" \u202eFRA\u0007 ","article":"8;8;\u200b;{many_articles}"}}}},
            {{"columns":{{"itemid":"001-145467","ecli":"ECLI:CE:ECHR:2014:0701JUD004383511","languageisocode":"ENG","doctype":"HEJUD","docname":"SECOND"}}}}
        ]}}"#
        );
        let fallback = select_get_meta(eng_only.as_bytes(), &sas_ecli, EuLanguage::Fr).unwrap();
        assert_eq!(fallback.language, EuLanguage::En);
        assert_eq!(fallback.fallback_from, Some(EuLanguage::Fr));
        assert_eq!(fallback.date, CivilDate::new(2014, 7, 1));
        assert_eq!(fallback.respondent.as_deref(), Some("FRA"));
        assert_eq!(fallback.articles.len(), EU_MAX_ARTICLES);
        assert_eq!(parse_articles(Some("8;;8; \u{200b} ;9")), ["8", "9"]);
        assert_eq!(parse_articles(None), Vec::<String>::new());
        assert_eq!(parse_hudoc_date(None, Some("   ")), None);
        assert_eq!(parse_hudoc_date(None, None), None);

        // Itemid unique.
        let item_id = EuDocId::parse("HUDOC:001-253207").unwrap();
        let dec = select_get_meta(&fixture("hudoc-itemid.json"), &item_id, EuLanguage::Fr).unwrap();
        assert_eq!(dec.kind, EuResourceKind::EchrDecision);
        assert_eq!(dec.itemid.as_str(), "001-253207");

        // Cohérence d'identifiant amont : itemid, ECLI ou CELEX discordant -> Decode.
        assert_eq!(
            select_get_meta(
                &fixture("hudoc-itemid.json"),
                &EuDocId::parse("HUDOC:001-999999").unwrap(),
                EuLanguage::Fr,
            ),
            Err(EuLawError::Decode { detail: "hudoc response id mismatch".to_owned() })
        );
        assert_eq!(
            select_get_meta(
                &fixture("hudoc-ecli-both.json"),
                &EuDocId::parse("32016R0679").unwrap(),
                EuLanguage::Fr,
            ),
            Err(EuLawError::Decode { detail: "hudoc response id mismatch".to_owned() })
        );

        // Aucun résultat ou JSON invalide.
        assert_eq!(
            select_get_meta(br#"{"resultcount":0,"results":[]}"#, &item_id, EuLanguage::Fr),
            Err(EuLawError::NotFound)
        );
        assert!(select_get_meta(b"{bad", &item_id, EuLanguage::Fr).is_err());

        // URL builders (avec `sort=kpdate Descending` obligatoire).
        let q_url = query_url(HUDOC_QUERY_URL, "contentsitename:ECHR", 0, 10).unwrap();
        assert!(q_url.as_str().contains("sort=kpdate+Descending"));
        assert!(query_url("not a url", "q", 0, 10).is_err());
        let b_url = body_url(HUDOC_BODY_URL, &HudocId::parse("001-145240").unwrap()).unwrap();
        assert_eq!(
            b_url.as_str(),
            "https://hudoc.echr.coe.int/app/conversion/docx/html/body?library=ECHR&id=001-145240"
        );
        assert!(body_url("not a url", &HudocId::parse("001-145240").unwrap()).is_err());
    }
}
