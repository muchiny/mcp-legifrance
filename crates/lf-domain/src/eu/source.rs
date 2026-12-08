//! Sources européennes servies par `fr_search_eu` et `fr_get_eu` (ADR-0043, Q70).

use crate::error::{DomainError, echo};

/// Source juridique européenne d'un document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EuSource {
    /// Législation et traités de l'Union européenne (EUR-Lex / CELLAR).
    EurLex,
    /// Jurisprudence de la Cour de justice de l'Union européenne (CELLAR).
    Cjue,
    /// Jurisprudence de la Cour européenne des droits de l'homme (HUDOC).
    Cedh,
}

impl EuSource {
    /// Nom sérialisé (`snake_case` / minuscule) dans les schémas et réponses MCP.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EurLex => "eurlex",
            Self::Cjue => "cjue",
            Self::Cedh => "cedh",
        }
    }
}

/// Filtre `source` de `fr_search_eu` : une source précise ou les trois réunies (`all`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum EuSourceFilter {
    /// EUR-Lex, CJUE et CEDH (défaut).
    #[default]
    All,
    /// Législation et traités de l'UE seuls.
    EurLex,
    /// Jurisprudence de la CJUE seule.
    Cjue,
    /// Jurisprudence de la CEDH seule.
    Cedh,
}

impl EuSourceFilter {
    /// Parse `raw` (insensible à la casse ASCII, blancs autour tolérés).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidEuSource`] si la valeur sort de `{all, eurlex, cjue, cedh}`.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" => Ok(Self::All),
            "eurlex" => Ok(Self::EurLex),
            "cjue" => Ok(Self::Cjue),
            "cedh" => Ok(Self::Cedh),
            _ => Err(DomainError::InvalidEuSource { input: echo(raw) }),
        }
    }

    /// Valeur canonique de ce filtre.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::EurLex => "eurlex",
            Self::Cjue => "cjue",
            Self::Cedh => "cedh",
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn eu_source_names() {
        assert_eq!(EuSource::EurLex.as_str(), "eurlex");
        assert_eq!(EuSource::Cjue.as_str(), "cjue");
        assert_eq!(EuSource::Cedh.as_str(), "cedh");
    }

    #[test]
    fn eu_source_filter_parses_closed_values_case_insensitively() {
        assert_eq!(EuSourceFilter::default(), EuSourceFilter::All);
        for (raw, expected, canonical) in [
            ("all", EuSourceFilter::All, "all"),
            (" EURLEX ", EuSourceFilter::EurLex, "eurlex"),
            ("CjUe", EuSourceFilter::Cjue, "cjue"),
            ("CEDH", EuSourceFilter::Cedh, "cedh"),
        ] {
            let parsed = EuSourceFilter::parse(raw).unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_str(), canonical);
        }
        for bad in ["", "ue", "echr", "curia", "jorf"] {
            assert_eq!(
                EuSourceFilter::parse(bad),
                Err(DomainError::InvalidEuSource { input: echo(bad) })
            );
        }
    }
}
