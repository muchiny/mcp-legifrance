//! Outil `fr_compute_deadline` (ADR-0040, jalon MT) : calcul calendaire pur et hors ligne d'un
//! délai légal français.
//!
//! Zéro appel réseau, zéro durée légale codée en dur : `open_world_hint = false` (seul outil local
//! du catalogue à le déclarer, préservant G6 sur les 19 outils existants).

use lf_application::{
    input::ComputeDeadlineInput,
    ports::{
        AuditLog, Clock, EuropeanLaw, JudicialOpenData, LegalCorpus, PublicGuidance, TaxDoctrine,
    },
};
use rmcp::{Json, model::JsonObject};
use rmcp_macros::{tool, tool_router};
use tokio_util::sync::CancellationToken;

use crate::{
    decode,
    failure::ToolFailure,
    params::compute_deadline::ComputeDeadlineParams,
    schema::{input_schema, output_schema},
    server::LegifranceServer,
    views::compute_deadline::ComputeDeadlineView,
};

/// Description de l'outil (5 phrases sans point d'abréviation, ADR-0040).
pub(crate) const DESCRIPTION: &str = "Compute a French legal deadline offline from a start date, \
duration and computation mode using the French public-holiday calendar (1900 to 2199). Always \
read the applicable official text first with fr_get_text, fr_get_bofip or fr_get_service_public \
to obtain the statutory duration and start date; this tool contains no hardcoded legal durations. \
Supports civil calendar deadlines, administrative clear deadlines, six-day working weeks, \
five-day business weeks and fiscal year-end deadlines, with optional Alsace-Moselle and overseas \
territories. Returns both raw and extended expiry dates, public holidays encountered, days \
remaining from today in Paris and a computation disclaimer. Pure local computation with no \
network call.";

#[tool_router(router = compute_deadline_router, vis = "pub(crate)")]
impl<
    C: LegalCorpus,
    A: AuditLog,
    K: Clock,
    D: TaxDoctrine,
    G: PublicGuidance,
    J: JudicialOpenData,
    E: EuropeanLaw,
> LegifranceServer<C, A, K, D, G, J, E>
{
    #[tool(
        name = "fr_compute_deadline",
        title = "Compute French legal deadline",
        description = DESCRIPTION,
        input_schema = input_schema::<ComputeDeadlineParams>(),
        output_schema = output_schema::<ComputeDeadlineView>(),
        annotations(
            title = "Compute French legal deadline",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn fr_compute_deadline(
        &self,
        args: JsonObject,
        ct: CancellationToken,
    ) -> Result<Json<ComputeDeadlineView>, ToolFailure> {
        let call = decode::to_call::<ComputeDeadlineParams, ComputeDeadlineInput>(args);
        let output = self.service.compute_deadline(call, ct.cancelled()).await?;
        Ok(Json(ComputeDeadlineView::from(output)))
    }
}

#[cfg(test)]
#[cfg(feature = "test-support")]
mod tests {
    use lf_application::{error::ErrorCode, ports::AuditStatus, tools::ToolName};
    use pretty_assertions::assert_eq;
    use rmcp::model::{CallToolRequestParams, CallToolResult, Tool};
    use serde_json::{Value, json};

    use super::*;
    use crate::testing::Fixture;

    async fn call(fixture: &Fixture, arguments: &Value) -> CallToolResult {
        let client = fixture.connect().await;
        let mut params = CallToolRequestParams::new("fr_compute_deadline");
        params.arguments = arguments.as_object().cloned();
        client.call_tool(params).await.unwrap()
    }

    async fn descriptor(fixture: &Fixture) -> Tool {
        let client = fixture.connect().await;
        let tools = client.list_all_tools().await.unwrap();
        tools
            .into_iter()
            .find(|tool| tool.name == "fr_compute_deadline")
            .expect("fr_compute_deadline est enregistré")
    }

    fn text_of(result: &CallToolResult) -> &str {
        &result.content[0].as_text().unwrap().text
    }

    #[tokio::test]
    async fn compute_deadline_runs_offline_validates_schema_and_audits() {
        let fixture = Fixture::default();
        let tool = descriptor(&fixture).await;
        let out_schema = Value::Object(tool.output_schema.unwrap().as_ref().clone());
        let validator = jsonschema::validator_for(&out_schema).unwrap();

        let result = call(
            &fixture,
            &json!({
                "start_date": "2027-03-16",
                "amount": 10,
                "unit": "days",
                "mode": "civil",
                "territory": "alsace_moselle"
            }),
        )
        .await;
        assert_eq!(result.is_error, Some(false));
        let content = result.structured_content.clone().unwrap();
        assert!(validator.is_valid(&content), "{content}");
        assert_eq!(content["raw_expiry_date"], "2027-03-26");
        assert_eq!(content["expiry_date"], "2027-03-30");
        assert_eq!(content["extended_reason"], "weekend_and_holiday");
        assert_eq!(
            content["holidays_encountered"],
            json!([
                {"date": "2027-03-26", "name": "Vendredi saint"},
                {"date": "2027-03-29", "name": "Lundi de Pâques"}
            ])
        );
        assert!(content["deadline_note"].as_str().unwrap().contains("Alsace-Moselle"));
        assert_eq!(serde_json::from_str::<Value>(text_of(&result)).unwrap(), content);

        // Zéro appel réseau (aucun port externe sollicité) et une ligne d'audit.
        assert_eq!(
            (
                fixture.corpus.calls(),
                fixture.doctrine.calls(),
                fixture.guidance.calls(),
                fixture.case_law.calls(),
            ),
            (0, 0, 0, 0)
        );
        let records = fixture.audit.records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].tool, ToolName::FR_COMPUTE_DEADLINE);
        assert_eq!(records[0].status, AuditStatus::Ok);
        assert_eq!(records[0].output_count_or_size, 1);
    }

    #[tokio::test]
    async fn invalid_arguments_are_audited_without_network() {
        let fixture = Fixture::default();
        let bad_fiscal = call(
            &fixture,
            &json!({
                "start_date": "2026-09-15",
                "amount": 2,
                "unit": "years",
                "mode": "fiscal_year_end",
                "extend_if_non_working": true
            }),
        )
        .await;
        assert_eq!(bad_fiscal.is_error, Some(true));
        assert!(bad_fiscal.structured_content.is_none());
        assert!(text_of(&bad_fiscal).starts_with("[invalid_arg] extend_if_non_working=true"));

        let records = fixture.audit.records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].error_code, Some(ErrorCode::InvalidArg));
        assert_eq!(fixture.corpus.calls(), 0);
    }

    #[tokio::test]
    async fn descriptor_declares_closed_world_hint_and_authoring_rules() {
        let tool = descriptor(&Fixture::default()).await;
        assert_eq!(tool.name, "fr_compute_deadline");
        assert_eq!(tool.title.as_deref(), Some("Compute French legal deadline"));
        let annotations = tool.annotations.as_ref().unwrap();
        assert_eq!(annotations.title.as_deref(), tool.title.as_deref());
        assert_eq!(annotations.read_only_hint, Some(true));
        assert_eq!(annotations.destructive_hint, Some(false));
        assert_eq!(annotations.idempotent_hint, Some(true));
        assert_eq!(annotations.open_world_hint, Some(false));

        let description = tool.description.as_deref().unwrap();
        assert_eq!(description, DESCRIPTION);
        assert!(description.chars().count() <= 1_000);
        assert_eq!(description.split(". ").count(), 5);
    }
}
