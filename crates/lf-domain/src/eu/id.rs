//! Identifiants typés du droit européen : CELEX, ECLI européen (UE / CEDH) et HUDOC (ADR-0043).
//!
//! Chaque identifiant est normalisé en majuscules ASCII et borné à un alphabet fermé sans aucun
//! caractère de contrôle, guillemet, barre oblique ni opérateur : il ne peut jamais injecter de
//! syntaxe dans une requête SPARQL (CELLAR) ni dans une requête HUDOC.

use std::fmt;

use crate::error::{DomainError, echo};

use super::source::EuSource;

/// Longueur maximale d'un identifiant CELEX (hors préfixe `CELEX:`).
pub const CELEX_MAX_BYTES: usize = 40;
/// Longueur maximale d'un ECLI européen (`ECLI:CE:ECHR:AAAA:` + 30 caractères d'ordinal).
pub const EU_ECLI_MAX_BYTES: usize = 48;
/// Longueur maximale d'un identifiant HUDOC (`<3 chiffres>-<12 chiffres>`, hors préfixe `HUDOC:`).
pub const HUDOC_ID_MAX_BYTES: usize = 16;

/// Numéro CELEX (EUR-Lex / CJUE), ex. `32016R0679`, `02006L0112-20250414`, `62018CJ0311`,
/// `12012E063`, `52012XX0630(01)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CelexId(String);

impl CelexId {
    /// Valide et normalise un numéro CELEX (avec ou sans préfixe `CELEX:`).
    ///
    /// Alphabet strict : secteur initial (`0`–`9`, `C`, `E`), suivi de 4 à 39 caractères parmi
    /// `[A-Z0-9()_-]` contenant au moins une lettre et un chiffre.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidEuId`] si la forme est invalide.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let body = strip_ascii_prefix_ci(trimmed, "CELEX:").unwrap_or(trimmed);
        let upper = body.to_ascii_uppercase();
        if !(5..=CELEX_MAX_BYTES).contains(&upper.len()) {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        }
        let bytes = upper.as_bytes();
        let valid_first =
            bytes.first().is_some_and(|&b| b.is_ascii_digit() || b == b'C' || b == b'E');
        let valid_chars = bytes.iter().all(|b| {
            b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'(' | b')' | b'_' | b'-')
        });
        let has_letter = bytes.iter().any(u8::is_ascii_uppercase);
        let has_digit = bytes.iter().any(u8::is_ascii_digit);
        // Pas de tiret, underscore ni parenthèse ouvrante en fin.
        let bad_last = bytes.last().is_some_and(|&b| matches!(b, b'-' | b'_' | b'('));
        if !valid_first || !valid_chars || !has_letter || !has_digit || bad_last {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        }
        Ok(Self(upper))
    }

    /// Valeur brute du CELEX sans préfixe (`32016R0679`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Source correspondante : le secteur `6` désigne la jurisprudence CJUE, les autres EUR-Lex.
    #[must_use]
    pub fn source(&self) -> EuSource {
        if self.0.starts_with('6') { EuSource::Cjue } else { EuSource::EurLex }
    }
}

impl fmt::Display for CelexId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// ECLI européen (CJUE `ECLI:EU:C|T|F:…` ou CEDH `ECLI:CE:ECHR:…`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EuEcli(String);

impl EuEcli {
    /// Valide un ECLI de la CJUE (`ECLI:EU:C|T|F:<AAAA>:<ident>`) ou de la CEDH
    /// (`ECLI:CE:ECHR:<AAAA>:<ident>`).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidEuId`] pour toute autre forme (y compris un ECLI français `ECLI:FR:…`).
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let upper = raw.trim().to_ascii_uppercase();
        if upper.len() > EU_ECLI_MAX_BYTES {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        }
        let parts: Vec<&str> = upper.split(':').collect();
        let [prefix, cc, court, year, ordinal] = parts.as_slice() else {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        };
        if *prefix != "ECLI" {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        }
        let valid_pair = matches!((*cc, *court), ("EU", "C" | "T" | "F") | ("CE", "ECHR"));
        let year_ok = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
        let id_ok = (1..=30).contains(&ordinal.len())
            && ordinal.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'.');
        if !valid_pair || !year_ok || !id_ok {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        }
        Ok(Self(upper))
    }

    /// Valeur canonique de l'ECLI (`ECLI:EU:C:2020:559`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Source correspondante : `Cjue` pour `ECLI:EU:…`, `Cedh` pour `ECLI:CE:ECHR:…`.
    #[must_use]
    pub fn source(&self) -> EuSource {
        if self.0.starts_with("ECLI:CE:ECHR:") { EuSource::Cedh } else { EuSource::Cjue }
    }
}

