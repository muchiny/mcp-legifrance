//! Sortie de `fr_get_eu` (jalon MEU, ADR-0043) : `GetEuOutput` et sa métrique d'audit.
//!
//! Le document européen (métadonnées, autorité, langue, attribution, adresse publique) et sa
//! [`Reading`] déjà calculée par le cas d'usage. Le texte du champ `doc.text` est vidé après
//! lecture : il n'est jamais dupliqué.

use lf_domain::eu::EuDoc;

use crate::{audited::AuditMetric, budget::Reading, output::get_text::returned_chars};

/// Ce que `GetEuUseCase` rend.
#[derive(Debug, Clone, PartialEq)]
pub struct GetEuOutput {
    /// Métadonnées du document européen. `doc.text` est vidé : la lecture est dans `reading`.
    pub doc: EuDoc,
    /// Résumé, fenêtre de texte ou passages, selon les paramètres de lecture.
    pub reading: Reading,
}

impl AuditMetric for GetEuOutput {
    /// Caractères renvoyés (05 §5.0.1).
    fn output_count_or_size(&self) -> u64 {
        u64::try_from(returned_chars(&self.reading)).unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use lf_domain::text::{Summary, SummarySource};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::testing::fixtures::eu;

    #[test]
    fn the_metric_counts_the_returned_characters() {
        let reading = Reading {
            summary: Some(Summary {
                source: SummarySource::Lead,
                text: "Règlement UE".to_owned(),
                truncated: false,
            }),
            text: Some("été".to_owned()),
            text_length: 9_999,
            next_offset: None,
            passages: None,
            note: None,
            summary_truncated: false,
        };
        let output = GetEuOutput { doc: eu::doc(""), reading };
        assert_eq!(output.output_count_or_size(), 15);
    }
}
