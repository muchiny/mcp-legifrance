//! Langue de recherche et de lecture pour le droit européen (`fr` par défaut, `en` ; ADR-0043).

use crate::error::{DomainError, echo};

/// Langue demandée ou servie pour un document européen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum EuLanguage {
    /// Français (défaut).
    #[default]
    Fr,
    /// Anglais (ou repli explicite sur HUDOC lorsque la version française manque).
    En,
}

impl EuLanguage {
    /// Parse `raw` (`"fr"` ou `"en"`, insensible à la casse ASCII, blancs tolérés).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidEuLanguage`] pour toute autre valeur.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fr" => Ok(Self::Fr),
            "en" => Ok(Self::En),
            _ => Err(DomainError::InvalidEuLanguage { input: echo(raw) }),
        }
    }

    /// Code ISO 639-1 (`"fr"` ou `"en"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fr => "fr",
            Self::En => "en",
        }
    }

    /// URI d'autorité CELLAR pour `cdm:expression_uses_language`.
    #[must_use]
    pub const fn cellar_uri(self) -> &'static str {
        match self {
            Self::Fr => "http://publications.europa.eu/resource/authority/language/FRA",
            Self::En => "http://publications.europa.eu/resource/authority/language/ENG",
        }
    }

    /// Segment de langue d'une adresse publique EUR-Lex (`FR` ou `EN`).
    #[must_use]
    pub const fn eurlex_path_code(self) -> &'static str {
        match self {
            Self::Fr => "FR",
            Self::En => "EN",
        }
    }

    /// Code langue ISO 639-2 utilisé par HUDOC (`FRE` ou `ENG`).
    #[must_use]
    pub const fn hudoc_code(self) -> &'static str {
        match self {
            Self::Fr => "FRE",
            Self::En => "ENG",
        }
    }

    /// Segment de langue d'une adresse publique HUDOC (`fre` ou `eng`).
    #[must_use]
    pub const fn hudoc_url_lang(self) -> &'static str {
        match self {
            Self::Fr => "fre",
            Self::En => "eng",
        }
    }

    /// Parse un code langue HUDOC (`"FRE"` / `"ENG"`).
    #[must_use]
    pub fn from_hudoc_code(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "FRE" => Some(Self::Fr),
            "ENG" => Some(Self::En),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn language_parsing_and_protocol_codes() {
        assert_eq!(EuLanguage::default(), EuLanguage::Fr);
        assert_eq!(EuLanguage::parse(" FR ").unwrap(), EuLanguage::Fr);
        assert_eq!(EuLanguage::parse("en").unwrap(), EuLanguage::En);
        assert_eq!(EuLanguage::Fr.as_str(), "fr");
        assert_eq!(EuLanguage::En.as_str(), "en");
        assert!(EuLanguage::Fr.cellar_uri().ends_with("/FRA"));
        assert!(EuLanguage::En.cellar_uri().ends_with("/ENG"));
        assert_eq!(EuLanguage::Fr.eurlex_path_code(), "FR");
        assert_eq!(EuLanguage::En.eurlex_path_code(), "EN");
        assert_eq!(EuLanguage::Fr.hudoc_code(), "FRE");
        assert_eq!(EuLanguage::En.hudoc_code(), "ENG");
        assert_eq!(EuLanguage::Fr.hudoc_url_lang(), "fre");
        assert_eq!(EuLanguage::En.hudoc_url_lang(), "eng");
        assert_eq!(EuLanguage::from_hudoc_code("FRE"), Some(EuLanguage::Fr));
        assert_eq!(EuLanguage::from_hudoc_code(" eng "), Some(EuLanguage::En));
        assert_eq!(EuLanguage::from_hudoc_code("RUM"), None);

        for bad in ["", "de", "fra", "eng", "es"] {
            assert_eq!(
                EuLanguage::parse(bad),
                Err(DomainError::InvalidEuLanguage { input: echo(bad) })
            );
        }
    }
}
