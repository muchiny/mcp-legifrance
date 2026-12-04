//! Paramètres de `fr_compute_deadline` (ADR-0040, jalon MT).
//!
//! Tous les champs sont des `Option` : la validation (date stricte, bornes de `amount`, couplage
//! `(mode, unit)`, refus d'`extend_if_non_working=true` sur `fiscal_year_end`) reste au cas
//! d'usage, qui rédige les messages `[invalid_arg]`. Les quatre champs obligatoires (`start_date`,
//! `amount`, `unit`, `mode`) sont pourtant annoncés `required` dans le schéma d'entrée.

use lf_application::input::ComputeDeadlineInput;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::lenient::LenientInt;

/// Les six paramètres de `fr_compute_deadline`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComputeDeadlineParams {
    /// Date de départ, `AAAA-MM-JJ` (`1900-01-01..=2199-12-31`).
    #[schemars(
        required,
        with = "String",
        description = "Start date YYYY-MM-DD (1900-01-01..2199-12-31): date of the act, notification or event.",
        extend("format" = "date")
    )]
    pub(crate) start_date: Option<String>,
    /// Quantité de durée à ajouter (lue dans le texte officiel).
    #[schemars(
        required,
        with = "u32",
        description = "Duration quantity read from the official text (0..100 for fiscal_year_end; 1..3650 for working_days_6/business_days_5; up to 36500 days, 1200 months or 100 years for civil/administrative_clear).",
        range(min = 0, max = 36500)
    )]
    pub(crate) amount: Option<LenientInt>,
    /// Unité de durée (`days`, `months`, `years`).
    #[schemars(
        required,
        with = "String",
        description = "Duration unit matching mode: days, months or years.",
        extend("enum" = ["days", "months", "years"])
    )]
    pub(crate) unit: Option<String>,
    /// Mode de computation.
    #[schemars(
        required,
        with = "String",
        description = r#""civil" (CPC 640-642, calendar days/months/years), "administrative_clear" (CJA R. 421-1 clear deadline), "working_days_6" (jours ouvrables Mon-Sat, days only), "business_days_5" (jours ouvrés Mon-Fri, days only), "fiscal_year_end" (31 Dec of start year + years, LPF R* 196-1)."#,
        extend("enum" = ["civil", "administrative_clear", "working_days_6", "business_days_5", "fiscal_year_end"])
    )]
    pub(crate) mode: Option<String>,
    /// Territoire des jours fériés (`metropole` par défaut).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        with = "String",
        description = "French public-holiday calendar (default: metropole).",
        extend(
            "enum" = [
                "metropole",
                "alsace_moselle",
                "guadeloupe",
                "guyane",
                "martinique",
                "mayotte",
                "reunion",
                "saint_barthelemy",
                "saint_martin"
            ],
            "default" = "metropole"
        )
    )]
    pub(crate) territory: Option<String>,
    /// Prorogation au premier jour ouvrable suivant (défaut selon `mode`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        with = "bool",
        description = "Roll over expiry falling on Saturday, Sunday or a public holiday to the next working day (defaults: true for civil, administrative_clear and working_days_6; no-op for business_days_5; false for fiscal_year_end where true is rejected)."
    )]
    pub(crate) extend_if_non_working: Option<bool>,
}

impl From<ComputeDeadlineParams> for ComputeDeadlineInput {
    fn from(params: ComputeDeadlineParams) -> Self {
        Self {
            start_date: params.start_date,
            amount: params.amount.map(|value| value.0),
            unit: params.unit,
            mode: params.mode,
            territory: params.territory,
            extend_if_non_working: params.extend_if_non_working,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::{decode::to_call, schema::input_schema};

    fn decoded(arguments: &Value) -> Result<ComputeDeadlineInput, String> {
        to_call::<ComputeDeadlineParams, ComputeDeadlineInput>(
            arguments.as_object().unwrap().clone(),
        )
        .input
        .map_err(|error| error.message)
    }

    fn schema() -> Value {
        Value::Object(input_schema::<ComputeDeadlineParams>().as_ref().clone())
    }

    #[test]
    fn all_six_arguments_reach_the_application_input() {
        let input = decoded(&json!({
            "start_date": "2026-06-01",
            "amount": 14,
            "unit": "days",
            "mode": "civil",
            "territory": "alsace_moselle",
            "extend_if_non_working": false
        }))
        .unwrap();
        assert_eq!(
            input,
            ComputeDeadlineInput {
                start_date: Some("2026-06-01".to_owned()),
                amount: Some(14),
                unit: Some("days".to_owned()),
                mode: Some("civil".to_owned()),
                territory: Some("alsace_moselle".to_owned()),
                extend_if_non_working: Some(false),
            }
        );
    }

    #[test]
    fn missing_and_null_mean_absent_and_amount_is_lenient() {
        assert_eq!(decoded(&json!({})).unwrap(), ComputeDeadlineInput::default());
        let nulls = json!({
            "start_date": null,
            "amount": null,
            "unit": null,
            "mode": null,
            "territory": null,
            "extend_if_non_working": null
        });
        assert_eq!(decoded(&nulls).unwrap(), ComputeDeadlineInput::default());
        assert_eq!(decoded(&json!({"amount": "15"})).unwrap().amount, Some(15));
        assert_eq!(decoded(&json!({"amount": 2.0})).unwrap().amount, Some(2));
    }

    #[test]
    fn unknown_and_mistyped_arguments_are_refused() {
        let unknown = decoded(&json!({"foo": 1})).unwrap_err();
        assert!(unknown.contains("unknown field `foo`"), "{unknown}");
        assert_eq!(
            decoded(&json!({"extend_if_non_working": "yes"})).unwrap_err(),
            "extend_if_non_working: invalid type: string \"yes\", expected a boolean"
        );
        for bad_amount in [json!("dix"), json!(1.5), json!([1])] {
            let err = decoded(&json!({"amount": bad_amount})).unwrap_err();
            assert!(err.starts_with("amount: "), "{bad_amount}: {err}");
        }
    }

    #[test]
    fn the_input_schema_declares_required_fields_and_enums() {
        let schema = schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], json!(["start_date", "amount", "unit", "mode"]));
        assert!(schema.get("$schema").is_none());
        let properties = &schema["properties"];
        assert_eq!(properties["start_date"]["format"], "date");
        assert_eq!(properties["amount"]["minimum"], 0);
        assert_eq!(properties["amount"]["maximum"], lf_domain::deadline::CALENDAR_MAX_DAYS);
        assert_eq!(
            properties["unit"]["enum"],
            json!(
                lf_domain::deadline::DeadlineUnit::ALL
                    .map(lf_domain::deadline::DeadlineUnit::as_str)
            )
        );
        assert_eq!(
            properties["mode"]["enum"],
            json!(
                lf_domain::deadline::DeadlineMode::ALL
                    .map(lf_domain::deadline::DeadlineMode::as_str)
            )
        );
        assert_eq!(
            properties["territory"]["enum"],
            json!(lf_domain::deadline::Territory::ALL.map(lf_domain::deadline::Territory::as_str))
        );
        assert_eq!(properties["territory"]["default"], "metropole");
        assert_eq!(properties["extend_if_non_working"]["type"], "boolean");
    }
}
