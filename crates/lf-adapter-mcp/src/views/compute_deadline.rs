//! Vue de sortie de `fr_compute_deadline` (ADR-0040, jalon MT).
//!
//! Pas de commentaire de doc (`///`) sur les champs de la vue : le schéma de sortie reste sobre
//! pour tenir le budget de `tools/list` (convention `views/coverage.rs`, `views/diff_article.rs`).

use lf_application::output::compute_deadline::ComputeDeadlineOutput;
use lf_domain::deadline::{DeadlineWarning, ExtendedReason, Holiday};
use schemars::JsonSchema;
use serde::Serialize;

/// Avertissement fixe porté par chaque réponse de `fr_compute_deadline` (ADR-0040 décision 3).
pub(crate) const BASE_DEADLINE_NOTE: &str = "Calendar computation only: does not verify the \
    statutory duration, the factual start date, suspension or interruption (Civil Code art. 2231, \
    2234, 2238-2241, 2244), foreclosure (forclusion) or distance extensions (CPC art. 643 / CJA \
    art. R. 421-7). Consult a qualified legal professional if the deadline is close or high-stakes.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum ExtendedReasonView {
    Weekend,
    Holiday,
    WeekendAndHoliday,
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(inline)]
pub(crate) struct HolidayView {
    #[schemars(extend("format" = "date"))]
    pub(crate) date: String,
    pub(crate) name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ComputeDeadlineView {
    #[schemars(extend("format" = "date"))]
    pub(crate) expiry_date: String,
    #[schemars(extend("format" = "date"))]
    pub(crate) raw_expiry_date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ExtendedReasonView")]
    pub(crate) extended_reason: Option<ExtendedReasonView>,
    pub(crate) holidays_encountered: Vec<HolidayView>,
    pub(crate) days_remaining_from_today: i64,
    pub(crate) rule_basis: String,
    pub(crate) deadline_note: String,
}

const fn extended_reason_view(reason: ExtendedReason) -> ExtendedReasonView {
    match reason {
        ExtendedReason::Weekend => ExtendedReasonView::Weekend,
        ExtendedReason::Holiday => ExtendedReasonView::Holiday,
        ExtendedReason::WeekendAndHoliday => ExtendedReasonView::WeekendAndHoliday,
    }
}

fn holiday_view(holiday: Holiday) -> HolidayView {
    HolidayView { date: holiday.date.to_string(), name: holiday.name }
}

const fn warning_text(warning: DeadlineWarning) -> &'static str {
    match warning {
        DeadlineWarning::AlsaceMoselleGoodFriday => {
            "Alsace-Moselle: Good Friday (Vendredi saint) is a legal public holiday only in \
             communes with a Protestant church or mixed church (C. trav. art. L. 3134-13 2°; CE \
             6 May 2009 no. 317867)."
        }
        DeadlineWarning::SaintMartinMay27Vs28 => {
            "Saint-Martin: national statute sets Abolition Day on 27 May (C. trav. art. L. 3422-2 \
             3°), whereas local practice and calendrier.api.gouv.fr observe 28 May since 2018."
        }
        DeadlineWarning::FiscalYearEndSaturday => {
            "Fiscal year-end on Saturday 31 December: no rollover applies (BOI-CTX-PREA-10-20 \
             para. 40)."
        }
        DeadlineWarning::FiscalYearEndSunday => {
            "Fiscal year-end on Sunday 31 December: no statutory rollover; BOI-CTX-PREA-10-20 \
             para. 50 grants an administrative tolerance to the next working day (2 January) for \
             taxpayer claims (LPF R* 196-1 to R* 196-3) only, never for tax assessment \
             prescription (LPF L. 169)."
        }
        DeadlineWarning::WorkingDaysMinimumWait => {
            "Working-day periods expire at 24:00 on expiry_date; for a minimum waiting period \
             (e.g. C. trav. L. 1232-2, L. 1232-6), the act may take place no earlier than the \
             following day."
        }
        DeadlineWarning::BusinessDaysConvention => {
            "Business days follow the standard Monday-Friday model; check whether a different \
             workweek (e.g. Tuesday-Saturday) applies by agreement."
        }
    }
}

fn format_deadline_note(warnings: &[DeadlineWarning]) -> String {
    let mut note = String::from(BASE_DEADLINE_NOTE);
    for warning in warnings {
        note.push(' ');
        note.push_str(warning_text(*warning));
    }
    note
}

