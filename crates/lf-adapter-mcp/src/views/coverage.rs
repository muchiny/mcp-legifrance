//! Vue de sortie de `fr_coverage` (05 §5.8) : ce que le serveur couvre, son environnement et l'état
//! de sa configuration.
//!
//! Le domaine calcule le statut, les familles (une par fond servi) et les lacunes (catalogue
//! FR-001 à FR-009, puis FR-101 à FR-111) ; la vue y ajoute ce qui est de présentation : le libellé
//! et les outils de chaque famille (le domaine ne nomme aucun outil), les outils transverses selon
//! la surface annoncée, la source, l'attribution des données et la date de consultation (Q15).
//! Elle écarte aussi les lacunes de Service-Public (FR-108, FR-109) et de Judilibre (FR-110,
//! FR-111) hors de la v0.3, la seule surface qui sert leurs outils, et n'y substitue qu'à la v0.3
//! la FR-005 qui renvoie à `fr_search_judilibre` ainsi que la FR-009 qui cite l'exclusion des
//! juridictions financières (`JUFI`) : les réponses v0.1 et v0.2 restent celles d'avant les jalons
//! MS, MJ et MF.
//! Pas de commentaire de doc sur les champs : le schéma de sortie n'en porte aucun.

use lf_application::{
    audited::AuditMode, output::coverage::CoverageOutput, ports::PisteEnvironment, tools::ToolName,
};
use lf_domain::{
    contract::ELI_NOTE,
    coverage::{
        CoverageFamily, CoverageGap, CoverageStatus, DOCTRINE_FAMILY, EU_LAW_FAMILY,
        GUIDANCE_FAMILY, JUDILIBRE_FAMILY, fr007_jorf_not_served, fr009_excluding_jufi,
        judilibre_fr005,
    },
    fond::Fond,
};
use schemars::JsonSchema;
use serde::Serialize;

use crate::text::{SURFACE, Surface};

/// `source` : d'où viennent les données (05 §5.8).
pub(crate) const SOURCE: &str = "Légifrance (DILA), through the official PISTE API.";

/// `source` quand les textes viennent de l'index local DILA : un instantané des dumps LEGI, non
/// l'API PISTE interrogée en direct (V4-02).
pub(crate) const SNAPSHOT_SOURCE: &str =
    "Légifrance (DILA), from a local snapshot of the LEGI dumps; not queried live.";

/// `attribution` : mention exacte de la Licence Ouverte (00 §12, Q15).
pub(crate) const ATTRIBUTION: &str = "Source : Légifrance / DILA — Licence Ouverte 2.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub(crate) enum StatusView {
    Ok,
    Degraded,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub(crate) enum EnvironmentView {
    Sandbox,
    Production,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[schemars(inline)]
pub(crate) enum AuditModeView {
    Strict,
    BestEffort,
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(inline)]
pub(crate) struct ConfigurationView {
    pub(crate) credentials_configured: bool,
    pub(crate) audit_mode: AuditModeView,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) problems: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(inline)]
pub(crate) struct FamilyView {
    pub(crate) fond: String,
    pub(crate) label: String,
    pub(crate) tools: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(inline)]
pub(crate) struct GapView {
    pub(crate) id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) fond: Option<String>,
    pub(crate) missing: String,
    pub(crate) fallback: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CoverageView {
    pub(crate) status: StatusView,
    pub(crate) environment: EnvironmentView,
    pub(crate) configuration: ConfigurationView,
    pub(crate) source: String,
    pub(crate) attribution: String,
    #[schemars(extend("format" = "date"))]
    pub(crate) consulted_on: String,
    pub(crate) as_of_note: String,
    pub(crate) eli_note: String,
    pub(crate) general_tools: Vec<String>,
    pub(crate) families: Vec<FamilyView>,
    pub(crate) gaps: Vec<GapView>,
}

/// Libellé d'une famille (le fond, côté lecteur).
const fn label(fond: Fond) -> &'static str {
    match fond {
        Fond::Loda => "Laws, ordinances and decrees (consolidated)",
        Fond::Code => "Legal codes (consolidated)",
        Fond::Juri => "Judicial case law (Cour de cassation, courts of appeal; selection)",
        Fond::Constit => "Conseil constitutionnel decisions",
        Fond::Cetat => "Conseil d'État, administrative courts of appeal and tribunals (selection)",
        Fond::Cnil => "CNIL deliberations",
        Fond::Kali => "Collective agreements (conventions collectives)",
        Fond::Acco => "Company agreements (metadata only)",
        Fond::Jorf => "Journal officiel (initial publications, not consolidated)",
    }
}

/// Outils de lecture d'un fond selon la surface annoncée : `fr_get_related` s'ajoute aux fonds
/// LODA, CODE, JURI, CONSTIT et CETAT, et `fr_diff_article` à LODA et CODE, en v0.3 (05 §5.8).
fn tools_of(fond: Fond, surface: Surface) -> Vec<&'static str> {
    let mut tools = match fond {
        Fond::Loda | Fond::Code => vec![ToolName::FR_GET_ACT, ToolName::FR_GET_TEXT],
        Fond::Juri | Fond::Constit | Fond::Cetat => vec![ToolName::FR_GET_DECISION],
        Fond::Cnil => vec![ToolName::FR_GET_DELIBERATION],
        Fond::Kali => vec![ToolName::FR_GET_CONVENTION, ToolName::FR_GET_TEXT],
        Fond::Acco => vec![ToolName::FR_GET_COMPANY_AGREEMENT],
        Fond::Jorf => vec![ToolName::FR_GET_ACT],
    };
    if surface == Surface::V03 {
        if matches!(fond, Fond::Loda | Fond::Code | Fond::Juri | Fond::Constit | Fond::Cetat) {
            tools.push(ToolName::FR_GET_RELATED);
        }
        if matches!(fond, Fond::Loda | Fond::Code) {
            tools.push(ToolName::FR_DIFF_ARTICLE);
        }
    }
    tools.into_iter().map(ToolName::as_str).collect()
}

/// Outils transverses selon la surface : `fr_search` et `fr_coverage`, plus la vérification et la
/// résolution de citations en v0.2, plus la recherche multi-fonds et le calcul de délais en v0.3.
fn general_tools(surface: Surface) -> Vec<&'static str> {
    let mut tools = vec![ToolName::FR_SEARCH, ToolName::FR_COVERAGE];
    if surface != Surface::V01 {
        tools.extend([ToolName::FR_RESOLVE, ToolName::FR_VERIFY_CITATIONS]);
    }
    if surface == Surface::V03 {
        tools.extend([ToolName::FR_SEARCH_ALL, ToolName::FR_COMPUTE_DEADLINE]);
    }
    tools.into_iter().map(ToolName::as_str).collect()
}

