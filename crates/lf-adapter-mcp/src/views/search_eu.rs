//! Vue de sortie de `fr_search_eu` (jalon MEU, ADR-0043) : `EuSearchView`.
//!
//! Construite depuis [`SearchEuOutput`] : une page de résultats EUR-Lex, CJUE ou CEDH, jamais leur
//! texte intégral. Les mentions d'attribution et la note juridique (`EU_LAW_NOTE`) sont ajoutées
//! ici et tiennent dans [`EU_LAW_CONSTANTS_RESERVE_CHARS`].

use lf_application::output::search_eu::SearchEuOutput;
use lf_domain::eu::{EuSearchHit, EuSource, EuSourceFilter};
use schemars::JsonSchema;
use serde::Serialize;

use super::fit::fit_under_cap;

/// Attribution CELLAR (EUR-Lex / CJUE, Décision 2011/833/UE).
pub(crate) const ATTRIBUTION_CELLAR: &str = "Source : Office des publications de l'Union européenne (EUR-Lex / CELLAR) — Décision 2011/833/UE (reuse authorised with source acknowledgement)";

/// Attribution HUDOC (CEDH, réutilisation gratuite non commerciale uniquement).
pub(crate) const ATTRIBUTION_HUDOC: &str = "Source : Cour européenne des droits de l'homme (HUDOC) — © ECHR-CEDH (free reuse for private, informational or educational use only; commercial use requires permission)";

/// Attribution combinée en recherche multi-sources (`source="all"`).
pub(crate) const ATTRIBUTION_ALL: &str = "Sources : Office des publications de l'UE (EUR-Lex / CELLAR, Décision 2011/833/UE) & Cour européenne des droits de l'homme (HUDOC, © ECHR-CEDH, non-commercial reuse only)";

/// Note juridique fixe de chaque réponse `fr_search_eu` et `fr_get_eu` (ADR-0043).
pub(crate) const EU_LAW_NOTE: &str = "Texts are returned verbatim as published by CELLAR (EUR-Lex/CJEU) and HUDOC (ECHR): this server does not assess primacy, direct effect, transposition or applicability to a specific case. CELLAR search matches titles and metadata with accent-sensitive words. ECHR HUDOC free reuse is restricted to private, informational or educational purposes (commercial use requires permission).";

/// Attribution correspondant au filtre de recherche.
pub(crate) const fn attribution_for_filter(filter: EuSourceFilter) -> &'static str {
    match filter {
        EuSourceFilter::All => ATTRIBUTION_ALL,
        EuSourceFilter::EurLex | EuSourceFilter::Cjue => ATTRIBUTION_CELLAR,
        EuSourceFilter::Cedh => ATTRIBUTION_HUDOC,
    }
}

/// Attribution correspondant à la source d'un document unique.
pub(crate) const fn attribution_for_source(source: EuSource) -> &'static str {
    match source {
        EuSource::EurLex | EuSource::Cjue => ATTRIBUTION_CELLAR,
        EuSource::Cedh => ATTRIBUTION_HUDOC,
    }
}

// Un résultat de recherche européen ; l'ordre des champs correspond exactement à `hit_cost`.
#[derive(Debug, Serialize, JsonSchema)]
#[schemars(inline)]
struct EuSearchHitView {
    id: String,
    source: String,
    kind: String,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    ecli: Option<String>,
    language: String,
    citation: String,
    source_url: String,
}

impl From<EuSearchHit> for EuSearchHitView {
    fn from(hit: EuSearchHit) -> Self {
        Self {
            id: hit.id.canonical(),
            source: hit.source.as_str().to_owned(),
            kind: hit.kind.as_str().to_owned(),
            title: hit.title,
            date: hit.date.map(|d| d.to_string()),
            ecli: hit.ecli.map(|e| e.as_str().to_owned()),
            language: hit.language.as_str().to_owned(),
            citation: hit.citation,
            source_url: hit.source_url.as_str().to_owned(),
        }
    }
}

/// Ce que `fr_search_eu` rend : une page de résultats européens et leurs conditions d'usage.
#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EuSearchView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    total: Option<u64>,
    page: u32,
    #[schemars(description = "True if the next page exists and is reachable.")]
    has_more: bool,
    source: String,
    language: String,
    hits: Vec<EuSearchHitView>,
    attribution: String,
    #[schemars(description = "Scope and reuse terms for CELLAR and HUDOC data.")]
    eu_law_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    note: Option<String>,
}

impl From<SearchEuOutput> for EuSearchView {
    fn from(output: SearchEuOutput) -> Self {
        let mut view = Self {
            total: output.total,
            page: output.page,
            has_more: output.has_more,
            source: output.source.as_str().to_owned(),
            language: output.language.as_str().to_owned(),
            hits: output.hits.into_iter().map(EuSearchHitView::from).collect(),
            attribution: attribution_for_filter(output.source).to_owned(),
            eu_law_note: EU_LAW_NOTE.to_owned(),
            note: output.note,
        };
        fit_under_cap(&mut view, |_| false);
        view
    }
}