impl From<ComputeDeadlineOutput> for ComputeDeadlineView {
    fn from(output: ComputeDeadlineOutput) -> Self {
        let result = output.result;
        let deadline_note = format_deadline_note(&result.warnings);
        Self {
            expiry_date: result.expiry_date.to_string(),
            raw_expiry_date: result.raw_expiry_date.to_string(),
            extended_reason: result.extended_reason.map(extended_reason_view),
            holidays_encountered: result
                .holidays_encountered
                .into_iter()
                .map(holiday_view)
                .collect(),
            days_remaining_from_today: output.days_remaining_from_today,
            rule_basis: result.rule_basis.to_owned(),
            deadline_note,
        }
    }
}

#[cfg(test)]
mod tests {
    use lf_domain::{
        date::CivilDate,
        deadline::{DeadlineMode, DeadlineSpec, DeadlineUnit, Territory, compute_deadline},
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::schema::output_schema;

    fn render(spec: &DeadlineSpec, remaining: i64) -> Value {
        let output = ComputeDeadlineOutput {
            result: compute_deadline(spec).unwrap(),
            days_remaining_from_today: remaining,
        };
        serde_json::to_value(ComputeDeadlineView::from(output)).unwrap()
    }

    #[test]
    fn view_serializes_all_extended_reasons_and_omits_when_none() {
        let unextended = render(
            &DeadlineSpec {
                start_date: CivilDate::new(2026, 6, 1).unwrap(),
                amount: 10,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::Civil,
                territory: Territory::Metropole,
                extend_if_non_working: None,
            },
            5,
        );
        assert_eq!(unextended["expiry_date"], "2026-06-11");
        assert_eq!(unextended["raw_expiry_date"], "2026-06-11");
        assert!(unextended.get("extended_reason").is_none());
        assert_eq!(unextended["holidays_encountered"], json!([]));
        assert_eq!(unextended["days_remaining_from_today"], 5);
        assert_eq!(unextended["rule_basis"], DeadlineMode::Civil.rule_basis());
        assert_eq!(unextended["deadline_note"], BASE_DEADLINE_NOTE);

        let weekend = render(
            &DeadlineSpec {
                start_date: CivilDate::new(2026, 6, 3).unwrap(),
                amount: 10,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::Civil,
                territory: Territory::Metropole,
                extend_if_non_working: None,
            },
            0,
        );
        assert_eq!(weekend["extended_reason"], "weekend");

        let holiday = render(
            &DeadlineSpec {
                start_date: CivilDate::new(2026, 7, 4).unwrap(),
                amount: 10,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::Civil,
                territory: Territory::Metropole,
                extend_if_non_working: None,
            },
            -2,
        );
        assert_eq!(holiday["extended_reason"], "holiday");
        assert_eq!(
            holiday["holidays_encountered"],
            json!([{"date": "2026-07-14", "name": "Fête nationale"}])
        );

        let both = render(
            &DeadlineSpec {
                start_date: CivilDate::new(2028, 7, 4).unwrap(),
                amount: 10,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::Civil,
                territory: Territory::Metropole,
                extend_if_non_working: None,
            },
            1,
        );
        assert_eq!(both["extended_reason"], "weekend_and_holiday");
    }

    #[test]
    fn contextual_warnings_append_to_deadline_note() {
        let all_warnings = [
            (DeadlineWarning::AlsaceMoselleGoodFriday, "Alsace-Moselle"),
            (DeadlineWarning::SaintMartinMay27Vs28, "28 May"),
            (DeadlineWarning::FiscalYearEndSaturday, "Saturday 31 December"),
            (DeadlineWarning::FiscalYearEndSunday, "2 January"),
            (DeadlineWarning::WorkingDaysMinimumWait, "minimum waiting period"),
            (DeadlineWarning::BusinessDaysConvention, "Monday-Friday"),
        ];
        for (warning, needle) in all_warnings {
            let note = format_deadline_note(&[warning]);
            assert!(note.starts_with(BASE_DEADLINE_NOTE));
            assert!(note.contains(needle), "{warning:?}: {note}");
        }
    }

    #[test]
    fn output_schema_is_compact_and_inlined() {
        let schema = Value::Object(output_schema::<ComputeDeadlineView>().as_ref().clone());
        assert_eq!(schema["type"], "object");
        assert!(schema.get("$schema").is_none());
        assert!(schema.get("$defs").is_none(), "{schema}");
        assert_eq!(
            schema["required"],
            json!([
                "expiry_date",
                "raw_expiry_date",
                "holidays_encountered",
                "days_remaining_from_today",
                "rule_basis",
                "deadline_note"
            ])
        );
        assert_eq!(
            schema["properties"]["extended_reason"]["enum"],
            json!(["weekend", "holiday", "weekend_and_holiday"])
        );
        assert_eq!(schema["properties"]["expiry_date"]["format"], "date");
        assert_eq!(schema["properties"]["raw_expiry_date"]["format"], "date");
        jsonschema::draft202012::meta::validate(&schema).unwrap();
    }
}