const fn status_view(status: CoverageStatus) -> StatusView {
    match status {
        CoverageStatus::Ok => StatusView::Ok,
        CoverageStatus::Degraded => StatusView::Degraded,
        CoverageStatus::Failed => StatusView::Failed,
    }
}

const fn environment_view(environment: PisteEnvironment) -> EnvironmentView {
    match environment {
        PisteEnvironment::Sandbox => EnvironmentView::Sandbox,
        PisteEnvironment::Production => EnvironmentView::Production,
    }
}

const fn audit_mode_view(mode: AuditMode) -> AuditModeView {
    match mode {
        AuditMode::Strict => AuditModeView::Strict,
        AuditMode::BestEffort => AuditModeView::BestEffort,
    }
}

/// Famille rendue : le domaine nomme le fond (`CoverageFamily::name`), la vue y rattache le
/// libellé et les outils. Un nom qui ne désigne aucun fond (impossible depuis `coverage()`) est
/// écarté, ainsi que `JORF` hors de la surface v0.3 (G1 bis).
fn family_view(family: &CoverageFamily, surface: Surface) -> Option<FamilyView> {
    let fond = Fond::parse(&family.name).ok()?;
    if surface != Surface::V03 && fond == Fond::Jorf {
        return None;
    }
    Some(FamilyView {
        fond: fond.name().to_owned(),
        label: label(fond).to_owned(),
        tools: tools_of(fond, surface).into_iter().map(str::to_owned).collect(),
    })
}

/// Libellé de la famille du BOFiP : les sources et leur licence (ADR-0029, ADR-0042).
const DOCTRINE_LABEL: &str = "Tax doctrine: BOFiP-Impôts (DGFiP open data; bofip.impots.gouv.fr for past versions, Licence Ouverte 2.0)";

/// Famille du BOFiP, qui n'est pas un fond de Légifrance : le domaine ne la liste pas, la vue la
/// rend à la surface qui enregistre ses deux outils, que la source soit active ou coupée (D-34 :
/// tout outil enregistré figure dans une famille). L'état de la source se lit dans les lacunes
/// (FR-106, FR-107).
fn doctrine_family() -> FamilyView {
    FamilyView {
        fond: DOCTRINE_FAMILY.to_owned(),
        label: DOCTRINE_LABEL.to_owned(),
        tools: [ToolName::FR_SEARCH_BOFIP, ToolName::FR_GET_BOFIP]
            .map(|tool| tool.as_str().to_owned())
            .into(),
    }
}

/// Libellé de la famille de Service-Public : les deux sites et la licence (ADR-0033, décision 12).
const GUIDANCE_LABEL: &str = "Practical sheets: Service-Public.gouv.fr and \
     Entreprendre.Service-Public.gouv.fr (DILA, Licence Ouverte 2.0), today's version only";

/// Famille de Service-Public, rendue comme celle du BOFiP : à la surface qui enregistre ses deux
/// outils, que la source soit active ou coupée ; l'état de la source se lit dans les lacunes
/// (FR-108, FR-109).
fn guidance_family() -> FamilyView {
    FamilyView {
        fond: GUIDANCE_FAMILY.to_owned(),
        label: GUIDANCE_LABEL.to_owned(),
        tools: [ToolName::FR_SEARCH_SERVICE_PUBLIC, ToolName::FR_GET_SERVICE_PUBLIC]
            .map(|tool| tool.as_str().to_owned())
            .into(),
    }
}

/// Libellé de la famille de Judilibre : la source et les juridictions qu'elle sert (05 §5.8).
const JUDILIBRE_LABEL: &str = "Court decisions: Judilibre, open data of the Cour de cassation \
     (Cour de cassation, courts of appeal, judicial and commercial courts, labour courts)";

/// Famille de Judilibre, rendue comme celles du BOFiP et de Service-Public : à la surface qui
/// enregistre ses deux outils, que la source soit active ou coupée, après `SERVICE_PUBLIC` ;
/// l'état de la source se lit dans les lacunes (FR-110, FR-111).
fn judilibre_family() -> FamilyView {
    FamilyView {
        fond: JUDILIBRE_FAMILY.to_owned(),
        label: JUDILIBRE_LABEL.to_owned(),
        tools: [ToolName::FR_SEARCH_JUDILIBRE, ToolName::FR_GET_JUDILIBRE]
            .map(|tool| tool.as_str().to_owned())
            .into(),
    }
}

/// Libellé de la famille du droit européen : CELLAR (Décision 2011/833/UE) et HUDOC (© ECHR-CEDH,
/// réutilisation gratuite non commerciale uniquement) (ADR-0043).
const EU_LAW_LABEL: &str = "European law: EUR-Lex and CJEU (CELLAR, Decision 2011/833/EU) and \
     ECHR case law (HUDOC, © ECHR-CEDH, non-commercial free reuse only), no PISTE account";

/// Famille du droit européen, rendue à la surface v0.3 seule, après `JUDILIBRE`, que la source
/// soit active ou coupée (D-34) ; l'état se lit dans les lacunes (FR-112, FR-113).
fn eu_law_family() -> FamilyView {
    FamilyView {
        fond: EU_LAW_FAMILY.to_owned(),
        label: EU_LAW_LABEL.to_owned(),
        tools: [ToolName::FR_SEARCH_EU, ToolName::FR_GET_EU]
            .map(|tool| tool.as_str().to_owned())
            .into(),
    }
}

/// Nom de famille d'une lacune : un fond de Légifrance, ou la famille du BOFiP, de Service-Public,
/// de Judilibre ou du droit européen ; `None` pour une lacune qui ne désigne aucune famille.
fn gap_family(family: &str) -> Option<String> {
    if [DOCTRINE_FAMILY, GUIDANCE_FAMILY, JUDILIBRE_FAMILY, EU_LAW_FAMILY].contains(&family) {
        return Some(family.to_owned());
    }
    Fond::parse(family).ok().map(|fond| fond.name().to_owned())
}

/// Vrai si la lacune est rendue à `surface` : celles de Service-Public, de Judilibre et du droit
/// européen ne le sont qu'à la v0.3 (05 §5.8, G1 bis), les autres toujours.
fn gap_shown(gap: &CoverageGap, surface: Surface) -> bool {
    surface == Surface::V03
        || (gap.family != GUIDANCE_FAMILY
            && gap.family != JUDILIBRE_FAMILY
            && gap.family != EU_LAW_FAMILY)
}

/// Lacune rendue : `fond` n'est présent que si la lacune désigne une famille. À la v0.3, FR-005
/// est remplacée par [`judilibre_fr005`] et FR-009 par [`fr009_excluding_jufi`].
fn gap_view(gap: &CoverageGap, surface: Surface) -> GapView {
    let replaced;
    let gap = match (surface, gap.id.as_str()) {
        (Surface::V03, "FR-005") => {
            replaced = judilibre_fr005();
            &replaced
        }
        (Surface::V03, "FR-009") => {
            replaced = fr009_excluding_jufi();
            &replaced
        }
        _ => gap,
    };
    GapView {
        id: gap.id.clone(),
        fond: gap_family(&gap.family),
        missing: gap.missing.clone(),
        fallback: gap.fallback.clone(),
    }
}

