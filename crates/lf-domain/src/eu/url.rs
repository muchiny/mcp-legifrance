//! Adresses publiques et chemins CELLAR validés du droit européen (ADR-0043).
//!
//! - [`EuSourceUrl`] : adresse publique cliquable (`eur-lex.europa.eu` ou `hudoc.echr.coe.int`),
//!   toujours construite à partir d'un identifiant déjà validé — jamais copiée d'un tiers.
//! - [`CellarItemPath`] : chemin relatif d'un item XHTML/HTML CELLAR validé avant son assemblage
//!   sur l'origine HTTPS fixée `https://publications.europa.eu/resource/cellar/` (zéro SSRF,
//!   zéro `http://`, zéro traversée `..`).

use std::fmt;

use super::id::{CelexId, EuEcli, HudocId};
use super::language::EuLanguage;

/// Préfixe RDF HTTP retourné par CELLAR dans les résultats SPARQL.
const CELLAR_RDF_HTTP_PREFIX: &str = "http://publications.europa.eu/resource/cellar/";
/// Préfixe HTTPS équivalent de CELLAR.
const CELLAR_RDF_HTTPS_PREFIX: &str = "https://publications.europa.eu/resource/cellar/";
/// Longueur d'un UUID canonique (`xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`).
const UUID_LEN: usize = 36;
/// Longueur maximale d'un chemin relatif d'item CELLAR.
const CELLAR_PATH_MAX_BYTES: usize = 120;

/// Adresse publique cliquable d'un document EUR-Lex, CJUE ou CEDH (`source_url`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EuSourceUrl(String);

impl EuSourceUrl {
    /// Page EUR-Lex officielle d'un numéro CELEX dans `language`.
    #[must_use]
    pub fn for_celex(celex: &CelexId, language: EuLanguage) -> Self {
        Self(format!(
            "https://eur-lex.europa.eu/legal-content/{}/TXT/?uri=CELEX:{celex}",
            language.eurlex_path_code()
        ))
    }

    /// Page EUR-Lex officielle d'un ECLI de la CJUE dans `language`.
    #[must_use]
    pub fn for_cjue_ecli(ecli: &EuEcli, language: EuLanguage) -> Self {
        Self(format!(
            "https://eur-lex.europa.eu/legal-content/{}/TXT/?uri=ecli:{ecli}",
            language.eurlex_path_code()
        ))
    }

    /// Page HUDOC officielle d'un document CEDH (`itemid`) dans `language`.
    #[must_use]
    pub fn for_hudoc(id: &HudocId, language: EuLanguage) -> Self {
        Self(format!("https://hudoc.echr.coe.int/{}?i={id}", language.hudoc_url_lang()))
    }

    /// L'adresse HTTPS.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EuSourceUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Chemin relatif sûr d'un item CELLAR (`<uuid>.<expr>.<manif>/DOC_1`), extrait d'une URI RDF
/// retournée par `publications.europa.eu/webapi/rdf/sparql`.
///
/// L'adapter ne télécharge jamais directement l'URI HTTP renvoyée par SPARQL : il extrait ce
/// chemin validé et le joint sur son origine HTTPS fixée (`https://publications.europa.eu/resource/cellar/`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CellarItemPath(String);

impl CellarItemPath {
    /// Valide une URI d'item CELLAR (`http://` ou `https://` sous `publications.europa.eu/resource/cellar/`).
    ///
    /// Exige un UUID canonique en tête (`8-4-4-4-12` hexadécimal ASCII), suivi uniquement de
    /// `[A-Za-z0-9._/-]`, sans segment vide (`//`), sans `.` ni `..`, et au plus 120 octets.
    #[must_use]
    pub fn parse_rdf_uri(raw: &str) -> Option<Self> {
        let path = raw
            .strip_prefix(CELLAR_RDF_HTTPS_PREFIX)
            .or_else(|| raw.strip_prefix(CELLAR_RDF_HTTP_PREFIX))?;
        if !(UUID_LEN..=CELLAR_PATH_MAX_BYTES).contains(&path.len()) {
            return None;
        }
        let allowed = path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'));
        if !allowed || !is_uuid_prefix(path.as_bytes()) {
            return None;
        }
        if path.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
            return None;
        }
        Some(Self(path.to_owned()))
    }

    /// Le chemin relatif validé (`3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0009.03/DOC_1`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Vrai si les [`UUID_LEN`] premiers octets ont la forme exacte d'un UUID hexadécimal ASCII
/// `8-4-4-4-12`.
fn is_uuid_prefix(bytes: &[u8]) -> bool {
    bytes.iter().take(UUID_LEN).enumerate().all(|(idx, &byte)| match idx {
        8 | 13 | 18 | 23 => byte == b'-',
        _ => byte.is_ascii_hexdigit(),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn builds_canonical_public_urls() {
        let celex = CelexId::parse("32016R0679").unwrap();
        assert_eq!(
            EuSourceUrl::for_celex(&celex, EuLanguage::Fr).to_string(),
            "https://eur-lex.europa.eu/legal-content/FR/TXT/?uri=CELEX:32016R0679"
        );
        let ecli = EuEcli::parse("ECLI:EU:C:2020:559").unwrap();
        assert_eq!(
            EuSourceUrl::for_cjue_ecli(&ecli, EuLanguage::En).as_str(),
            "https://eur-lex.europa.eu/legal-content/EN/TXT/?uri=ecli:ECLI:EU:C:2020:559"
        );
        let hudoc = HudocId::parse("001-145240").unwrap();
        assert_eq!(
            EuSourceUrl::for_hudoc(&hudoc, EuLanguage::Fr).as_str(),
            "https://hudoc.echr.coe.int/fre?i=001-145240"
        );
    }

    #[test]
    fn cellar_item_path_accepts_real_uris_and_blocks_ssrf_and_traversal() {
        let valid = "http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0009.03/DOC_1";
        assert_eq!(
            CellarItemPath::parse_rdf_uri(valid).unwrap().as_str(),
            "3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0009.03/DOC_1"
        );
        let valid_https = "https://publications.europa.eu/resource/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1";
        assert_eq!(
            CellarItemPath::parse_rdf_uri(valid_https).unwrap().as_str(),
            "036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1"
        );

        for bad in [
            "https://evil.example/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0009.03/DOC_1",
            "http://publications.europa.eu/resource/celex/32016R0679",
            "http://publications.europa.eu/resource/cellar/short",
            "http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1/../etc/passwd",
            "http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1/./DOC_1",
            "http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1//DOC_1",
            "http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1/",
            "http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1?x=1",
            "http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1%2e%2e",
            "http://publications.europa.eu/resource/cellar/zzzzzzzz-11bd-11e6-ba9a-01aa75ed71a1/DOC_1",
            "http://publications.europa.eu/resource/cellar/3e485e15X11bd-11e6-ba9a-01aa75ed71a1/DOC_1",
            &format!(
                "http://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1/{}",
                "a".repeat(100)
            ),
        ] {
            assert_eq!(CellarItemPath::parse_rdf_uri(bad), None, "{bad}");
        }
    }
}
