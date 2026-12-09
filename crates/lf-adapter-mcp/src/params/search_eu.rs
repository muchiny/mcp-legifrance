//! Paramètres de `fr_search_eu` (jalon MEU, ADR-0043).
//!
//! Tous les champs sont des `Option` : la validation (mots, source, langue, dates, pagination)
//! reste au cas d'usage, qui rédige les messages. `query` est pourtant annoncée `required` dans le
//! schéma d'entrée, et son absence rend `query is required.`. Les descriptions du schéma sont en
//! anglais (Q14), posées par `#[schemars(description)]`.

use lf_application::input::SearchEuInput;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::lenient;

/// Les sept paramètres de `fr_search_eu`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchEuParams {
    // Mots cherchés, 1 à 200 caractères ; accents conservés (CELLAR SPARQL est sensible aux accents).
    #[schemars(
        required,
        with = "String",
        description = "Concise keywords to search. Preserve French accents (for example données, not donnees): CELLAR title search is accent-sensitive.",
        length(min = 1, max = 200)
    )]
    pub(crate) query: Option<String>,
    // Source filtrée : `all` par défaut.
    #[serde(default)]
    #[schemars(
        with = "String",
        description = "European source: all (default, EUR-Lex + CJEU + ECHR), eurlex (EU treaties, regulations, directives), cjue (CJEU case law), or cedh (ECHR HUDOC).",
        extend("enum" = ["all", "eurlex", "cjue", "cedh"], "default" = "all")
    )]
    pub(crate) source: Option<String>,
    // Langue demandée : `fr` par défaut.
    #[serde(default)]
    #[schemars(
        with = "String",
        description = "Language of titles, links and texts: fr (default) or en.",
        extend("enum" = ["fr", "en"], "default" = "fr")
    )]
    pub(crate) language: Option<String>,
    // Date minimale, `AAAA-MM-JJ`.
    #[serde(default)]
    #[schemars(
        with = "String",
        description = "Earliest act or decision date YYYY-MM-DD.",
        extend("format" = "date")
    )]
    pub(crate) date_from: Option<String>,
    // Date maximale, `AAAA-MM-JJ`.
    #[serde(default)]
    #[schemars(
        with = "String",
        description = "Latest act or decision date YYYY-MM-DD.",
        extend("format" = "date")
    )]
    pub(crate) date_to: Option<String>,
    // Numéro de page, à partir de 1.
    #[serde(default, deserialize_with = "lenient::opt_int")]
    #[schemars(
        with = "u32",
        description = "Page number, from 1; page x page_size at most 500.",
        range(min = 1),
        extend("default" = 1)
    )]
    pub(crate) page: Option<i64>,
    // Résultats par page (1..=50, défaut 10).
    #[serde(default, deserialize_with = "lenient::opt_int")]
    #[schemars(
        with = "u32",
        description = "Hits per page (1..50).",
        range(min = 1, max = 50),
        extend("default" = 10)
    )]
    pub(crate) page_size: Option<i64>,
}

impl From<SearchEuParams> for SearchEuInput {
    fn from(params: SearchEuParams) -> Self {
        Self {
            query: params.query,
            source: params.source,
            language: params.language,
            date_from: params.date_from,
            date_to: params.date_to,
            page: params.page,
            page_size: params.page_size,
        }
    }
}

#[cfg(test)]
mod tests {
    use lf_domain::eu::{EU_PAGE_SIZE_MAX, EU_QUERY_MAX_CHARS, EuLanguage, EuSourceFilter};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::{decode::to_call, schema::input_schema};

    fn decoded(arguments: &Value) -> Result<SearchEuInput, String> {
        to_call::<SearchEuParams, SearchEuInput>(arguments.as_object().unwrap().clone())
            .input
            .map_err(|error| error.message)
    }

    fn schema() -> Value {
        Value::Object(input_schema::<SearchEuParams>().as_ref().clone())
    }

    #[test]
    fn the_seven_arguments_reach_the_application_input() {
        let input = decoded(&json!({
            "query": "protection données",
            "source": "eurlex",
            "language": "fr",
            "date_from": "2016-01-01",
            "date_to": "2026-12-31",
            "page": 2,
            "page_size": 25,
        }))
        .unwrap();
        assert_eq!(
            input,
            SearchEuInput {
                query: Some("protection données".to_owned()),
                source: Some("eurlex".to_owned()),
                language: Some("fr".to_owned()),
                date_from: Some("2016-01-01".to_owned()),
                date_to: Some("2026-12-31".to_owned()),
                page: Some(2),
                page_size: Some(25),
            }
        );
    }

    #[test]
    fn no_argument_and_null_mean_absent_and_integers_read_a_string() {
        assert_eq!(decoded(&json!({})).unwrap(), SearchEuInput::default());
        let nulls = json!({
            "query": null, "source": null, "language": null,
            "date_from": null, "date_to": null, "page": null, "page_size": null,
        });
        assert_eq!(decoded(&nulls).unwrap(), SearchEuInput::default());
        let lenient = decoded(&json!({"page": "3", "page_size": 20.0})).unwrap();
        assert_eq!((lenient.page, lenient.page_size), (Some(3), Some(20)));
    }

    #[test]
    fn unknown_and_mistyped_arguments_are_refused() {
        assert_eq!(
            decoded(&json!({"query": "rgpd", "court": "cjue"})).unwrap_err(),
            "court: unknown field `court`, expected one of `query`, `source`, `language`, \
             `date_from`, `date_to`, `page`, `page_size`"
        );
        assert!(decoded(&json!({"source": 42})).unwrap_err().starts_with("source:"));
    }

    #[test]
    fn the_schema_matches_domain_values_and_bounds() {
        let schema = schema();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], json!(["query"]));
        let properties = &schema["properties"];
        assert_eq!(properties["query"]["maxLength"], EU_QUERY_MAX_CHARS);
        assert_eq!(properties["source"]["enum"], json!(["all", "eurlex", "cjue", "cedh"]));
        assert_eq!(properties["source"]["default"], "all");
        assert_eq!(properties["language"]["enum"], json!(["fr", "en"]));
        for s in ["all", "eurlex", "cjue", "cedh"] {
            assert!(EuSourceFilter::parse(s).is_ok(), "{s}");
        }
        for l in ["fr", "en"] {
            assert!(EuLanguage::parse(l).is_ok(), "{l}");
        }
        assert_eq!(properties["language"]["default"], "fr");
        assert_eq!(properties["date_from"]["format"], "date");
        assert_eq!(properties["date_to"]["format"], "date");
        assert_eq!(properties["page_size"]["maximum"], EU_PAGE_SIZE_MAX);
        assert_eq!(properties["page_size"]["default"], 10);
    }
}
