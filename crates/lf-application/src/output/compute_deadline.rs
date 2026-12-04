//! Sortie de `fr_compute_deadline` (ADR-0040, jalon MT) : `ComputeDeadlineOutput` et sa métrique
//! d'audit.

use lf_domain::deadline::DeadlineResult;

use crate::audited::AuditMetric;

/// Ce que `ComputeDeadlineUseCase` rend à l'adapter MCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputeDeadlineOutput {
    /// Résultat pur du calcul calendaire (`lf-domain`).
    pub result: DeadlineResult,
    /// Écart signé en jours entre `expiry_date` et le jour courant à Paris (`Clock::today_paris`).
    /// Positif : échéance future ; `0` : jour J ; négatif : échéance dépassée.
    pub days_remaining_from_today: i64,
}

/// Métrique d'audit : `1` pour un calcul réussi (une échéance produite).
impl AuditMetric for ComputeDeadlineOutput {
    fn output_count_or_size(&self) -> u64 {
        1
    }
}

#[cfg(test)]
mod tests {
    use lf_domain::{
        date::CivilDate,
        deadline::{DeadlineMode, DeadlineSpec, DeadlineUnit, Territory, compute_deadline},
    };
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_metric_is_one_computed_deadline() {
        let result = compute_deadline(&DeadlineSpec {
            start_date: CivilDate::new(2026, 6, 1).unwrap(),
            amount: 10,
            unit: DeadlineUnit::Days,
            mode: DeadlineMode::Civil,
            territory: Territory::Metropole,
            extend_if_non_working: None,
        })
        .unwrap();
        let output = ComputeDeadlineOutput { result, days_remaining_from_today: 5 };
        assert_eq!(output.output_count_or_size(), 1);
    }
}
