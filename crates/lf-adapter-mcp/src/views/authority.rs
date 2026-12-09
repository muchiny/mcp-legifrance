//! Sous-énumérations `authority` par outil de lecture (`fr_get_*`, ADR-0039, jalon MA).
//!
//! Chaque vue n'expose dans son `outputSchema` que les valeurs de [`SourceAuthority`] qu'elle peut
//! réellement émettre, en ligne (`#[schemars(inline)]`) et sans `null` (`#[schemars(with = …)]`
//! côté champ). Les noms sérialisés (`snake_case`) sont alignés à l'octet sur
//! [`SourceAuthority::as_str`] : un test vérifie la parité pour chaque variante.

use lf_domain::authority::SourceAuthority;
use schemars::JsonSchema;
use serde::Serialize;

// Valeurs d'autorité possibles pour `fr_get_text` (article de code, texte LODA ou convention KALI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum TextAuthorityView {
    CollectiveAgreement,
    Legislation,
    Ordinance,
    Regulation,
}

impl TextAuthorityView {
    /// Convertit une [`SourceAuthority`] du domaine en valeur de schéma de `fr_get_text`.
    pub(crate) fn from_source(authority: SourceAuthority) -> Option<Self> {
        match authority {
            SourceAuthority::CollectiveAgreement => Some(Self::CollectiveAgreement),
            SourceAuthority::Legislation => Some(Self::Legislation),
            SourceAuthority::Ordinance => Some(Self::Ordinance),
            SourceAuthority::Regulation => Some(Self::Regulation),
            _ => None,
        }
    }
}

// Valeurs d'autorité possibles pour `fr_get_act` (texte législatif, ordonnance ou réglementaire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum ActAuthorityView {
    Legislation,
    Ordinance,
    Regulation,
}

impl ActAuthorityView {
    /// Convertit une [`SourceAuthority`] du domaine en valeur de schéma de `fr_get_act`.
    pub(crate) fn from_source(authority: SourceAuthority) -> Option<Self> {
        match authority {
            SourceAuthority::Legislation => Some(Self::Legislation),
            SourceAuthority::Ordinance => Some(Self::Ordinance),
            SourceAuthority::Regulation => Some(Self::Regulation),
            _ => None,
        }
    }
}

// Valeurs d'autorité possibles pour `fr_get_decision` (CONSTIT, JURI, CETAT).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum DecisionAuthorityView {
    ConstitutionalRuling,
    LowerCourt,
    SupremeCourt,
}

impl DecisionAuthorityView {
    /// Convertit une [`SourceAuthority`] du domaine en valeur de schéma de `fr_get_decision`.
    pub(crate) fn from_source(authority: SourceAuthority) -> Option<Self> {
        match authority {
            SourceAuthority::ConstitutionalRuling => Some(Self::ConstitutionalRuling),
            SourceAuthority::LowerCourt => Some(Self::LowerCourt),
            SourceAuthority::SupremeCourt => Some(Self::SupremeCourt),
            _ => None,
        }
    }
}

// Valeurs d'autorité possibles pour `fr_get_judilibre` (Cour de cassation ou juges du fond).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum JudilibreAuthorityView {
    LowerCourt,
    SupremeCourt,
}

impl JudilibreAuthorityView {
    /// Convertit une [`SourceAuthority`] du domaine en valeur de schéma de `fr_get_judilibre`.
    pub(crate) fn from_source(authority: SourceAuthority) -> Option<Self> {
        match authority {
            SourceAuthority::LowerCourt => Some(Self::LowerCourt),
            SourceAuthority::SupremeCourt => Some(Self::SupremeCourt),
            _ => None,
        }
    }
}

// Valeur d'autorité de `fr_get_deliberation` (CNIL, valeur prudente V-273).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum DeliberationAuthorityView {
    RegulatorDecision,
}

// Valeur d'autorité de `fr_get_convention` (convention ou accord collectif de branche).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum ConventionAuthorityView {
    CollectiveAgreement,
}

// Valeur d'autorité de `fr_get_company_agreement` (accord d'entreprise).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum CompanyAgreementAuthorityView {
    CompanyAgreement,
}

// Valeur d'autorité de `fr_get_bofip` (`kind == doctrine` seulement ; omise sur `kind == news`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum BofipAuthorityView {
    TaxDoctrine,
}

impl BofipAuthorityView {
    /// Convertit une [`SourceAuthority`] du domaine en valeur de schéma de `fr_get_bofip`.
    pub(crate) fn from_source(authority: SourceAuthority) -> Option<Self> {
        match authority {
            SourceAuthority::TaxDoctrine => Some(Self::TaxDoctrine),
            _ => None,
        }
    }
}

// Valeur d'autorité de `fr_get_service_public` (fiche ou dossier informatif, non opposable).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum GuidanceAuthorityView {
    PublicGuidance,
}

