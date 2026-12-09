//! Entités du droit européen : résultats de recherche, documents lus, nature et citations
//! (ADR-0043).

use crate::authority::SourceAuthority;
use crate::date::CivilDate;
use crate::text::{LongText, strip_invisible};

use super::id::{CelexId, EuDocId, EuEcli};
use super::language::EuLanguage;
use super::source::EuSource;
use super::url::EuSourceUrl;

/// Longueur maximale d'un titre nettoyé renvoyé par CELLAR ou HUDOC (caractères Unicode).
pub const EU_TITLE_MAX_CHARS: usize = 1_000;
/// Longueur maximale du champ `respondent` HUDOC (caractères Unicode).
pub const EU_RESPONDENT_MAX_CHARS: usize = 120;
/// Longueur maximale d'un article de la Convention dans `articles` (caractères Unicode).
pub const EU_ARTICLE_MAX_CHARS: usize = 80;
/// Nombre maximal d'articles de la Convention retenus par document HUDOC.
pub const EU_MAX_ARTICLES: usize = 50;
/// Longueur maximale du titre incorporé dans une citation CEDH.
pub const EU_CITATION_TITLE_MAX_CHARS: usize = 160;

/// Nature typée d'une ressource européenne, déduite des codes officiels CELLAR ou HUDOC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EuResourceKind {
    /// Traité de l'Union européenne (`TREATY`).
    Treaty,
    /// Règlement UE (`REG`).
    Regulation,
    /// Directive UE (`DIR`).
    Directive,
    /// Décision UE (`DEC`).
    Decision,
    /// Version consolidée d'un acte UE (`CONS_TEXT`).
    ConsolidatedText,
    /// Arrêt de la CJUE / du Tribunal (`JUDG`).
    CjueJudgment,
    /// Ordonnance de la CJUE / du Tribunal (`ORDER`).
    CjueOrder,
    /// Avis ou délibération de la Cour (`OPIN_JUR`, `RULING`).
    CjueOpinion,
    /// Conclusions ou prise de position d'un avocat général (`OPIN_AG`, `VIEW_AG`) : non
    /// contraignantes, `authority` omise par prudence (ADR-0039).
    CjueAdvocateGeneralOpinion,
    /// Arrêt de la CEDH (`HEJUD`, `HFJUD`).
    EchrJudgment,
    /// Décision de la CEDH (`HEDEC`, `HFDEC`).
    EchrDecision,
    /// Avis consultatif de la CEDH (`HEADVISORY`, `HFADVISORY`).
    EchrAdvisoryOpinion,
    /// Autre nature non répertoriée (`authority` omise par prudence).
    Other,
}

impl EuResourceKind {
    /// Déduit la nature depuis une URI `resource-type/*` CELLAR.
    #[must_use]
    pub fn from_cellar_uri(uri: &str) -> Self {
        let code = uri.rsplit('/').next().unwrap_or("");
        match code {
            "TREATY" => Self::Treaty,
            "REG" => Self::Regulation,
            "DIR" => Self::Directive,
            "DEC" => Self::Decision,
            "CONS_TEXT" => Self::ConsolidatedText,
            "JUDG" => Self::CjueJudgment,
            "ORDER" => Self::CjueOrder,
            "OPIN_JUR" | "RULING" => Self::CjueOpinion,
            "OPIN_AG" | "VIEW_AG" => Self::CjueAdvocateGeneralOpinion,
            _ => Self::Other,
        }
    }

    /// Déduit la nature depuis un code `doctype` HUDOC.
    #[must_use]
    pub fn from_hudoc_doctype(code: &str) -> Self {
        match code.trim().to_ascii_uppercase().as_str() {
            "HEJUD" | "HFJUD" => Self::EchrJudgment,
            "HEDEC" | "HFDEC" => Self::EchrDecision,
            "HEADVISORY" | "HFADVISORY" => Self::EchrAdvisoryOpinion,
            _ => Self::Other,
        }
    }

    /// Autorité institutionnelle conservatrice (ADR-0039, ADR-0043) ; `None` sur les conclusions
    /// d'avocat général (`CjueAdvocateGeneralOpinion`) et sur `Other`.
    #[must_use]
    pub const fn authority(self) -> Option<SourceAuthority> {
        match self {
            Self::Treaty => Some(SourceAuthority::EuPrimaryLaw),
            Self::Regulation | Self::Directive | Self::Decision | Self::ConsolidatedText => {
                Some(SourceAuthority::EuLegislation)
            }
            Self::CjueJudgment | Self::CjueOrder | Self::CjueOpinion => {
                Some(SourceAuthority::EuCaseLaw)
            }
            Self::EchrJudgment | Self::EchrDecision | Self::EchrAdvisoryOpinion => {
                Some(SourceAuthority::EchrCaseLaw)
            }
            Self::CjueAdvocateGeneralOpinion | Self::Other => None,
        }
    }

