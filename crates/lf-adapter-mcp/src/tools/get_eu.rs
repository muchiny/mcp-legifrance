//! Outil `fr_get_eu` (jalon MEU, ADR-0043) : lecture d'un acte EUR-Lex, d'un arrêt CJUE (CELLAR)
//! ou d'une décision CEDH (HUDOC) par CELEX, ECLI ou HUDOC itemid, avec lecture progressive.

use lf_application::{
    input::GetEuInput,
    ports::{
        AuditLog, Clock, EuropeanLaw, JudicialOpenData, LegalCorpus, PublicGuidance, TaxDoctrine,
    },
};
use rmcp::{Json, model::JsonObject};
use rmcp_macros::{tool, tool_router};
use tokio_util::sync::CancellationToken;

use crate::{
    decode::to_call,
    failure::ToolFailure,
    params::get_eu::GetEuParams,
    schema::{input_schema, output_schema},
    server::LegifranceServer,
    views::get_eu::EuDocView,
};

/// Description du descripteur `fr_get_eu` (4 phrases, <= 1 000 car., zéro URL, zéro `e.g.`).
pub(crate) const DESCRIPTION: &str = "Read one European Union act, CJEU decision (via CELLAR) or ECHR judgment/decision (via HUDOC) by its canonical id: a CELEX number (for example 32016R0679 or 12012E063), a CJEU or ECHR ECLI (for example ECLI:EU:C:2020:559), or a HUDOC item id (for example HUDOC:001-145240), from fr_search_eu or direct knowledge. Returns verbatim text with progressive disclosure like fr_get_text (`detail`, `offset`, `max_chars`, `focus`), official `source_url`, citation and legal `authority`. Pass `language` (fr or en); for HUDOC, if the requested language is absent, the other official language is returned with `fallback_from`. No PISTE account is required; this tool does not assess primacy or direct effect in a specific case.";

#[tool_router(router = get_eu_router, vis = "pub(crate)")]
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
        name = "fr_get_eu",
        title = "Read an EU or ECHR document",
        description = DESCRIPTION,
        input_schema = input_schema::<GetEuParams>(),
        output_schema = output_schema::<EuDocView>(),
        annotations(
            title = "Read an EU or ECHR document",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn fr_get_eu(
        &self,
        args: JsonObject,
        ct: CancellationToken,
    ) -> Result<Json<EuDocView>, ToolFailure> {
        let call = to_call::<GetEuParams, GetEuInput>(args);
        let output = self.service.get_eu(call, ct.cancelled()).await?;
        Ok(Json(EuDocView::from(output)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_respects_rules() {
        assert!(DESCRIPTION.chars().count() <= 1_000);
        assert!(DESCRIPTION.contains("fr_search_eu"));
        assert!(DESCRIPTION.contains("fr_get_text"));
        assert!(!DESCRIPTION.contains("http"));
        assert!(!DESCRIPTION.contains("e.g."));
    }

    #[cfg(feature = "test-support")]
    mod over_the_wire {
        use lf_application::{
            error::ErrorCode,
            ports::{AuditStatus, EuLawError},
            tools::ToolName,
        };
        use lf_domain::{
            date::CivilDate,
            eu::{CelexId, EuDoc, EuDocId, EuLanguage, EuResourceKind, EuSource, EuSourceUrl},
            text::LongText,
        };
        use pretty_assertions::assert_eq;
        use rmcp::model::CallToolRequestParams;
        use serde_json::{Value, json};

        use crate::{testing::Fixture, views::search_eu::EU_LAW_NOTE};

        fn sample_doc(body: &str) -> EuDoc {
            let celex = CelexId::parse("32016R0679").unwrap();
            EuDoc {
                id: EuDocId::Celex(celex.clone()),
                source: EuSource::EurLex,
                kind: EuResourceKind::Regulation,
                title: "RGPD".to_owned(),
                date: CivilDate::new(2016, 4, 27),
                ecli: None,
                celex: Some(celex.clone()),
                language: EuLanguage::Fr,
                fallback_from: None,
                respondent: None,
                articles: Vec::new(),
                citation: "EUR-Lex, CELEX 32016R0679, 27 avril 2016".to_owned(),
                source_url: EuSourceUrl::for_celex(&celex, EuLanguage::Fr),
                text: LongText::from_plain(body).unwrap(),
            }
        }

        fn request(arguments: &Value) -> CallToolRequestParams {
            let mut params = CallToolRequestParams::new("fr_get_eu");
            params.arguments = arguments.as_object().cloned();
            params
        }

        #[tokio::test]
        async fn descriptor_read_not_found_and_invalid_arg_over_the_wire() {
            let fixture = Fixture::default();
            fixture.eu_law.push_get(Ok(sample_doc("Article 1. Objet et objectifs.")));
            let client = fixture.connect().await;

            let tools = client.list_all_tools().await.unwrap();
            let tool = tools.iter().find(|t| t.name == "fr_get_eu").unwrap();
            assert_eq!(tool.title.as_deref(), Some("Read an EU or ECHR document"));
            assert_eq!(tool.annotations.as_ref().unwrap().open_world_hint, Some(true));

            let res = client
                .call_tool(request(&json!({"id": "32016R0679", "detail": "full"})))
                .await
                .unwrap();
            assert_eq!(res.is_error, Some(false));
            let sc = res.structured_content.unwrap();
            assert_eq!(sc["id"], "CELEX:32016R0679");
            assert_eq!(sc["authority"], "eu_legislation");
            assert_eq!(sc["eu_law_note"], EU_LAW_NOTE);
            assert_eq!(sc["text"], "Article 1. Objet et objectifs.");
            assert_eq!(fixture.audit.records()[0].tool, ToolName::FR_GET_EU);
            assert_eq!(fixture.audit.records()[0].status, AuditStatus::Ok);
            assert_eq!(fixture.corpus.calls(), 0);

            fixture.eu_law.push_get(Err(EuLawError::NotFound));
            let missing = client.call_tool(request(&json!({"id": "32016R0679"}))).await.unwrap();
            assert!(missing.content[0].as_text().unwrap().text.starts_with("[not_found] "));
            assert_eq!(fixture.audit.records()[1].error_code, Some(ErrorCode::NotFound));

            let bad =
                client.call_tool(request(&json!({"id": "LEGIARTI000006419288"}))).await.unwrap();
            assert!(bad.content[0].as_text().unwrap().text.starts_with("[invalid_arg] "));
            assert_eq!(fixture.audit.records()[2].error_code, Some(ErrorCode::InvalidArg));
        }
    }
}
