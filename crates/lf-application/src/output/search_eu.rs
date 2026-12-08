//! Sortie de `fr_search_eu` (jalon MEU, ADR-0043) : `SearchEuOutput` et sa métrique d'audit.
//!
//! Une page de résultats EUR-Lex, CJUE ou CEDH, jamais leur texte intégral. Les deux champs
//! constants de la réponse (`attribution`, `eu_law_note`) sont ajoutés par la vue de
//! `lf-adapter-mcp` : la politique de taille leur réserve [`EU_LAW_CONSTANTS_RESERVE_CHARS`]
//! caractères.

use lf_domain::eu::{EuLanguage, EuSearchHit, EuSourceFilter};

use crate::audited::AuditMetric;

/// Caractères réservés, dans le calcul de taille d'une réponse, aux champs constants ajoutés par
/// la vue (`attribution` et `eu_law_note`, clés, guillemets et virgules compris).
pub const EU_LAW_CONSTANTS_RESERVE_CHARS: usize = 1_200;

/// Réponse de `fr_search_eu` : une page de résultats européens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchEuOutput {
    /// Total annoncé par la source (disponible pour HUDOC seul, absent pour CELLAR SPARQL).
    pub total: Option<u64>,
    /// Page servie, à partir de 1.
    pub page: u32,
    /// Vrai si au moins un résultat suit dans la fenêtre atteignable.
    pub has_more: bool,
    /// Filtre de source appliqué.
    pub source: EuSourceFilter,
    /// Langue demandée.
    pub language: EuLanguage,
    /// Résultats de la page ; jamais retirés par le plafond de réponse, qui raccourcit les titres.
    pub hits: Vec<EuSearchHit>,
    /// Remarque éventuelle : aucun résultat, panne partielle en mode `all`, titres raccourcis.
    pub note: Option<String>,
}

impl AuditMetric for SearchEuOutput {
    /// Nombre de résultats renvoyés, et non `total`.
    fn output_count_or_size(&self) -> u64 {
        u64::try_from(self.hits.len()).unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::testing::fixtures::eu;

    #[test]
    fn the_metric_counts_the_hits_returned_not_the_total() {
        let mut output = SearchEuOutput {
            total: Some(120),
            page: 1,
            has_more: true,
            source: EuSourceFilter::All,
            language: EuLanguage::Fr,
            hits: Vec::new(),
            note: None,
        };
        assert_eq!(output.output_count_or_size(), 0);
        output.hits = vec![eu::hit("RGPD"), eu::cjue_hit("Schrems II")];
        assert_eq!(output.output_count_or_size(), 2);
    }
}