    /// Libellé court en anglais pour les vues MCP (`kind`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Treaty => "treaty",
            Self::Regulation => "regulation",
            Self::Directive => "directive",
            Self::Decision => "decision",
            Self::ConsolidatedText => "consolidated_text",
            Self::CjueJudgment => "cjue_judgment",
            Self::CjueOrder => "cjue_order",
            Self::CjueOpinion => "cjue_opinion",
            Self::CjueAdvocateGeneralOpinion => "cjue_ag_opinion",
            Self::EchrJudgment => "echr_judgment",
            Self::EchrDecision => "echr_decision",
            Self::EchrAdvisoryOpinion => "echr_advisory_opinion",
            Self::Other => "other",
        }
    }

    /// Source correspondante lorsqu'elle est connue avec certitude.
    #[must_use]
    pub const fn source(self) -> Option<EuSource> {
        match self {
            Self::Treaty
            | Self::Regulation
            | Self::Directive
            | Self::Decision
            | Self::ConsolidatedText => Some(EuSource::EurLex),
            Self::CjueJudgment
            | Self::CjueOrder
            | Self::CjueOpinion
            | Self::CjueAdvocateGeneralOpinion => Some(EuSource::Cjue),
            Self::EchrJudgment | Self::EchrDecision | Self::EchrAdvisoryOpinion => {
                Some(EuSource::Cedh)
            }
            Self::Other => None,
        }
    }
}

/// Un résultat de `fr_search_eu` (jamais le texte intégral).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EuSearchHit {
    /// Identifiant canonique à passer à `fr_get_eu` (`CELEX:…`, `ECLI:…` ou `HUDOC:…`).
    pub id: EuDocId,
    /// Source (`eurlex`, `cjue` ou `cedh`).
    pub source: EuSource,
    /// Nature de l'acte ou de la décision.
    pub kind: EuResourceKind,
    /// Titre officiel nettoyé.
    pub title: String,
    /// Date de l'acte ou de la décision, si publiée.
    pub date: Option<CivilDate>,
    /// ECLI européen, si présent.
    pub ecli: Option<EuEcli>,
    /// Langue de ce résultat (`fr` ou `en`).
    pub language: EuLanguage,
    /// Citation juridique prête à l'emploi.
    pub citation: String,
    /// Page publique EUR-Lex ou HUDOC.
    pub source_url: EuSourceUrl,
}

/// Page rendue par `EuropeanLaw::search`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EuSearchPage {
    /// Résultats de la page.
    pub hits: Vec<EuSearchHit>,
    /// Vrai si au moins un résultat suit.
    pub has_more: bool,
    /// Total annoncé par la source (disponible sur HUDOC, absent sur CELLAR SPARQL).
    pub total: Option<u64>,
    /// Note éventuelle (ex. une des deux sources indisponible en mode `source = "all"`).
    pub note: Option<String>,
}

/// Document européen complet rendu par `EuropeanLaw::get`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EuDoc {
    /// Identifiant canonique.
    pub id: EuDocId,
    /// Source (`eurlex`, `cjue` ou `cedh`).
    pub source: EuSource,
    /// Nature typée.
    pub kind: EuResourceKind,
    /// Titre officiel nettoyé.
    pub title: String,
    /// Date de l'acte ou de la décision.
    pub date: Option<CivilDate>,
    /// ECLI européen, si présent.
    pub ecli: Option<EuEcli>,
    /// Numéro CELEX, si présent (EUR-Lex / CJUE).
    pub celex: Option<CelexId>,
    /// Langue effectivement servie.
    pub language: EuLanguage,
    /// Si non `None`, la langue demandée n'existait pas et la source s'est repliée sur `language`.
    pub fallback_from: Option<EuLanguage>,
    /// État défendeur ISO-3 pour la CEDH (ex. `FRA`), si présent.
    pub respondent: Option<String>,
    /// Articles de la Convention cités par HUDOC (ex. `["P1-1", "6"]`).
    pub articles: Vec<String>,
    /// Citation officielle.
    pub citation: String,
    /// Page publique EUR-Lex ou HUDOC.
    pub source_url: EuSourceUrl,
    /// Corps canonique converti par [`LongText::from_html`].
    pub text: LongText,
}

/// Tronque `text` à `max_chars` caractères Unicode en ajoutant `…` si une troncature a lieu.
#[must_use]
pub fn truncate_eu_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('…');
    out
}

/// Nettoie une métadonnée amont (`respondent`, `article`, etc.) : retire les caractères
/// invisibles/de contrôle/bidi, replie les espaces blancs et borne la longueur à `max_chars`.
#[must_use]
pub fn clean_eu_meta(raw: &str, max_chars: usize) -> String {
    let (visible, _) = strip_invisible(raw);
    let collapsed = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_eu_chars(&collapsed, max_chars)
}