impl fmt::Display for EuEcli {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identifiant de document HUDOC (CEDH), ex. `001-145240` (avec ou sans préfixe `HUDOC:`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HudocId(String);

impl HudocId {
    /// Valide un identifiant HUDOC (`<3 chiffres>-<1 à 12 chiffres>`, ex. `001-145240`, ou
    /// `HUDOC:001-145240`).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidEuId`] si la forme est invalide.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        let body = strip_ascii_prefix_ci(trimmed, "HUDOC:").unwrap_or(trimmed);
        if body.len() > HUDOC_ID_MAX_BYTES {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        }
        let Some((collection, number)) = body.split_once('-') else {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        };
        let ok = collection.len() == 3
            && collection.bytes().all(|b| b.is_ascii_digit())
            && (1..=12).contains(&number.len())
            && number.bytes().all(|b| b.is_ascii_digit());
        if !ok {
            return Err(DomainError::InvalidEuId { input: echo(raw) });
        }
        Ok(Self(body.to_owned()))
    }

    /// Identifiant brut sans préfixe (`001-145240`), tel qu'attendu par l'API HUDOC.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HudocId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identifiant unifié d'un document européen accepté par `fr_get_eu` (ADR-0043).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EuDocId {
    /// Numéro CELEX (EUR-Lex / CJUE), rendu sous la forme `CELEX:<numéro>`.
    Celex(CelexId),
    /// ECLI européen (CJUE ou CEDH), rendu sous la forme `ECLI:…`.
    Ecli(EuEcli),
    /// Identifiant HUDOC (CEDH), rendu sous la forme `HUDOC:<itemid>`.
    Hudoc(HudocId),
}

impl EuDocId {
    /// Parse un identifiant européen (`CELEX:…`, `ECLI:EU:…`, `ECLI:CE:ECHR:…`, `HUDOC:…`, ou
    /// forme nue CELEX / `001-…`).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidEuId`] si aucune des trois formes ne correspond.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        if strip_ascii_prefix_ci(trimmed, "ECLI:").is_some() {
            return EuEcli::parse(raw).map(Self::Ecli);
        }
        if strip_ascii_prefix_ci(trimmed, "HUDOC:").is_some() {
            return HudocId::parse(raw).map(Self::Hudoc);
        }
        if strip_ascii_prefix_ci(trimmed, "CELEX:").is_some() {
            return CelexId::parse(raw).map(Self::Celex);
        }
        if let Ok(hudoc) = HudocId::parse(raw) {
            return Ok(Self::Hudoc(hudoc));
        }
        CelexId::parse(raw).map(Self::Celex)
    }

    /// Source cible de cet identifiant.
    #[must_use]
    pub fn source(&self) -> EuSource {
        match self {
            Self::Celex(celex) => celex.source(),
            Self::Ecli(ecli) => ecli.source(),
            Self::Hudoc(_) => EuSource::Cedh,
        }
    }

    /// Forme canonique exposée dans les réponses MCP (`CELEX:…`, `ECLI:…` ou `HUDOC:…`).
    #[must_use]
    pub fn canonical(&self) -> String {
        match self {
            Self::Celex(celex) => format!("CELEX:{celex}"),
            Self::Ecli(ecli) => ecli.as_str().to_owned(),
            Self::Hudoc(hudoc) => format!("HUDOC:{hudoc}"),
        }
    }
}

impl fmt::Display for EuDocId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.canonical())
    }
}

