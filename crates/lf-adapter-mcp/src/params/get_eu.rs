//! Paramètres de `fr_get_eu` (jalon MEU, ADR-0043) : `id`, `language` et les paramètres de
//! lecture progressive ([`ReadingParams`], aplatis).

use lf_application::input::GetEuInput;
use schemars::JsonSchema;
use serde::Deserialize;

use super::reading::ReadingParams;

/// Arguments de `fr_get_eu`, tels que le client les envoie.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct GetEuParams {
    // Identifiant CELEX, ECLI (UE ou CEDH) ou HUDOC (`HUDOC:001-...` ou `001-...`).
    #[schemars(
        required,
        description = "A European document id: CELEX (for example 32016R0679, 12012E063, or CELEX:32016R0679), ECLI (for example ECLI:EU:C:2020:559 or ECLI:CE:ECHR:2014:0701JUD004383511), or HUDOC item id (for example HUDOC:001-145240)."
    )]
    pub(crate) id: Option<String>,
    // Langue souhaitée (`fr` par défaut, ou `en`).
    #[serde(default)]
    #[schemars(
        with = "String",
        description = "Document language: fr (default) or en. For HUDOC, if the requested language is absent, the other official language is returned with fallback_from.",
        extend("enum" = ["fr", "en"], "default" = "fr")
    )]
    pub(crate) language: Option<String>,
    #[serde(flatten)]
    pub(crate) reading: ReadingParams,
}

impl From<GetEuParams> for GetEuInput {
    fn from(params: GetEuParams) -> Self {
        Self { id: params.id, language: params.language, reading: params.reading.into() }
    }
}

#[cfg(test)]
mod tests {
    use lf_application::input::{ReadingInput, ToolCall};
    use lf_domain::eu::EuLanguage;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::{decode::to_call, schema::input_schema};

    fn decode(arguments: &Value) -> ToolCall<GetEuInput> {
        to_call::<GetEuParams, GetEuInput>(arguments.as_object().unwrap().clone())
    }

    fn schema() -> Value {
        Value::Object(input_schema::<GetEuParams>().as_ref().clone())
    }

    #[test]
    fn id_language_and_reading_parameters_are_decoded() {
        let call = decode(&json!({"id": " 32016R0679 ", "language": "en"}));
        assert_eq!(
            call.input.unwrap(),
            GetEuInput {
                id: Some(" 32016R0679 ".to_owned()),
                language: Some("en".to_owned()),
                reading: ReadingInput::default(),
            }
        );
        let reading =
            decode(&json!({"id": "x", "offset": 2000, "max_chars": "500", "detail": "full"}))
                .input
                .unwrap()
                .reading;
        assert_eq!((reading.offset, reading.max_chars), (Some(2000), Some(500)));
        assert_eq!(reading.detail.as_deref(), Some("full"));
        assert_eq!(decode(&json!({})).input.unwrap(), GetEuInput::default());
        assert_eq!(
            decode(&json!({"id": "x", "extra": 1})).input.unwrap_err().message,
            "unknown field `extra`"
        );
    }

    #[test]
    fn the_schema_requires_id_and_lists_languages_and_reading_params() {
        let schema = schema();
        assert_eq!(schema["required"], json!(["id"]));
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"]["language"]["enum"], json!(["fr", "en"]));
        for l in ["fr", "en"] {
            assert!(EuLanguage::parse(l).is_ok(), "{l}");
        }
        assert_eq!(schema["properties"]["language"]["default"], "fr");
        for reading in ["detail", "offset", "max_chars", "focus"] {
            assert!(schema["properties"].get(reading).is_some(), "{reading}");
        }
    }
}
