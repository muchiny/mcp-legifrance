//! Outil `fr_search_eu` (jalon MEU, ADR-0043) : recherche dans EUR-Lex, CJUE (CELLAR) et CEDH
//! (HUDOC), 100 % open data sans compte PISTE.

use lf_application::{
    input::SearchEuInput,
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
    params::search_eu::SearchEuParams,
    schema::{input_schema, output_schema},
    server::LegifranceServer,
    views::search_eu::EuSearchView,
};

/// Description du descripteur `fr_search_eu` (5 phrases, <= 1 000 car., zéro URL, zéro `e.g.`).
pub(crate) const DESCRIPTION: &str = "Search European Union law and CJEU case law via CELLAR (EUR-Lex) and European Court of Human Rights case law via HUDOC, with no PISTE account required. Filter by `source` (all, eurlex, cjue, cedh), `language` (fr or en), and optional `date_from`/`date_to` (YYYY-MM-DD). CELLAR searches titles and metadata with accent-sensitive words (for example données, not donnees), so use concise accented terms or switch to language=\"en\". Returns canonical ids (CELEX, ECLI, HUDOC) and official links to read in full with fr_get_eu, never the document body. ECHR HUDOC free reuse is restricted to private, informational or educational use.";

#[tool_router(router = search_eu_router, vis = "pub(crate)")]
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
        name = "fr_search_eu",
        title = "Search EU and ECHR law",
        description = DESCRIPTION,
        input_schema = input_schema::<SearchEuParams>(),
        output_schema = output_schema::<EuSearchView>(),
        annotations(
            title = "Search EU and ECHR law",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn fr_search_eu(
        &self,
        args: JsonObject,
        ct: CancellationToken,
    ) -> Result<Json<EuSearchView>, ToolFailure> {
        let call = to_call::<SearchEuParams, SearchEuInput>(args);
        let output = self.service.search_eu(call, ct.cancelled()).await?;
        Ok(Json(EuSearchView::from(output)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_respects_rules() {
        assert!(DESCRIPTION.chars().count() <= 1_000);
        assert!(DESCRIPTION.contains("fr_get_eu"));
        assert!(!DESCRIPTION.contains("http"));
        assert!(!DESCRIPTION.contains("e.g."));
    }

    #[cfg(feature = "test-support")]
    mod over_the_wire {
        use std::time::Duration;

        use lf_application::{
            error::ErrorCode,
            messages::EU_LAW_DISABLED_MESSAGE,
            ports::{AuditStatus, EuLawError},
            tools::ToolName,
        };
        use lf_domain::{
            date::CivilDate,
            eu::{
                CelexId, EuDocId, EuEcli, EuLanguage, EuResourceKind, EuSearchHit, EuSearchPage,
                EuSource, EuSourceUrl,
            },
        };
        use pretty_assertions::assert_eq;
        use rmcp::model::CallToolRequestParams;
        use serde_json::{Value, json};

        use crate::{
            testing::Fixture,
            views::search_eu::{ATTRIBUTION_ALL, EU_LAW_NOTE},
        };

        fn sample_hits() -> Vec<EuSearchHit> {
            let celex = CelexId::parse("32016R0679").unwrap();
            let ecli = EuEcli::parse("ECLI:EU:C:2020:559").unwrap();
            vec![
                EuSearchHit {
                    id: EuDocId::Celex(celex.clone()),
                    source: EuSource::EurLex,
                    kind: EuResourceKind::Regulation,
                    title: "RGPD".to_owned(),
                    date: CivilDate::new(2016, 4, 27),
                    ecli: None,
                    language: EuLanguage::Fr,
                    citation: "EUR-Lex, CELEX 32016R0679, 27 avril 2016".to_owned(),
                    source_url: EuSourceUrl::for_celex(&celex, EuLanguage::Fr),
                },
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
                },
            ]
        }

        fn request(arguments: &Value) -> CallToolRequestParams {
            let mut params = CallToolRequestParams::new("fr_search_eu");
            params.arguments = arguments.as_object().cloned();
            params
        }

        #[tokio::test]
        async fn descriptor_search_success_errors_and_disabled_over_the_wire() {
            let fixture = Fixture::default();
            fixture.eu_law.push_search(Ok(EuSearchPage {
                hits: sample_hits(),
                has_more: true,
                total: None,
                note: None,
            }));
            let client = fixture.connect().await;

            let tools = client.list_all_tools().await.unwrap();
            let tool = tools.iter().find(|t| t.name == "fr_search_eu").unwrap();
            assert_eq!(tool.title.as_deref(), Some("Search EU and ECHR law"));
            assert_eq!(tool.annotations.as_ref().unwrap().open_world_hint, Some(true));

            let res = client.call_tool(request(&json!({"query": "données"}))).await.unwrap();
            assert_eq!(res.is_error, Some(false));
            let sc = res.structured_content.unwrap();
            assert_eq!(sc["hits"].as_array().unwrap().len(), 2);
            assert_eq!(sc["attribution"], ATTRIBUTION_ALL);
            assert_eq!(sc["eu_law_note"], EU_LAW_NOTE);
            assert_eq!(fixture.corpus.calls(), 0);
            assert_eq!(fixture.audit.records()[0].tool, ToolName::FR_SEARCH_EU);
            assert_eq!(fixture.audit.records()[0].status, AuditStatus::Ok);

            // Erreur en bande sans fuite des mots de requête.
            fixture.eu_law.push_search(Err(EuLawError::RateLimited {
                retry_after: Some(Duration::from_secs(30)),
            }));
            let limited =
                client.call_tool(request(&json!({"query": "zzsentinellezz"}))).await.unwrap();
            assert_eq!(limited.is_error, Some(true));
            let msg = &limited.content[0].as_text().unwrap().text;
            assert!(msg.starts_with("[rate_limited] "));
            assert!(!msg.contains("zzsentinellezz"));

            // Source coupée -> [config_error].
            fixture.eu_law.push_search(Err(EuLawError::Disabled));
            let disabled = client.call_tool(request(&json!({"query": "tva"}))).await.unwrap();
            assert_eq!(
                disabled.content[0].as_text().unwrap().text,
                format!("[config_error] {EU_LAW_DISABLED_MESSAGE}")
            );

            // Argument invalide audité sans appel au port.
            let bad = client.call_tool(request(&json!({}))).await.unwrap();
            assert!(bad.content[0].as_text().unwrap().text.starts_with("[invalid_arg] "));
            assert_eq!(
                fixture.audit.records().last().unwrap().error_code,
                Some(ErrorCode::InvalidArg)
            );
        }
    }
}