/// Retire un préfixe ASCII `prefix` sans tenir compte de la casse.
fn strip_ascii_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let (head, rest) = s.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(rest)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn parses_celex_ecli_and_hudoc_in_prefixed_and_bare_forms() {
        for (raw, want_canon, want_source) in [
            ("32016R0679", "CELEX:32016R0679", EuSource::EurLex),
            ("celex:02006l0112-20250414", "CELEX:02006L0112-20250414", EuSource::EurLex),
            ("CELEX:12012E063", "CELEX:12012E063", EuSource::EurLex),
            ("52012XX0630(01)", "CELEX:52012XX0630(01)", EuSource::EurLex),
            ("C2020/123", "", EuSource::EurLex), // rejeté ci-dessous si `/`
            ("62018CJ0311", "CELEX:62018CJ0311", EuSource::Cjue),
            ("ecli:eu:c:2020:559", "ECLI:EU:C:2020:559", EuSource::Cjue),
            ("ECLI:EU:T:2023:100", "ECLI:EU:T:2023:100", EuSource::Cjue),
            ("ECLI:EU:F:2015:42", "ECLI:EU:F:2015:42", EuSource::Cjue),
            (
                "ECLI:CE:ECHR:2014:0701JUD004383511",
                "ECLI:CE:ECHR:2014:0701JUD004383511",
                EuSource::Cedh,
            ),
            ("HUDOC:001-145240", "HUDOC:001-145240", EuSource::Cedh),
            ("001-253207", "HUDOC:001-253207", EuSource::Cedh),
        ] {
            if want_canon.is_empty() {
                assert!(EuDocId::parse(raw).is_err(), "{raw}");
                continue;
            }
            let parsed = EuDocId::parse(raw).unwrap();
            assert_eq!(parsed.canonical(), want_canon, "{raw}");
            assert_eq!(parsed.to_string(), want_canon, "{raw}");
            assert_eq!(parsed.source(), want_source, "{raw}");
        }
        assert_eq!(CelexId::parse("32016R0679").unwrap().as_str(), "32016R0679");
        assert_eq!(CelexId::parse("C2020R01").unwrap().as_str(), "C2020R01");
        assert_eq!(CelexId::parse("E2020R01").unwrap().as_str(), "E2020R01");
        assert_eq!(HudocId::parse("HUDOC:001-145240").unwrap().as_str(), "001-145240");
        assert_eq!(EuEcli::parse("ECLI:EU:C:2020:559").unwrap().to_string(), "ECLI:EU:C:2020:559");
        // Bornes exactes : 48 octets pour ECLI CEDH et 16 octets pour HUDOC.
        let max_ecli = format!("ECLI:CE:ECHR:2020:{}", "A".repeat(30));
        assert_eq!(max_ecli.len(), EU_ECLI_MAX_BYTES);
        assert!(EuEcli::parse(&max_ecli).is_ok());
        let max_hudoc = "001-123456789012";
        assert_eq!(max_hudoc.len(), HUDOC_ID_MAX_BYTES);
        assert!(HudocId::parse(max_hudoc).is_ok());
    }

    #[test]
    fn rejects_malformed_and_injection_ids() {
        for bad in [
            "",
            "   ",
            "3201",
            "Z2016R0679",
            "320160679",
            "CABCDEF",
            "32016R0679-",
            "32016R0679_",
            "32016R0679(",
            "32016R0679\" } UNION { ?s ?p ?o",
            "32016R0679; DROP ALL",
            "CELEX:32016R0679/extra",
            &format!("32016R{}", "0".repeat(40)),
            // ECLI français, inconnu, mal formé, trop long.
            "ECLI:FR:CCASS:2020:CO00123",
            "ECLI:EU:X:2020:1",
            "ECLI:CE:OTHER:2020:1",
            "ECLI:EU:C:20:1",
            "ECLI:EU:C:2020:",
            "ECLI:EU:C:2020:1:EXTRA",
            "ECLI:EU:C:2020:1\" OR \"1",
            &format!("ECLI:EU:C:2020:{}", "A".repeat(60)),
            // HUDOC mal formé ou trop long.
            "HUDOC:",
            "HUDOC:01-145240",
            "HUDOC:001-",
            "HUDOC:001-145240\" OR \"1",
            "HUDOC:001-1234567890123",
            "HUDOC:001-12345678901234567890",
            "HUDOC:001145240",
        ] {
            assert_eq!(
                EuDocId::parse(bad),
                Err(DomainError::InvalidEuId { input: echo(bad) }),
                "devrait échouer : {bad:?}"
            );
        }
        assert!(EuEcli::parse("NOT:EU:C:2020:1").is_err());
        assert!(EuEcli::parse(&format!("ECLI:EU:C:2020:{}", "1".repeat(31))).is_err());
    }

    proptest! {
        #[test]
        fn parsed_ids_never_contain_sparql_or_hudoc_special_chars(
            raw in prop_oneof![
                "\\PC{0,80}",
                "[0-9][0-9]{4}[A-Z][0-9A-Z]{2,8}",
                "ECLI:EU:[CTF]:[0-9]{4}:[A-Z0-9]{1,10}",
                "[0-9]{3}-[0-9]{1,8}",
            ]
        ) {
            if let Ok(id) = EuDocId::parse(&raw) {
                let s = id.canonical();
                let forbidden = ['"', '\'', '\\', '{', '}', ';', '/', ' '];
                let safe = !s.chars().any(|c| forbidden.contains(&c));
                prop_assert!(safe, "unsafe char in {s:?}");
            }
        }
    }
}