/// Les lacunes d'une surface : sur v0.1 et v0.2, `FR-007` (JORF non servi) reste insérée après
/// `FR-006` si le domaine l'a levée (G1 bis).
fn gaps_for_surface(gaps: &[CoverageGap], surface: Surface) -> Vec<GapView> {
    let need_fr007 = surface != Surface::V03 && !gaps.iter().any(|gap| gap.id == "FR-007");
    let mut out = Vec::with_capacity(gaps.len().saturating_add(usize::from(need_fr007)));
    for gap in gaps {
        if !gap_shown(gap, surface) {
            continue;
        }
        out.push(gap_view(gap, surface));
        if need_fr007 && gap.id == "FR-006" {
            out.push(gap_view(&fr007_jorf_not_served(), surface));
        }
    }
    out
}

impl CoverageView {
    /// La vue de `output` pour la surface `surface` (v0.1, v0.2 ou v0.3).
    pub(crate) fn new(output: CoverageOutput, surface: Surface) -> Self {
        let CoverageOutput { coverage, environment, configuration, consulted_on } = output;
        let source = if configuration.local_snapshot { SNAPSHOT_SOURCE } else { SOURCE };
        Self {
            status: status_view(coverage.status()),
            environment: environment_view(environment),
            configuration: ConfigurationView {
                credentials_configured: configuration.credentials_configured,
                audit_mode: audit_mode_view(configuration.audit_mode),
                problems: configuration.problems,
            },
            source: source.to_owned(),
            attribution: ATTRIBUTION.to_owned(),
            consulted_on: consulted_on.to_string(),
            as_of_note: coverage.as_of_note().to_owned(),
            eli_note: ELI_NOTE.to_owned(),
            general_tools: general_tools(surface).into_iter().map(str::to_owned).collect(),
            families: coverage
                .families()
                .iter()
                .filter_map(|family| family_view(family, surface))
                .chain((surface == Surface::V03).then(doctrine_family))
                .chain((surface == Surface::V03).then(guidance_family))
                .chain((surface == Surface::V03).then(judilibre_family))
                .chain((surface == Surface::V03).then(eu_law_family))
                .collect(),
            gaps: gaps_for_surface(coverage.known_gaps(), surface),
        }
    }
}

