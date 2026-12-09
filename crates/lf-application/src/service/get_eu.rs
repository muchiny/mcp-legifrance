//! Méthode de façade `LegalService::get_eu` pour `fr_get_eu` (jalon MEU, ADR-0043).

use std::future::Future;

use crate::{
    audited::CallMeta,
    error::AppError,
    input::{GetEuInput, ToolCall},
    output::get_eu::GetEuOutput,
    ports::{
        AuditLog, Clock, EuropeanLaw, JudicialOpenData, LegalCorpus, PublicGuidance, TaxDoctrine,
    },
    tools::ToolName,
    usecase::get_eu::GetEuUseCase,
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
    /// `fr_get_eu` : lecture d'un acte EUR-Lex, d'un arrêt CJUE ou d'une décision CEDH par
    /// CELEX, ECLI ou identifiant HUDOC. Métrique d'audit : caractères renvoyés.
    ///
    /// # Errors
    ///
    /// `invalid_arg`, `not_found`, `config_error` (source coupée, sans E/S), `rate_limited`,
    /// `upstream_error`, dépassement d'échéance ou `audit_error` en mode strict.
    pub async fn get_eu(
        &self,
        call: ToolCall<GetEuInput>,
        cancel: impl Future<Output = ()> + Send,
    ) -> Result<GetEuOutput, AppError> {
        let meta = CallMeta::new(ToolName::FR_GET_EU, self.clock.now_utc(), call.canonical);
        let input = call.input;
        let use_case = GetEuUseCase::new(&self.eu_law);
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
        ports::{AuditStatus, EuLawError},
        service::bofip_fixtures::{service_with_eu_law, service_without_doctrine},
        testing::fixtures::eu,
    };

    fn call(arguments: &str, id: Option<&str>) -> ToolCall<GetEuInput> {
        ToolCall {
            input: Ok(GetEuInput { id: id.map(str::to_owned), ..GetEuInput::default() }),
            canonical: CanonicalInput::new(arguments),
        }
    }

    #[tokio::test]
    async fn get_eu_is_audited_and_handles_errors_and_disabled_default() {
        let (service, log) = service_with_eu_law();
        service.eu_law.push_get(Ok(eu::doc("Article premier.")));
        let out = service
            .get_eu(call(r#"{"id":"32016R0679"}"#, Some("32016R0679")), pending())
            .await
            .unwrap();
        assert_eq!(out.reading.text.as_deref(), Some("Article premier."));
        assert_eq!(log.records()[0].tool, ToolName::FR_GET_EU);
        assert_eq!(log.records()[0].status, AuditStatus::Ok);
        assert_eq!(log.records()[0].output_count_or_size, 16);
        assert_eq!((service.eu_law.calls(), service.corpus.calls()), (1, 0));

        let bad = ToolCall {
            input: Err(InputError { message: "bad".to_owned() }),
            canonical: CanonicalInput::new("{}"),
        };
        assert_eq!(
            service.get_eu(bad, pending()).await.unwrap_err().code(),
            Some(ErrorCode::InvalidArg)
        );

        service.eu_law.push_get(Err(EuLawError::NotFound));
        assert_eq!(
            service.get_eu(call("{}", Some("32016R0679")), pending()).await.unwrap_err().code(),
            Some(ErrorCode::NotFound)
        );

        let (plain, log) = service_without_doctrine();
        let err = plain.get_eu(call("{}", Some("32016R0679")), pending()).await.unwrap_err();
        assert_eq!(err, AppError::config(messages::EU_LAW_DISABLED_MESSAGE));
        assert_eq!(log.records()[0].error_code, Some(ErrorCode::ConfigError));
    }
}
