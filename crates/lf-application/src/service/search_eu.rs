//! Méthode de façade `LegalService::search_eu` pour `fr_search_eu` (jalon MEU, ADR-0043).

use std::future::Future;

use crate::{
    audited::CallMeta,
    error::AppError,
    input::{SearchEuInput, ToolCall},
    output::search_eu::SearchEuOutput,
    ports::{
        AuditLog, Clock, EuropeanLaw, JudicialOpenData, LegalCorpus, PublicGuidance, TaxDoctrine,
    },
    tools::ToolName,
    usecase::search_eu::SearchEuUseCase,
};

use super::LegalService;

impl<
    C: LegalCorpus,
    A: AuditLog,
    K: Clock,
    D: TaxDoctrine,
    G: PublicGuidance,
    J: JudicialOpenData,
    E: EuropeanLaw,
> LegalService<C, A, K, D, G, J, E>
{
    /// `fr_search_eu` : recherche dans le droit européen (EUR-Lex, CJUE via CELLAR ; CEDH via
    /// HUDOC). Métrique d'audit : nombre de résultats renvoyés.
    ///
    /// # Errors
    ///
    /// `invalid_arg`, `config_error` (source coupée, sans E/S), `rate_limited`, `upstream_error`,
    /// dépassement d'échéance ou `audit_error` en mode strict.
    pub async fn search_eu(
        &self,
        call: ToolCall<SearchEuInput>,
        cancel: impl Future<Output = ()> + Send,
    ) -> Result<SearchEuOutput, AppError> {
        let meta = CallMeta::new(ToolName::FR_SEARCH_EU, self.clock.now_utc(), call.canonical);
        let input = call.input;
        let use_case = SearchEuUseCase::new(&self.eu_law);
        self.audited.run(meta, cancel, async move { use_case.execute(input?).await }).await
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        error::ErrorCode,
        input::{CanonicalInput, InputError},
        messages,
        ports::{AuditStatus, EuLawError, PisteEnvironment},
        service::bofip_fixtures::{service_with_eu_law, service_without_doctrine},
        testing::fixtures::eu,
    };

    fn call(arguments: &str, query: Option<&str>) -> ToolCall<SearchEuInput> {
        ToolCall {
            input: Ok(SearchEuInput {
                query: query.map(str::to_owned),
                ..SearchEuInput::default()
            }),
            canonical: CanonicalInput::new(arguments),
        }
    }

    #[tokio::test]
    async fn search_eu_is_audited_and_isolated_from_corpus() {
        let (service, log) = service_with_eu_law();
        let hits = vec![eu::hit("RGPD"), eu::cjue_hit("Schrems II")];
        service.eu_law.push_search(Ok(eu::page(hits.clone(), true, None)));
        let out =
            service.search_eu(call(r#"{"query":"RGPD"}"#, Some("RGPD")), pending()).await.unwrap();
        assert_eq!(out.hits, hits);
        let records = log.records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].tool, ToolName::FR_SEARCH_EU);
        assert_eq!(records[0].status, AuditStatus::Ok);
        assert_eq!(records[0].output_count_or_size, 2);
        assert_eq!(records[0].env, PisteEnvironment::Sandbox);
        assert_eq!((service.eu_law.calls(), service.corpus.calls()), (1, 0));
    }

    #[tokio::test]
    async fn search_eu_audits_invalid_and_port_errors_and_disabled_default() {
        let (service, log) = service_with_eu_law();
        let bad = ToolCall {
            input: Err(InputError { message: "bad".to_owned() }),
            canonical: CanonicalInput::new("{}"),
        };
        assert_eq!(
            service.search_eu(bad, pending()).await.unwrap_err().code(),
            Some(ErrorCode::InvalidArg)
        );

        service.eu_law.push_search(Err(EuLawError::Timeout));
        assert_eq!(
            service.search_eu(call("{}", Some("RGPD")), pending()).await.unwrap_err().code(),
            Some(ErrorCode::UpstreamError)
        );
        assert_eq!(log.records().len(), 2);

        let (plain, log) = service_without_doctrine();
        let err = plain.search_eu(call("{}", Some("RGPD")), pending()).await.unwrap_err();
        assert_eq!(err, AppError::config(messages::EU_LAW_DISABLED_MESSAGE));
        assert_eq!(log.records()[0].error_code, Some(ErrorCode::ConfigError));
    }
}