// Valeurs d'autorité possibles pour `fr_get_eu` (traités UE, droit dérivé, CJUE, CEDH ; ADR-0043).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum EuAuthorityView {
    EuPrimaryLaw,
    EuLegislation,
    EuCaseLaw,
    EchrCaseLaw,
}

impl EuAuthorityView {
    /// Convertit une [`SourceAuthority`] du domaine en valeur de schéma de `fr_get_eu`.
    pub(crate) fn from_source(authority: SourceAuthority) -> Option<Self> {
        match authority {
            SourceAuthority::EuPrimaryLaw => Some(Self::EuPrimaryLaw),
            SourceAuthority::EuLegislation => Some(Self::EuLegislation),
            SourceAuthority::EuCaseLaw => Some(Self::EuCaseLaw),
            SourceAuthority::EchrCaseLaw => Some(Self::EchrCaseLaw),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    const ALL: [SourceAuthority; 15] = [
        SourceAuthority::ConstitutionalRuling,
        SourceAuthority::Legislation,
        SourceAuthority::Regulation,
        SourceAuthority::Ordinance,
        SourceAuthority::SupremeCourt,
        SourceAuthority::LowerCourt,
        SourceAuthority::CollectiveAgreement,
        SourceAuthority::CompanyAgreement,
        SourceAuthority::RegulatorDecision,
        SourceAuthority::TaxDoctrine,
        SourceAuthority::PublicGuidance,
        SourceAuthority::EuPrimaryLaw,
        SourceAuthority::EuLegislation,
        SourceAuthority::EuCaseLaw,
        SourceAuthority::EchrCaseLaw,
    ];

    fn json_str<T: Serialize>(value: T) -> String {
        serde_json::to_value(value).unwrap().as_str().unwrap().to_owned()
    }

    #[test]
    fn every_sub_enum_accepts_its_variants_and_matches_domain_as_str() {
        let mut text_hits = Vec::new();
        let mut act_hits = Vec::new();
        let mut decision_hits = Vec::new();
        let mut judilibre_hits = Vec::new();
        let mut bofip_hits = Vec::new();
        let mut eu_hits = Vec::new();

        for source in ALL {
            if let Some(view) = TextAuthorityView::from_source(source) {
                assert_eq!(json_str(view), source.as_str());
                text_hits.push(source);
            }
            if let Some(view) = ActAuthorityView::from_source(source) {
                assert_eq!(json_str(view), source.as_str());
                act_hits.push(source);
            }
            if let Some(view) = DecisionAuthorityView::from_source(source) {
                assert_eq!(json_str(view), source.as_str());
                decision_hits.push(source);
            }
            if let Some(view) = JudilibreAuthorityView::from_source(source) {
                assert_eq!(json_str(view), source.as_str());
                judilibre_hits.push(source);
            }
            if let Some(view) = BofipAuthorityView::from_source(source) {
                assert_eq!(json_str(view), source.as_str());
                bofip_hits.push(source);
            }
            if let Some(view) = EuAuthorityView::from_source(source) {
                assert_eq!(json_str(view), source.as_str());
                eu_hits.push(source);
            }
        }

        assert_eq!(
            text_hits,
            [
                SourceAuthority::Legislation,
                SourceAuthority::Regulation,
                SourceAuthority::Ordinance,
                SourceAuthority::CollectiveAgreement,
            ]
        );
        assert_eq!(
            act_hits,
            [SourceAuthority::Legislation, SourceAuthority::Regulation, SourceAuthority::Ordinance]
        );
        assert_eq!(
            decision_hits,
            [
                SourceAuthority::ConstitutionalRuling,
                SourceAuthority::SupremeCourt,
                SourceAuthority::LowerCourt,
            ]
        );
        assert_eq!(judilibre_hits, [SourceAuthority::SupremeCourt, SourceAuthority::LowerCourt]);
        assert_eq!(bofip_hits, [SourceAuthority::TaxDoctrine]);
        assert_eq!(
            eu_hits,
            [
                SourceAuthority::EuPrimaryLaw,
                SourceAuthority::EuLegislation,
                SourceAuthority::EuCaseLaw,
                SourceAuthority::EchrCaseLaw,
            ]
        );

        assert_eq!(
            serde_json::to_value(DeliberationAuthorityView::RegulatorDecision).unwrap(),
            json!(SourceAuthority::RegulatorDecision.as_str())
        );
        assert_eq!(
            serde_json::to_value(ConventionAuthorityView::CollectiveAgreement).unwrap(),
            json!(SourceAuthority::CollectiveAgreement.as_str())
        );
        assert_eq!(
            serde_json::to_value(CompanyAgreementAuthorityView::CompanyAgreement).unwrap(),
            json!(SourceAuthority::CompanyAgreement.as_str())
        );
        assert_eq!(
            serde_json::to_value(GuidanceAuthorityView::PublicGuidance).unwrap(),
            json!(SourceAuthority::PublicGuidance.as_str())
        );
    }
}
