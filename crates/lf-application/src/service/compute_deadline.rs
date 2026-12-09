//! Méthode de façade `LegalService::compute_deadline` pour `fr_compute_deadline` (ADR-0040, MT).
//!
//! Un `impl LegalService` à la forme gelée de `service/mod.rs`, sous `Audited::run` avec
//! `ToolName::FR_COMPUTE_DEADLINE`. Zéro appel au corpus, à la doctrine, aux fiches ni à
//! Judilibre : fonctionne hors ligne et sans identifiants PISTE.

use std::future::Future;

use crate::{
    audited::CallMeta,
    error::AppError,
    input::{ComputeDeadlineInput, ToolCall},
    output::compute_deadline::ComputeDeadlineOutput,
    ports::{
        AuditLog, Clock, EuropeanLaw, JudicialOpenData, LegalCorpus, PublicGuidance, TaxDoctrine,
    },
    tools::ToolName,
    usecase::compute_deadline::ComputeDeadlineUseCase,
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
    /// `fr_compute_deadline` : calcule une échéance légale française hors ligne (ADR-0040).
    /// Métrique d'audit : `1` pour un calcul réussi.
    ///
    /// # Errors
    ///
    /// `invalid_arg` pour tout argument manquant, mal formé, hors plage ou incompatible avec le
    /// mode ; `audit_error` en mode strict si l'écriture du journal échoue.
    pub async fn compute_deadline(
        &self,
        call: ToolCall<ComputeDeadlineInput>,
        cancel: impl Future<Output = ()> + Send,
    ) -> Result<ComputeDeadlineOutput, AppError> {
        let meta =
            CallMeta::new(ToolName::FR_COMPUTE_DEADLINE, self.clock.now_utc(), call.canonical);
        let input = call.input;
        let use_case = ComputeDeadlineUseCase::new(&self.clock);
        self.audited.run(meta, cancel, async move { use_case.execute(&input?) }).await
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;

    use lf_domain::date::CivilDate;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        error::ErrorCode,
        input::{CanonicalInput, InputError},
        ports::AuditStatus,
        service::bofip_fixtures,
    };

    #[tokio::test]
    async fn compute_deadline_runs_offline_and_writes_one_audit_record() {
        let (service, log) = bofip_fixtures::service_without_doctrine();
        let call = ToolCall {
            input: Ok(ComputeDeadlineInput {
                start_date: Some("2026-10-20".to_owned()),
                amount: Some(14),
                unit: Some("days".to_owned()),
                mode: Some("civil".to_owned()),
                territory: None,
                extend_if_non_working: None,
            }),
            canonical: CanonicalInput::new(
                r#"{"amount":14,"mode":"civil","start_date":"2026-10-20","unit":"days"}"#,
            ),
        };
        let out = service.compute_deadline(call, pending()).await.unwrap();
        // 2026-10-20 + 14j = 2026-11-03 (mardi) ; horloge de la fixture au 2026-10-29 → +5 jours.
        assert_eq!(out.result.expiry_date, CivilDate::new(2026, 11, 3).unwrap());
        assert_eq!(out.days_remaining_from_today, 5);
        assert_eq!(service.corpus.calls(), 0);
        let records = log.records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].tool, ToolName::FR_COMPUTE_DEADLINE);
        assert_eq!(records[0].status, AuditStatus::Ok);
        assert_eq!(records[0].output_count_or_size, 1);
    }

    #[tokio::test]
    async fn decoding_and_validation_errors_are_audited_without_network() {
        let (service, log) = bofip_fixtures::service_without_doctrine();
        let bad_decode = ToolCall {
            input: Err(InputError { message: "amount: invalid type".to_owned() }),
            canonical: CanonicalInput::new(r#"{"amount":"dix"}"#),
        };
        let err = service.compute_deadline(bad_decode, pending()).await.unwrap_err();
        assert_eq!(err, AppError::invalid_argument("amount: invalid type"));

        let missing = ToolCall {
            input: Ok(ComputeDeadlineInput::default()),
            canonical: CanonicalInput::new("{}"),
        };
        let err = service.compute_deadline(missing, pending()).await.unwrap_err();
        assert_eq!(err, AppError::invalid_argument("start_date is required."));

        assert_eq!(service.corpus.calls(), 0);
        let records = log.records();
        assert_eq!(records.len(), 2);
        assert!(records.iter().all(|r| r.status == AuditStatus::Error));
        assert!(records.iter().all(|r| r.error_code == Some(ErrorCode::InvalidArg)));
    }
}