/// Nettoie un titre renvoyé par CELLAR ou HUDOC : retire les caractères invisibles, remplace le
/// séparateur `#` de CELLAR par ` — `, replie les espaces blancs et borne à
/// [`EU_TITLE_MAX_CHARS`].
#[must_use]
pub fn clean_eu_title(raw: &str) -> String {
    let (visible, _) = strip_invisible(raw);
    let mut parts = Vec::new();
    for segment in visible.split('#') {
        let collapsed = segment.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            parts.push(collapsed);
        }
    }
    truncate_eu_chars(&parts.join(" — "), EU_TITLE_MAX_CHARS)
}

/// Formate la citation juridique d'un document européen.
#[must_use]
pub fn eu_citation(
    source: EuSource,
    id: &EuDocId,
    title: &str,
    date: Option<CivilDate>,
    ecli: Option<&EuEcli>,
    celex: Option<&CelexId>,
) -> String {
    let date_part = date.map(|d| format!(", {}", d.to_french())).unwrap_or_default();
    match source {
        EuSource::EurLex => {
            let tag = celex.map_or_else(|| id.canonical(), |c| format!("CELEX {c}"));
            format!("EUR-Lex, {tag}{date_part}")
        }
        EuSource::Cjue => match (ecli, celex) {
            (Some(e), Some(c)) => format!("CJUE{date_part}, {e} (CELEX {c})"),
            (Some(e), None) => format!("CJUE{date_part}, {e}"),
            (None, Some(c)) => format!("CJUE{date_part}, CELEX {c}"),
            (None, None) => format!("CJUE{date_part}, {id}"),
        },
        EuSource::Cedh => {
            let ref_part = ecli.map_or_else(|| id.canonical(), |e| e.as_str().to_owned());
            if title.is_empty() {
                format!("CEDH{date_part}, {ref_part}")
            } else {
                let short_title = truncate_eu_chars(title, EU_CITATION_TITLE_MAX_CHARS);
                format!("CEDH, {short_title}{date_part}, {ref_part}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn resource_kinds_map_conservatively_to_authority_and_source() {
        for (uri, kind, auth, src, label) in [
            (
                "http://publications.europa.eu/resource/authority/resource-type/TREATY",
                EuResourceKind::Treaty,
                Some(SourceAuthority::EuPrimaryLaw),
                Some(EuSource::EurLex),
                "treaty",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/REG",
                EuResourceKind::Regulation,
                Some(SourceAuthority::EuLegislation),
                Some(EuSource::EurLex),
                "regulation",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/DIR",
                EuResourceKind::Directive,
                Some(SourceAuthority::EuLegislation),
                Some(EuSource::EurLex),
                "directive",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/DEC",
                EuResourceKind::Decision,
                Some(SourceAuthority::EuLegislation),
                Some(EuSource::EurLex),
                "decision",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/CONS_TEXT",
                EuResourceKind::ConsolidatedText,
                Some(SourceAuthority::EuLegislation),
                Some(EuSource::EurLex),
                "consolidated_text",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/JUDG",
                EuResourceKind::CjueJudgment,
                Some(SourceAuthority::EuCaseLaw),
                Some(EuSource::Cjue),
                "cjue_judgment",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/ORDER",
                EuResourceKind::CjueOrder,
                Some(SourceAuthority::EuCaseLaw),
                Some(EuSource::Cjue),
                "cjue_order",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/OPIN_JUR",
                EuResourceKind::CjueOpinion,
                Some(SourceAuthority::EuCaseLaw),
                Some(EuSource::Cjue),
                "cjue_opinion",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/OPIN_AG",
                EuResourceKind::CjueAdvocateGeneralOpinion,
                None,
                Some(EuSource::Cjue),
                "cjue_ag_opinion",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/VIEW_AG",
                EuResourceKind::CjueAdvocateGeneralOpinion,
                None,
                Some(EuSource::Cjue),
                "cjue_ag_opinion",
            ),
            (
                "http://publications.europa.eu/resource/authority/resource-type/UNKNOWN",
                EuResourceKind::Other,
                None,
                None,
                "other",
            ),
        ] {
            let parsed = EuResourceKind::from_cellar_uri(uri);
            assert_eq!(parsed, kind);
            assert_eq!(parsed.authority(), auth);
            assert_eq!(parsed.source(), src);
            assert_eq!(parsed.as_str(), label);
        }
    }

    #[test]
    fn hudoc_resource_kinds_map_conservatively_to_authority_and_source() {
        for (code, kind, auth, src, label) in [
            (
                "HFJUD",
                EuResourceKind::EchrJudgment,
                Some(SourceAuthority::EchrCaseLaw),
                Some(EuSource::Cedh),
                "echr_judgment",
            ),
            (
                "HEDEC",
                EuResourceKind::EchrDecision,
                Some(SourceAuthority::EchrCaseLaw),
                Some(EuSource::Cedh),
                "echr_decision",
            ),
            (
                "HEADVISORY",
                EuResourceKind::EchrAdvisoryOpinion,
                Some(SourceAuthority::EchrCaseLaw),
                Some(EuSource::Cedh),
                "echr_advisory_opinion",
            ),
            ("PR", EuResourceKind::Other, None, None, "other"),
        ] {
            let parsed = EuResourceKind::from_hudoc_doctype(code);
            assert_eq!(parsed, kind);
            assert_eq!(parsed.authority(), auth);
            assert_eq!(parsed.source(), src);
            assert_eq!(parsed.as_str(), label);
        }
    }

    #[test]
    fn clean_eu_title_and_meta_strip_invisible_and_bound_length() {
        let raw = "Arrêt de la Cour du 26\u{00a0}février 2015.#Ministre c. de Ruyter\u{200b}##";
        assert_eq!(
            clean_eu_title(raw),
            "Arrêt de la Cour du 26 février 2015. — Ministre c. de Ruyter"
        );
        let huge = "é".repeat(EU_TITLE_MAX_CHARS + 50);
        let bounded = clean_eu_title(&huge);
        assert_eq!(bounded.chars().count(), EU_TITLE_MAX_CHARS);
        assert!(bounded.ends_with('…'));

        assert_eq!(clean_eu_meta("  \u{202e}FRA\u{0007}\n  ", EU_RESPONDENT_MAX_CHARS), "FRA");
        assert_eq!(clean_eu_meta("abcdef", 4), "abc…");
        assert_eq!(clean_eu_meta("ab cd ef", 4), "ab…");
    }

    #[test]
    fn eu_citations_format_all_sources_and_optional_parts() {
        let d = CivilDate::new(2016, 4, 27);
        let celex = CelexId::parse("32016R0679").unwrap();
        let id_celex = EuDocId::Celex(celex.clone());
        assert_eq!(
            eu_citation(EuSource::EurLex, &id_celex, "RGPD", d, None, Some(&celex)),
            "EUR-Lex, CELEX 32016R0679, 27 avril 2016"
        );
        assert_eq!(
            eu_citation(EuSource::EurLex, &id_celex, "RGPD", None, None, None),
            "EUR-Lex, CELEX:32016R0679"
        );

        let cjue_ecli = EuEcli::parse("ECLI:EU:C:2020:559").unwrap();
        let cjue_celex = CelexId::parse("62018CJ0311").unwrap();
        let cjue_id = EuDocId::Ecli(cjue_ecli.clone());
        let d2 = CivilDate::new(2020, 7, 16);
        assert_eq!(
            eu_citation(
                EuSource::Cjue,
                &cjue_id,
                "Schrems",
                d2,
                Some(&cjue_ecli),
                Some(&cjue_celex)
            ),
            "CJUE, 16 juillet 2020, ECLI:EU:C:2020:559 (CELEX 62018CJ0311)"
        );
        assert_eq!(
            eu_citation(EuSource::Cjue, &cjue_id, "Schrems", d2, Some(&cjue_ecli), None),
            "CJUE, 16 juillet 2020, ECLI:EU:C:2020:559"
        );
        assert_eq!(
            eu_citation(EuSource::Cjue, &cjue_id, "Schrems", d2, None, Some(&cjue_celex)),
            "CJUE, 16 juillet 2020, CELEX 62018CJ0311"
        );
        assert_eq!(
            eu_citation(EuSource::Cjue, &cjue_id, "Schrems", None, None, None),
            "CJUE, ECLI:EU:C:2020:559"
        );

        let echr_ecli = EuEcli::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap();
        let hudoc_id = EuDocId::parse("HUDOC:001-145240").unwrap();
        let d3 = CivilDate::new(2014, 7, 1);
        assert_eq!(
            eu_citation(
                EuSource::Cedh,
                &hudoc_id,
                "AFFAIRE S.A.S. c. FRANCE",
                d3,
                Some(&echr_ecli),
                None,
            ),
            "CEDH, AFFAIRE S.A.S. c. FRANCE, 1er juillet 2014, ECLI:CE:ECHR:2014:0701JUD004383511"
        );
        assert_eq!(
            eu_citation(EuSource::Cedh, &hudoc_id, "", None, None, None),
            "CEDH, HUDOC:001-145240"
        );
        let long_case = "A".repeat(300);
        let long_cit = eu_citation(EuSource::Cedh, &hudoc_id, &long_case, None, None, None);
        assert!(long_cit.contains('…'));
        assert!(long_cit.chars().count() < 200);
    }
}