impl From<CoverageOutput> for CoverageView {
    fn from(output: CoverageOutput) -> Self {
        Self::new(output, SURFACE)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use lf_application::output::coverage::CoverageConfiguration;
    use lf_domain::{
        coverage::{
            ConfigFacts, Coverage, DoctrineSource, EuLawSource, GuidanceSource, JudilibreSource,
            coverage,
        },
        date::CivilDate,
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::schema::output_schema;

    /// Sortie de l'application pour un environnement et une configuration.
    fn output(
        environment: PisteEnvironment,
        credentials_configured: bool,
        custom_host: bool,
        problems: &[&str],
    ) -> CoverageOutput {
        let facts = ConfigFacts {
            credentials_configured,
            custom_host,
            has_problems: !problems.is_empty(),
            local_snapshot: false,
            // Le serveur sert les outils du BOFiP et de Service-Public, sources actives : le
            // défaut du binaire.
            doctrine: DoctrineSource::Active,
            guidance: GuidanceSource::Active,
            judilibre: JudilibreSource::NotServed,
            eu_law: EuLawSource::NotServed,
        };
        CoverageOutput {
            coverage: coverage(environment, &facts, &Fond::ALL),
            environment,
            configuration: CoverageConfiguration {
                credentials_configured,
                audit_mode: AuditMode::Strict,
                problems: problems.iter().map(|problem| (*problem).to_owned()).collect(),
                local_snapshot: false,
            },
            consulted_on: CivilDate::new(2026, 10, 15).unwrap(),
        }
    }

    fn sandbox_view(surface: Surface) -> Value {
        serde_json::to_value(CoverageView::new(
            output(PisteEnvironment::Sandbox, true, false, &[]),
            surface,
        ))
        .unwrap()
    }

    fn strings(value: &Value) -> Vec<&str> {
        value.as_array().unwrap().iter().map(|item| item.as_str().unwrap()).collect()
    }

    /// Tous les outils nommés par la vue : transverses et par famille.
    fn named_tools(view: &Value) -> BTreeSet<&str> {
        let mut names: BTreeSet<&str> = strings(&view["general_tools"]).into_iter().collect();
        for family in view["families"].as_array().unwrap() {
            names.extend(strings(&family["tools"]));
        }
        names
    }

    #[test]
    fn coverage_v01_sandbox() {
        // Règle S : les snapshots vivent dans `src/snapshots/`, pas dans `src/views/snapshots/`.
        insta::with_settings!({snapshot_path => "../snapshots"}, {
            insta::assert_json_snapshot!(sandbox_view(Surface::V01));
        });
    }

    #[test]
    fn the_v01_sandbox_response_stays_near_its_target() {
        // Cible de 05 §6.5 : 3 389 caractères de JSON compact, plus 10 % de marge.
        let size = serde_json::to_string(&sandbox_view(Surface::V01)).unwrap().chars().count();
        assert!(size <= 3_389 * 11 / 10, "{size} caractères");
    }

    #[test]
    fn coverage_attribution_and_consultation_date() {
        let view = sandbox_view(Surface::V01);
        assert_eq!(view["attribution"], "Source : Légifrance / DILA — Licence Ouverte 2.0");
        assert_eq!(view["source"], "Légifrance (DILA), through the official PISTE API.");
        // La date est celle de la sortie, au format `AAAA-MM-JJ`.
        assert_eq!(view["consulted_on"], "2026-10-15");
        let schema = Value::Object(output_schema::<CoverageView>().as_ref().clone());
        assert_eq!(schema["properties"]["consulted_on"]["format"], "date");
    }

    /// V4-02 : depuis l'index local DILA, la vue ne dit plus « through the official PISTE API » ni
    /// « queried live » ; la lacune FR-105 est rendue et le statut est dégradé.
    #[test]
    fn a_local_snapshot_is_not_presented_as_a_live_piste_source() {
        let mut out = output(PisteEnvironment::Production, true, false, &[]);
        let facts = ConfigFacts {
            credentials_configured: true,
            custom_host: false,
            has_problems: false,
            local_snapshot: true,
            // Un instantané local coupe les sources du BOFiP et de Service-Public, sauf
            // `LF_BOFIP=on`, `LF_SERVICE_PUBLIC=on` et `LF_JUDILIBRE=on`.
            doctrine: DoctrineSource::Off,
            guidance: GuidanceSource::Off,
            judilibre: JudilibreSource::Off,
            eu_law: EuLawSource::Off,
        };
        out.coverage = coverage(PisteEnvironment::Production, &facts, &[Fond::Loda, Fond::Code]);
        out.configuration.local_snapshot = true;
        let view = serde_json::to_value(CoverageView::from(out)).unwrap();
        assert_eq!(
            view["source"],
            "Légifrance (DILA), from a local snapshot of the LEGI dumps; not queried live."
        );
        assert_eq!(view["status"], "degraded");
        assert!(
            view["as_of_note"].as_str().unwrap().starts_with("Data comes from a local snapshot")
        );
        let ids: Vec<&str> = view["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|gap| gap["id"].as_str().unwrap())
            .collect();
        // La lacune de l'instantané, puis celles du BOFiP, de Service-Public, de Judilibre et du
        // droit européen, coupés d'office par l'instantané.
        assert_eq!(ids[ids.len() - 5..], ["FR-105", "FR-107", "FR-109", "FR-111", "FR-113"]);
        assert_eq!(ids.iter().filter(|id| **id == "FR-007").count(), 1);
        // Sur v0.1, FR-007 déjà présente dans le domaine n'est pas dupliquée.
        let legacy_snap = serde_json::to_value(CoverageView::new(
            CoverageOutput {
                coverage: coverage(PisteEnvironment::Production, &facts, &[Fond::Loda, Fond::Code]),
                environment: PisteEnvironment::Production,
                configuration: CoverageConfiguration {
                    credentials_configured: true,
                    audit_mode: AuditMode::Strict,
                    problems: Vec::new(),
                    local_snapshot: true,
                },
                consulted_on: CivilDate::new(2026, 10, 15).unwrap(),
            },
            Surface::V01,
        ))
        .unwrap();
        let legacy_fr007 = legacy_snap["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|gap| gap["id"] == "FR-007")
            .count();
        assert_eq!(legacy_fr007, 1);
        let fonds: Vec<&str> = view["families"]
            .as_array()
            .unwrap()
            .iter()
            .map(|family| family["fond"].as_str().unwrap())
            .collect();
        // Les familles du BOFiP, de Service-Public, de Judilibre et du droit européen suivent leurs
        // outils, enregistrés même quand la source est coupée (ce que fait un instantané local).
        assert_eq!(fonds, ["LODA", "CODE", "BOFIP", "SERVICE_PUBLIC", "JUDILIBRE", "EU_LAW"]);
        // Le schéma de sortie n'a pas changé : le drapeau n'est pas un champ de la vue.
        assert!(view["configuration"].get("local_snapshot").is_none());
    }

    #[test]
    fn the_notes_are_the_documented_texts() {
        let view = sandbox_view(Surface::V01);
        assert_eq!(view["eli_note"], ELI_NOTE);
        assert!(view["eli_note"].as_str().unwrap().contains("never build an /eli/ path"));
        assert!(view["as_of_note"].as_str().unwrap().starts_with("Data is queried live"));
    }

    #[test]
    fn the_status_environment_and_configuration_are_rendered() {
        let view = sandbox_view(Surface::V01);
        assert_eq!(view["status"], "ok");
        assert_eq!(view["environment"], "sandbox");
        assert_eq!(
            view["configuration"],
            json!({"credentials_configured": true, "audit_mode": "strict"})
        );
        let degraded = serde_json::to_value(CoverageView::from(output(
            PisteEnvironment::Production,
            false,
            false,
            &["LF_PISTE_ENV is invalid"],
        )))
        .unwrap();
        assert_eq!(degraded["status"], "degraded");
        assert_eq!(degraded["environment"], "production");
        assert_eq!(
            degraded["configuration"],
            json!({
                "credentials_configured": false,
                "audit_mode": "strict",
                "problems": ["LF_PISTE_ENV is invalid"]
            })
        );
    }

    #[test]
    fn the_best_effort_mode_is_written_with_a_dash() {
        let mut best_effort = output(PisteEnvironment::Production, true, false, &[]);
        best_effort.configuration.audit_mode = AuditMode::BestEffort;
        let view = serde_json::to_value(CoverageView::from(best_effort)).unwrap();
        assert_eq!(view["configuration"]["audit_mode"], "best-effort");
    }

    #[test]
    fn a_failed_source_is_rendered_as_failed() {
        let mut failed = output(PisteEnvironment::Production, true, false, &[]);
        failed.coverage = Coverage::new(
            CoverageStatus::Failed,
            failed.coverage.as_of_note().to_owned(),
            failed.coverage.families().to_vec(),
            failed.coverage.known_gaps().to_vec(),
        )
        .unwrap();
        let view = serde_json::to_value(CoverageView::from(failed)).unwrap();
        assert_eq!(view["status"], "failed");
    }

    #[test]
    fn a_family_that_names_no_fond_is_left_out() {
        let family = |name: &str| CoverageFamily {
            name: name.to_owned(),
            tool: String::new(),
            source: "Légifrance".to_owned(),
            captured_at: None,
            live: true,
        };
        assert!(family_view(&family("NOT-A-FOND"), Surface::V03).is_none());
        let kept = family_view(&family("CNIL"), Surface::V03).unwrap();
        assert_eq!(kept.fond, "CNIL");
        assert_eq!(kept.label, "CNIL deliberations");
        assert_eq!(kept.tools, ["fr_get_deliberation"]);

        // De bout en bout : la famille inconnue disparaît de la vue sans toucher aux autres.
        let mut out = output(PisteEnvironment::Sandbox, true, false, &[]);
        out.coverage = Coverage::new(
            CoverageStatus::Ok,
            "note".to_owned(),
            vec![family("NOT-A-FOND"), family("KALI")],
            out.coverage.known_gaps().to_vec(),
        )
        .unwrap();
        let view = serde_json::to_value(CoverageView::from(out)).unwrap();
        let fonds: Vec<&str> = view["families"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["fond"].as_str().unwrap())
            .collect();
        // Les familles du BOFiP, de Service-Public, de Judilibre et du droit européen ne viennent
        // pas du domaine : la vue les ajoute à la surface v0.3.
        assert_eq!(fonds, ["KALI", "BOFIP", "SERVICE_PUBLIC", "JUDILIBRE", "EU_LAW"]);
    }

    #[test]
    fn coverage_degraded_without_credentials() {
        let view = serde_json::to_value(CoverageView::from(output(
            PisteEnvironment::Production,
            false,
            false,
            &[],
        )))
        .unwrap();
        assert_eq!(view["status"], "degraded");
        let ids: Vec<&str> = view["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|gap| gap["id"].as_str().unwrap())
            .collect();
        assert!(ids.contains(&"FR-102"), "{ids:?}");
    }

    #[test]
    fn coverage_custom_host_is_a_gap_not_a_problem() {
        let view = serde_json::to_value(CoverageView::from(output(
            PisteEnvironment::Production,
            true,
            true,
            &[],
        )))
        .unwrap();
        assert_eq!(view["status"], "ok");
        assert!(view["configuration"].get("problems").is_none());
        // L'hôte personnalisé est la dernière lacune de configuration ; celles du BOFiP et de
        // Service-Public la suivent.
        let gaps = view["gaps"].as_array().unwrap();
        let ids: Vec<&str> = gaps.iter().map(|gap| gap["id"].as_str().unwrap()).collect();
        assert_eq!(ids[ids.len() - 3..], ["FR-103", "FR-106", "FR-108"]);
    }

    #[test]
    fn coverage_lists_sandbox_gap() {
        let view = sandbox_view(Surface::V01);
        let gaps = view["gaps"].as_array().unwrap();
        // Neuf lacunes du catalogue, FR-101, puis celle du BOFiP (source active).
        assert_eq!(gaps.len(), 11);
        assert_eq!(
            gaps[9],
            json!({
                "id": "FR-101",
                "missing": "Running on the PISTE sandbox: data may differ from production and availability is not guaranteed.",
                "fallback": "Set LF_PISTE_ENV=production with production credentials."
            })
        );
    }

    /// La lacune du BOFiP porte sa famille dans `fond`, alors que ce n'est pas un fond de
    /// Légifrance : FR-106 quand la source est active, FR-107 quand elle est coupée.
    #[test]
    fn the_bofip_gap_names_its_family() {
        let view = sandbox_view(Surface::V01);
        assert_eq!(
            view["gaps"].as_array().unwrap().last().unwrap(),
            &json!({
                "id": "FR-106",
                "fond": "BOFIP",
                "missing": "BOFiP search covers current pages only; publications withdrawn from bofip-vigueur are not served.",
                "fallback": "Use fr_get_bofip with version_date for past versions (from 2012-09-12), or check source_url."
            })
        );
        assert_eq!(gap_family("BOFIP"), Some("BOFIP".to_owned()));
        assert_eq!(gap_family("SERVICE_PUBLIC"), Some("SERVICE_PUBLIC".to_owned()));
        assert_eq!(gap_family("JUDILIBRE"), Some("JUDILIBRE".to_owned()));
        assert_eq!(gap_family("EU_LAW"), Some("EU_LAW".to_owned()));
        assert_eq!(gap_family("JURI"), Some("JURI".to_owned()));
        assert_eq!(gap_family(""), None);
        assert_eq!(gap_family("bofip"), None);
        assert_eq!(gap_family("service_public"), None);
        assert_eq!(gap_family("judilibre"), None);
        assert_eq!(gap_family("eu_law"), None);
    }

    /// Sortie du bac à sable dont les deux sources sont dans l'état `doctrine` et `guidance`.
    fn sources(doctrine: DoctrineSource, guidance: GuidanceSource) -> CoverageOutput {
        with_judilibre(doctrine, guidance, JudilibreSource::NotServed)
    }

    /// Sortie du bac à sable dont les trois sources sont dans l'état donné.
    fn with_judilibre(
        doctrine: DoctrineSource,
        guidance: GuidanceSource,
        judilibre: JudilibreSource,
    ) -> CoverageOutput {
        let mut out = output(PisteEnvironment::Sandbox, true, false, &[]);
        let facts = ConfigFacts {
            credentials_configured: true,
            custom_host: false,
            has_problems: false,
            local_snapshot: false,
            doctrine,
            guidance,
            judilibre,
            eu_law: EuLawSource::NotServed,
        };
        out.coverage = coverage(PisteEnvironment::Sandbox, &facts, &Fond::ALL);
        out
    }

    /// La famille du BOFiP : rendue à la surface v0.3 seule (les deux autres n'enregistrent pas
    /// ses outils), avant celle de Service-Public, avec ses deux outils et un libellé qui dit la
    /// source et la licence ; rendue de la même façon quand la source est coupée (D-34 : tout
    /// outil enregistré figure dans une famille).
    #[test]
    fn bofip_family_is_always_rendered() {
        for surface in [Surface::V01, Surface::V02] {
            let view = sandbox_view(surface);
            let families = view["families"].as_array().unwrap();
            assert_eq!(families.len(), 8, "{surface:?}");
            assert!(families.iter().all(|family| family["fond"] != "BOFIP"), "{surface:?}");
        }
        let family = json!({
            "fond": "BOFIP",
            "label": "Tax doctrine: BOFiP-Impôts (DGFiP open data; bofip.impots.gouv.fr for past versions, Licence Ouverte 2.0)",
            "tools": ["fr_search_bofip", "fr_get_bofip"]
        });
        let view = sandbox_view(Surface::V03);
        let families = view["families"].as_array().unwrap();
        assert_eq!(families.len(), 13);
        assert_eq!(families[9], family);

        let off = sources(DoctrineSource::Off, GuidanceSource::Active);
        let view = serde_json::to_value(CoverageView::new(off, Surface::V03)).unwrap();
        let families = view["families"].as_array().unwrap();
        assert_eq!(families.len(), 13);
        assert_eq!(families[9], family);
        let ids: Vec<&str> = view["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|gap| gap["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids[ids.len() - 2..], ["FR-107", "FR-108"]);
    }

    /// La famille de Service-Public : rendue à la surface v0.3 seule, après celle du BOFiP, avec
    /// ses deux outils et un libellé qui dit les deux sites et la licence ; rendue de la même façon
    /// quand la source est coupée.
    #[test]
    fn service_public_family_is_always_rendered_at_v03() {
        for surface in [Surface::V01, Surface::V02] {
            let view = sandbox_view(surface);
            let families = view["families"].as_array().unwrap();
            assert!(
                families.iter().all(|family| family["fond"] != "SERVICE_PUBLIC"),
                "{surface:?}"
            );
        }
        let family = json!({
            "fond": "SERVICE_PUBLIC",
            "label": "Practical sheets: Service-Public.gouv.fr and Entreprendre.Service-Public.gouv.fr (DILA, Licence Ouverte 2.0), today's version only",
            "tools": ["fr_search_service_public", "fr_get_service_public"]
        });
        for guidance in [GuidanceSource::Active, GuidanceSource::Off] {
            let out = sources(DoctrineSource::Active, guidance);
            let view = serde_json::to_value(CoverageView::new(out, Surface::V03)).unwrap();
            let families = view["families"].as_array().unwrap();
            assert_eq!(families.len(), 13, "{guidance:?}");
            assert_eq!(families[10], family, "{guidance:?}");
        }
    }

    /// La famille de Judilibre : rendue à la surface v0.3 seule, la dernière, après celle de
    /// Service-Public, avec ses deux outils et un libellé qui dit la source et ses juridictions ;
    /// rendue de la même façon quelle que soit l'état de la source (D-34).
    #[test]
    fn judilibre_family_is_always_rendered_at_v03() {
        let family = json!({
            "fond": "JUDILIBRE",
            "label": "Court decisions: Judilibre, open data of the Cour de cassation (Cour de cassation, courts of appeal, judicial and commercial courts, labour courts)",
            "tools": ["fr_search_judilibre", "fr_get_judilibre"]
        });
        for judilibre in [JudilibreSource::Active, JudilibreSource::Off, JudilibreSource::NotServed]
        {
            let out = || with_judilibre(DoctrineSource::Active, GuidanceSource::Active, judilibre);
            for surface in [Surface::V01, Surface::V02] {
                let view = serde_json::to_value(CoverageView::new(out(), surface)).unwrap();
                let families = view["families"].as_array().unwrap();
                assert!(families.iter().all(|f| f["fond"] != "JUDILIBRE"), "{surface:?}");
            }
            let view = serde_json::to_value(CoverageView::new(out(), Surface::V03)).unwrap();
            let families = view["families"].as_array().unwrap();
            assert_eq!(families.len(), 13, "{judilibre:?}");
            assert_eq!(families[11], family, "{judilibre:?}");
        }
    }

    #[test]
    fn eu_law_family_and_gaps_only_at_v03() {
        let family = json!({
            "fond": "EU_LAW",
            "label": EU_LAW_LABEL,
            "tools": ["fr_search_eu", "fr_get_eu"]
        });
        for (eu_law, expected) in [
            (EuLawSource::Active, Some("FR-112")),
            (EuLawSource::Off, Some("FR-113")),
            (EuLawSource::NotServed, None),
        ] {
            let make = || {
                let mut out = output(PisteEnvironment::Sandbox, true, false, &[]);
                let facts = ConfigFacts {
                    credentials_configured: true,
                    custom_host: false,
                    has_problems: false,
                    local_snapshot: false,
                    doctrine: DoctrineSource::Active,
                    guidance: GuidanceSource::Active,
                    judilibre: JudilibreSource::NotServed,
                    eu_law,
                };
                out.coverage = coverage(PisteEnvironment::Sandbox, &facts, &Fond::ALL);
                out
            };
            for surface in [Surface::V01, Surface::V02] {
                let view = serde_json::to_value(CoverageView::new(make(), surface)).unwrap();
                let families = view["families"].as_array().unwrap();
                assert!(families.iter().all(|f| f["fond"] != "EU_LAW"), "{surface:?}");
                let gaps = view["gaps"].as_array().unwrap();
                assert!(
                    gaps.iter().all(|g| g.get("fond") != Some(&json!("EU_LAW"))),
                    "{surface:?}"
                );
            }
            let view = serde_json::to_value(CoverageView::new(make(), Surface::V03)).unwrap();
            let families = view["families"].as_array().unwrap();
            assert_eq!(families.len(), 13, "{eu_law:?}");
            assert_eq!(families[12], family, "{eu_law:?}");
            let found: Vec<&str> = view["gaps"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|g| g.get("fond") == Some(&json!("EU_LAW")))
                .map(|g| g["id"].as_str().unwrap())
                .collect();
            let wanted: Vec<&str> = expected.into_iter().collect();
            assert_eq!(found, wanted, "{eu_law:?}");
        }
    }

    /// Les lacunes de Judilibre suivent l'état de la source, et FR-005 renvoie à
    /// `fr_search_judilibre`, à la v0.3 seulement : les réponses v0.1 et v0.2 sont celles d'avant
    /// le jalon MJ, à l'octet (G1 bis), quel que soit l'état.
    #[test]
    fn judilibre_gaps_and_fr005_only_at_v03() {
        let rows = [
            (JudilibreSource::Active, Some("FR-110")),
            (JudilibreSource::Off, Some("FR-111")),
            (JudilibreSource::NotServed, None),
        ];
        let catalogue = json!({
            "id": "FR-005",
            "fond": "JURI",
            "missing": "Only a selection of courts of appeal and almost no first-instance decisions are on Légifrance; Judilibre is not integrated.",
            "fallback": "Search Judilibre (Cour de cassation open data) for other judicial decisions."
        });
        let served = json!({
            "id": "FR-005",
            "fond": "JURI",
            "missing": "Only a selection of courts of appeal and almost no first-instance decisions are on Légifrance (JURI).",
            "fallback": "Search them with fr_search_judilibre (Judilibre, open data of the Cour de cassation)."
        });
        for (judilibre, expected) in rows {
            for surface in [Surface::V01, Surface::V02, Surface::V03] {
                let out = with_judilibre(DoctrineSource::Active, GuidanceSource::Active, judilibre);
                let view = serde_json::to_value(CoverageView::new(out, surface)).unwrap();
                let gaps = view["gaps"].as_array().unwrap();
                let found: Vec<&str> = gaps
                    .iter()
                    .filter(|gap| gap.get("fond") == Some(&json!("JUDILIBRE")))
                    .map(|gap| gap["id"].as_str().unwrap())
                    .collect();
                let wanted: Vec<&str> =
                    expected.filter(|_| surface == Surface::V03).into_iter().collect();
                assert_eq!(found, wanted, "{judilibre:?} {surface:?}");
                let fr005 = gaps.iter().find(|gap| gap["id"] == "FR-005").unwrap();
                let text = if surface == Surface::V03 { &served } else { &catalogue };
                assert_eq!(fr005, text, "{judilibre:?} {surface:?}");
                // Sans effet sur le statut.
                assert_eq!(view["status"], "ok", "{judilibre:?} {surface:?}");
            }
            // À la v0.1 et à la v0.2, la réponse est la même, à l'octet, que la source soit
            // servie ou non.
            for surface in [Surface::V01, Surface::V02] {
                let shown = |source| {
                    let out =
                        with_judilibre(DoctrineSource::Active, GuidanceSource::Active, source);
                    serde_json::to_string(&CoverageView::new(out, surface)).unwrap()
                };
                assert_eq!(shown(judilibre), shown(JudilibreSource::NotServed), "{surface:?}");
            }
        }
        let last =
            with_judilibre(DoctrineSource::Active, GuidanceSource::Active, JudilibreSource::Active);
        let view = serde_json::to_value(CoverageView::new(last, Surface::V03)).unwrap();
        let ids: Vec<&str> = view["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|gap| gap["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids[ids.len() - 2..], ["FR-108", "FR-110"]);
    }

    /// À la v0.3 seulement (surface servie par `fr_coverage` et `legifrance://coverage`), FR-009
    /// nomme explicitement l'exclusion des juridictions financières (`JUFI`, jalon MF) ; les
    /// réponses v0.1 et v0.2 gardent le texte du catalogue, à l'octet.
    #[test]
    fn fr009_names_financial_courts_only_at_v03() {
        let without_bofip = json!({
            "id": "FR-009",
            "missing": "Not covered: EU law, CJEU and ECHR case law, doctrine, circulars, parliamentary documents.",
            "fallback": "Use EUR-Lex, HUDOC or the relevant official source."
        });
        let with_bofip = json!({
            "id": "FR-009",
            "missing": "Not covered: EU law, CJEU and ECHR case law, doctrine other than the tax doctrine (BOFiP), circulars, parliamentary documents.",
            "fallback": "Use EUR-Lex, HUDOC or the relevant official source."
        });
        let served = json!({
            "id": "FR-009",
            "missing": "Not covered: financial court decisions (JUFI: Cour des comptes, regional and territorial chambers of accounts, Cour d'appel financière), doctrine other than the tax doctrine (BOFiP), circulars, parliamentary documents.",
            "fallback": "Use the relevant official source (Cour des comptes, Assemblée nationale, Sénat, ministère)."
        });
        for (doctrine, legacy) in [
            (DoctrineSource::Active, &with_bofip),
            (DoctrineSource::Off, &with_bofip),
            (DoctrineSource::NotServed, &without_bofip),
        ] {
            for surface in [Surface::V01, Surface::V02, Surface::V03] {
                let out = sources(doctrine, GuidanceSource::Active);
                let view = serde_json::to_value(CoverageView::new(out, surface)).unwrap();
                let gaps = view["gaps"].as_array().unwrap();
                let fr009 = gaps.iter().find(|gap| gap["id"] == "FR-009").unwrap();
                let expected = if surface == Surface::V03 { &served } else { legacy };
                assert_eq!(fr009, expected, "{doctrine:?} {surface:?}");
                assert_eq!(fr009.get("fond"), None, "{doctrine:?} {surface:?}");
                assert_eq!(view["status"], "ok", "{doctrine:?} {surface:?}");
            }
        }
        // `CoverageView::from` (`fr_coverage` et `legifrance://coverage`) sert la v0.3.
        let view = serde_json::to_value(CoverageView::from(output(
            PisteEnvironment::Production,
            true,
            false,
            &[],
        )))
        .unwrap();
        let fr009 =
            view["gaps"].as_array().unwrap().iter().find(|gap| gap["id"] == "FR-009").unwrap();
        assert_eq!(fr009, &served);
    }

    /// Les lacunes de Service-Public suivent l'état de la source, à la v0.3 seulement : les
    /// réponses v0.1 et v0.2 sont celles d'avant le jalon MS (G1 bis), quel que soit l'état.
    #[test]
    fn service_public_gaps_only_at_v03() {
        let rows = [
            (GuidanceSource::Active, Some("FR-108")),
            (GuidanceSource::Off, Some("FR-109")),
            (GuidanceSource::NotServed, None),
        ];
        for (guidance, expected) in rows {
            for surface in [Surface::V01, Surface::V02, Surface::V03] {
                let out = sources(DoctrineSource::Active, guidance);
                let view = serde_json::to_value(CoverageView::new(out, surface)).unwrap();
                let gaps = view["gaps"].as_array().unwrap();
                let found: Vec<&str> = gaps
                    .iter()
                    .filter(|gap| gap.get("fond") == Some(&json!("SERVICE_PUBLIC")))
                    .map(|gap| gap["id"].as_str().unwrap())
                    .collect();
                let wanted: Vec<&str> =
                    expected.filter(|_| surface == Surface::V03).into_iter().collect();
                assert_eq!(found, wanted, "{guidance:?} {surface:?}");
                // Sans effet sur le statut.
                assert_eq!(view["status"], "ok", "{guidance:?} {surface:?}");
            }
        }
        // À la v0.1, la réponse est la même, à l'octet, que la source soit servie ou non.
        let served =
            CoverageView::new(sources(DoctrineSource::Active, GuidanceSource::Off), Surface::V01);
        let unserved = CoverageView::new(
            sources(DoctrineSource::Active, GuidanceSource::NotServed),
            Surface::V01,
        );
        assert_eq!(
            serde_json::to_string(&served).unwrap(),
            serde_json::to_string(&unserved).unwrap()
        );
        let last = sources(DoctrineSource::Active, GuidanceSource::Active);
        let view = serde_json::to_value(CoverageView::new(last, Surface::V03)).unwrap();
        assert_eq!(
            view["gaps"].as_array().unwrap().last().unwrap(),
            &json!({
                "id": "FR-108",
                "fond": "SERVICE_PUBLIC",
                "missing": "Service-Public sheets are searched by their titles and summaries, not their full text, and served as published today, for Particuliers and Entreprendre (not Associations); the first search downloads the day's archive.",
                "fallback": "Browse the folders (N... ids) with fr_get_service_public; for the rule at a given date, read the Légifrance texts listed in legal_references."
            })
        );
    }

    #[test]
    fn coverage_lists_pseudonymisation_gap() {
        let view = sandbox_view(Surface::V01);
        let gap =
            view["gaps"].as_array().unwrap().iter().find(|gap| gap["id"] == "FR-006").unwrap();
        assert_eq!(gap["fond"], "JURI");
        assert!(gap["missing"].as_str().unwrap().contains("pseudonymised"));
    }

    #[test]
    fn gaps_never_empty() {
        for environment in [PisteEnvironment::Sandbox, PisteEnvironment::Production] {
            let view =
                serde_json::to_value(CoverageView::from(output(environment, true, false, &[])))
                    .unwrap();
            assert_ne!(view["gaps"].as_array().unwrap().len(), 0);
        }
    }

    #[test]
    fn a_gap_names_its_fond_only_when_it_has_one() {
        let view = sandbox_view(Surface::V01);
        let fonds: Vec<(&str, Option<&str>)> = view["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|gap| (gap["id"].as_str().unwrap(), gap.get("fond").map(|f| f.as_str().unwrap())))
            .collect();
        assert_eq!(
            fonds,
            [
                ("FR-001", None),
                ("FR-002", None),
                ("FR-003", Some("ACCO")),
                ("FR-004", Some("CETAT")),
                ("FR-005", Some("JURI")),
                ("FR-006", Some("JURI")),
                ("FR-007", None),
                ("FR-008", None),
                ("FR-009", None),
                ("FR-101", None),
                ("FR-106", Some("BOFIP")),
            ]
        );
    }

    #[test]
    fn every_served_fond_has_a_family() {
        let view = sandbox_view(Surface::V01);
        let families = view["families"].as_array().unwrap();
        let fonds: Vec<&str> = families.iter().map(|f| f["fond"].as_str().unwrap()).collect();
        let wanted: Vec<&str> =
            Fond::ALL.iter().filter(|fond| **fond != Fond::Jorf).map(|fond| fond.name()).collect();
        assert_eq!(fonds, wanted);
        for family in families {
            assert_ne!(family["label"].as_str().unwrap(), "");
            assert!(!family["tools"].as_array().unwrap().is_empty(), "{family}");
        }
        assert_eq!(
            families[0],
            json!({
                "fond": "LODA",
                "label": "Laws, ordinances and decrees (consolidated)",
                "tools": ["fr_get_act", "fr_get_text"]
            })
        );
        // En v0.3, JORF est servi et FR-007 est levée (en mode PISTE) ; hors v0.3, FR-007 reste.
        let v03 = sandbox_view(Surface::V03);
        let v03_families = v03["families"].as_array().unwrap();
        assert_eq!(
            v03_families[8],
            json!({
                "fond": "JORF",
                "label": "Journal officiel (initial publications, not consolidated)",
                "tools": ["fr_get_act"]
            })
        );
        let v03_gaps: Vec<&str> =
            v03["gaps"].as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap()).collect();
        assert!(!v03_gaps.contains(&"FR-007"), "{v03_gaps:?}");
        for legacy in [Surface::V01, Surface::V02] {
            let legacy_view = sandbox_view(legacy);
            let legacy_gaps: Vec<&str> = legacy_view["gaps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|g| g["id"].as_str().unwrap())
                .collect();
            assert!(legacy_gaps.contains(&"FR-007"), "{legacy:?}: {legacy_gaps:?}");
        }
    }

    /// Les outils que chaque surface annonce (05 §3).
    fn registered(surface: Surface) -> BTreeSet<&'static str> {
        let v01 = ToolName::ALL[..8].iter().map(|tool| tool.as_str());
        let v02 = [ToolName::FR_VERIFY_CITATIONS, ToolName::FR_RESOLVE].map(ToolName::as_str);
        let v03 = [
            ToolName::FR_GET_RELATED,
            ToolName::FR_DIFF_ARTICLE,
            ToolName::FR_SEARCH_ALL,
            ToolName::FR_SEARCH_BOFIP,
            ToolName::FR_GET_BOFIP,
            ToolName::FR_SEARCH_SERVICE_PUBLIC,
            ToolName::FR_GET_SERVICE_PUBLIC,
            ToolName::FR_SEARCH_JUDILIBRE,
            ToolName::FR_GET_JUDILIBRE,
            ToolName::FR_COMPUTE_DEADLINE,
            ToolName::FR_SEARCH_EU,
            ToolName::FR_GET_EU,
        ]
        .map(ToolName::as_str);
        let mut tools: BTreeSet<&str> = v01.into_iter().collect();
        if surface != Surface::V01 {
            tools.extend(v02);
        }
        if surface == Surface::V03 {
            tools.extend(v03);
        }
        tools
    }

    #[test]
    fn every_registered_tool_is_in_a_family_or_general() {
        // Tout outil enregistré figure dans `general_tools` ou dans une famille (D-34), et la
        // vue ne nomme aucun outil qui ne le soit pas, à chacune des trois surfaces.
        for surface in [Surface::V01, Surface::V02, Surface::V03] {
            let view = sandbox_view(surface);
            assert_eq!(named_tools(&view), registered(surface), "{surface:?}");
        }
        // Le binaire annonce `SURFACE`, la surface complète : les vingt outils de `ToolName::ALL`.
        let announced = named_tools(
            &serde_json::to_value(CoverageView::from(output(
                PisteEnvironment::Sandbox,
                true,
                false,
                &[],
            )))
            .unwrap(),
        )
        .into_iter()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
        for tool in ToolName::ALL {
            let name = tool.as_str();
            assert!(announced.contains(name), "{name}");
        }
    }

    #[test]
    fn the_general_tools_grow_with_the_surface() {
        assert_eq!(
            strings(&sandbox_view(Surface::V01)["general_tools"]),
            ["fr_search", "fr_coverage"]
        );
        assert_eq!(
            strings(&sandbox_view(Surface::V02)["general_tools"]),
            ["fr_search", "fr_coverage", "fr_resolve", "fr_verify_citations"]
        );
        assert_eq!(
            strings(&sandbox_view(Surface::V03)["general_tools"]),
            [
                "fr_search",
                "fr_coverage",
                "fr_resolve",
                "fr_verify_citations",
                "fr_search_all",
                "fr_compute_deadline"
            ]
        );
    }

    #[test]
    fn related_and_diff_join_their_families_in_v03() {
        let tools_of_family = |view: &Value, fond: &str| -> Vec<String> {
            let family =
                view["families"].as_array().unwrap().iter().find(|f| f["fond"] == fond).unwrap();
            strings(&family["tools"]).into_iter().map(str::to_owned).collect()
        };
        let v02 = sandbox_view(Surface::V02);
        let v03 = sandbox_view(Surface::V03);
        assert_eq!(tools_of_family(&v02, "LODA"), ["fr_get_act", "fr_get_text"]);
        assert_eq!(
            tools_of_family(&v03, "LODA"),
            ["fr_get_act", "fr_get_text", "fr_get_related", "fr_diff_article"]
        );
        assert_eq!(
            tools_of_family(&v03, "CODE"),
            ["fr_get_act", "fr_get_text", "fr_get_related", "fr_diff_article"]
        );
        for fond in ["JURI", "CONSTIT", "CETAT"] {
            assert_eq!(
                tools_of_family(&v03, fond),
                ["fr_get_decision", "fr_get_related"],
                "{fond}"
            );
        }
        for fond in ["CNIL", "KALI", "ACCO"] {
            assert_eq!(tools_of_family(&v03, fond), tools_of_family(&v02, fond), "{fond}");
        }
    }

    #[test]
    fn the_output_schema_inlines_its_enums_and_lists_the_required_fields() {
        let schema = Value::Object(output_schema::<CoverageView>().as_ref().clone());
        assert_eq!(schema["type"], "object");
        assert_eq!(
            schema["required"],
            json!([
                "status",
                "environment",
                "configuration",
                "source",
                "attribution",
                "consulted_on",
                "as_of_note",
                "eli_note",
                "general_tools",
                "families",
                "gaps"
            ])
        );
        assert!(schema.get("$defs").is_none(), "{schema}");
        // `problems` est omis quand il est vide : il n'est pas requis ; `fond` d'une lacune non plus.
        assert_eq!(
            schema["properties"]["configuration"]["required"],
            json!(["credentials_configured", "audit_mode"])
        );
        assert_eq!(
            schema["properties"]["gaps"]["items"]["required"],
            json!(["id", "missing", "fallback"])
        );
        assert_eq!(schema["properties"]["status"]["enum"], json!(["ok", "degraded", "failed"]));
        assert_eq!(schema["properties"]["environment"]["enum"], json!(["sandbox", "production"]));
        assert_eq!(
            schema["properties"]["configuration"]["properties"]["audit_mode"]["enum"],
            json!(["strict", "best-effort"])
        );
        assert!(schema.get("$schema").is_none());
    }
}