#[cfg(test)]
mod tests {
    use lf_application::{
        budget::ResponseBudget, output::search_eu::EU_LAW_CONSTANTS_RESERVE_CHARS,
    };
    use lf_domain::{
        date::CivilDate,
        eu::{CelexId, EuDocId, EuEcli, EuLanguage, EuResourceKind, EuSourceUrl},
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::schema::output_schema;

    fn rgpd_hit() -> EuSearchHit {
        let celex = CelexId::parse("32016R0679").unwrap();
        EuSearchHit {
            id: EuDocId::Celex(celex.clone()),
            source: EuSource::EurLex,
            kind: EuResourceKind::Regulation,
            title: "Règlement (UE) 2016/679 (RGPD)".to_owned(),
            date: CivilDate::new(2016, 4, 27),
            ecli: None,
            language: EuLanguage::Fr,
            citation: "EUR-Lex, CELEX 32016R0679, 27 avril 2016".to_owned(),
            source_url: EuSourceUrl::for_celex(&celex, EuLanguage::Fr),
        }
    }

    fn cjue_hit() -> EuSearchHit {
        let ecli = EuEcli::parse("ECLI:EU:C:2020:559").unwrap();
        EuSearchHit {
            id: EuDocId::Ecli(ecli.clone()),
            source: EuSource::Cjue,
            kind: EuResourceKind::CjueJudgment,
            title: "Schrems II".to_owned(),
            date: CivilDate::new(2020, 7, 16),
            ecli: Some(ecli.clone()),
            language: EuLanguage::Fr,
            citation: "CJUE, ECLI:EU:C:2020:559, 16 juillet 2020".to_owned(),
            source_url: EuSourceUrl::for_cjue_ecli(&ecli, EuLanguage::Fr),
        }
    }

    fn output(source: EuSourceFilter, hits: Vec<EuSearchHit>) -> SearchEuOutput {
        SearchEuOutput {
            total: (source == EuSourceFilter::Cedh).then_some(42),
            page: 1,
            has_more: true,
            source,
            language: EuLanguage::Fr,
            hits,
            note: None,
        }
    }

    #[test]
    fn view_carries_hits_attributions_and_reuse_terms_without_urls() {
        let value = serde_json::to_value(EuSearchView::from(output(
            EuSourceFilter::EurLex,
            vec![rgpd_hit()],
        )))
        .unwrap();
        assert_eq!(value["attribution"], ATTRIBUTION_CELLAR);
        assert_eq!(value["eu_law_note"], EU_LAW_NOTE);
        assert!(value.get("total").is_none());
        assert_eq!(value["hits"][0]["id"], "CELEX:32016R0679");
        assert_eq!(value["hits"][0]["date"], "2016-04-27");
        assert!(value["hits"][0].get("ecli").is_none());

        assert_eq!(attribution_for_filter(EuSourceFilter::All), ATTRIBUTION_ALL);
        assert_eq!(attribution_for_filter(EuSourceFilter::Cjue), ATTRIBUTION_CELLAR);
        assert_eq!(attribution_for_filter(EuSourceFilter::Cedh), ATTRIBUTION_HUDOC);
        assert_eq!(attribution_for_source(EuSource::EurLex), ATTRIBUTION_CELLAR);
        assert_eq!(attribution_for_source(EuSource::Cjue), ATTRIBUTION_CELLAR);
        assert_eq!(attribution_for_source(EuSource::Cedh), ATTRIBUTION_HUDOC);

        for constant in [ATTRIBUTION_CELLAR, ATTRIBUTION_HUDOC, ATTRIBUTION_ALL, EU_LAW_NOTE] {
            assert!(!constant.contains("http"), "{constant}");
            assert_eq!(serde_json::to_string(constant).unwrap(), format!("\"{constant}\""));
        }
        assert!(EU_LAW_NOTE.contains("primacy"));
        assert!(EU_LAW_NOTE.contains("accent-sensitive"));
        assert!(EU_LAW_NOTE.contains("private, informational or educational"));
    }

    #[test]
    fn constants_fit_application_reserve_and_full_page_stays_under_cap() {
        for attribution in [ATTRIBUTION_CELLAR, ATTRIBUTION_HUDOC, ATTRIBUTION_ALL] {
            let extra = format!(
                r#","attribution":{},"eu_law_note":{}"#,
                serde_json::to_string(attribution).unwrap(),
                serde_json::to_string(EU_LAW_NOTE).unwrap(),
            );
            assert!(extra.chars().count() <= EU_LAW_CONSTANTS_RESERVE_CHARS);
        }
        let mut cedh = output(EuSourceFilter::Cedh, vec![rgpd_hit()]);
        cedh.note = Some("note test".to_owned());
        let cedh_json = serde_json::to_value(EuSearchView::from(cedh)).unwrap();
        assert_eq!(cedh_json["total"], 42);
        assert_eq!(cedh_json["note"], "note test");
        let hits: Vec<EuSearchHit> = (0..50).map(|_| cjue_hit()).collect();
        let view = EuSearchView::from(output(EuSourceFilter::All, hits));
        assert_eq!(view.hits.len(), 50);
        let size = serde_json::to_string(&view).unwrap().chars().count();
        assert!(size <= ResponseBudget::HARD_CAP_CHARS);
    }

    #[test]
    fn output_schema_names_required_fields_without_dollar_schema() {
        let schema = Value::Object(output_schema::<EuSearchView>().as_ref().clone());
        assert_eq!(
            schema["required"],
            json!(["page", "has_more", "source", "language", "hits", "attribution", "eu_law_note"])
        );
        let hit = &schema["properties"]["hits"]["items"];
        assert_eq!(
            hit["required"],
            json!(["id", "source", "kind", "title", "language", "citation", "source_url"])
        );
        assert!(schema.get("$schema").is_none());
    }
}
