//! Noms des outils MCP du catalogue (02 §3.2, `tools.rs`).
//!
//! Source unique des noms : l'audit les inscrit (`AuditRecord::tool`) et l'adapter MCP les
//! enregistre. [`ToolName::ALL`] sert au test de dérive entre les deux.
//!
//! `ALL` compte les vingt-deux outils enregistrés (v0.1 à v0.3, puis les deux du BOFiP, jalon MB,
//! les deux de Service-Public, jalon MS, les deux de Judilibre, jalon MJ, le calcul de délais,
//! jalon MT, et les deux du droit européen, jalon MEU). La lecture d'une resource est auditée sous
//! `resource:<gabarit>` (`RESOURCE_*`, 05 §8.2) : ces noms ne sont pas des outils et ne figurent
//! jamais dans `ALL`.

/// Nom d'un outil MCP (préfixé `fr_`) ou d'une lecture de resource (préfixé `resource:`).
///
/// Le champ est privé : on ne fabrique un nom que par les constantes ci-dessous, ce qui
/// interdit qu'une ligne d'audit porte un nom inventé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToolName(&'static str);

impl ToolName {
    /// `fr_search`.
    pub const FR_SEARCH: Self = Self("fr_search");
    /// `fr_get_act`.
    pub const FR_GET_ACT: Self = Self("fr_get_act");
    /// `fr_get_text`.
    pub const FR_GET_TEXT: Self = Self("fr_get_text");
    /// `fr_get_decision`.
    pub const FR_GET_DECISION: Self = Self("fr_get_decision");
    /// `fr_get_deliberation`.
    pub const FR_GET_DELIBERATION: Self = Self("fr_get_deliberation");
    /// `fr_get_convention`.
    pub const FR_GET_CONVENTION: Self = Self("fr_get_convention");
    /// `fr_get_company_agreement`.
    pub const FR_GET_COMPANY_AGREEMENT: Self = Self("fr_get_company_agreement");
    /// `fr_coverage`.
    pub const FR_COVERAGE: Self = Self("fr_coverage");
    /// `fr_verify_citations` (M6).
    pub const FR_VERIFY_CITATIONS: Self = Self("fr_verify_citations");
    /// `fr_resolve` (M6).
    pub const FR_RESOLVE: Self = Self("fr_resolve");
    /// `fr_get_related` (M7).
    pub const FR_GET_RELATED: Self = Self("fr_get_related");
    /// `fr_diff_article` (M7).
    pub const FR_DIFF_ARTICLE: Self = Self("fr_diff_article");
    /// `fr_search_all` (M7).
    pub const FR_SEARCH_ALL: Self = Self("fr_search_all");
    /// `fr_search_bofip` (MB) : la recherche dans la doctrine fiscale.
    pub const FR_SEARCH_BOFIP: Self = Self("fr_search_bofip");
    /// `fr_get_bofip` (MB) : la lecture d'une publication de la doctrine fiscale.
    pub const FR_GET_BOFIP: Self = Self("fr_get_bofip");
    /// `fr_search_service_public` (MS) : la recherche dans les fiches de Service-Public.
    pub const FR_SEARCH_SERVICE_PUBLIC: Self = Self("fr_search_service_public");
    /// `fr_get_service_public` (MS) : la lecture d'une fiche ou d'un dossier de Service-Public.
    pub const FR_GET_SERVICE_PUBLIC: Self = Self("fr_get_service_public");
    /// `fr_search_judilibre` (MJ) : la recherche dans la jurisprudence judiciaire en open data.
    pub const FR_SEARCH_JUDILIBRE: Self = Self("fr_search_judilibre");
    /// `fr_get_judilibre` (MJ) : la lecture d'une décision de Judilibre.
    pub const FR_GET_JUDILIBRE: Self = Self("fr_get_judilibre");
    /// `fr_compute_deadline` (MT) : calcul calendaire pur d'un délai légal français.
    pub const FR_COMPUTE_DEADLINE: Self = Self("fr_compute_deadline");
    /// `fr_search_eu` (MEU) : recherche dans le droit européen (EUR-Lex, CJUE, CEDH).
    pub const FR_SEARCH_EU: Self = Self("fr_search_eu");
    /// `fr_get_eu` (MEU) : lecture d'un acte EUR-Lex, arrêt CJUE ou décision CEDH.
    pub const FR_GET_EU: Self = Self("fr_get_eu");

    /// Lecture de la resource `legifrance://article/{article_id}` (M7), nom d'audit
    /// `resource:article`.
    pub const RESOURCE_ARTICLE: Self = Self("resource:article");
    /// Lecture de `legifrance://decision/{decision_id}` (M7), nom d'audit `resource:decision`.
    pub const RESOURCE_DECISION: Self = Self("resource:decision");
    /// Lecture de `legifrance://act/{text_id}` (M7), nom d'audit `resource:act`.
    pub const RESOURCE_ACT: Self = Self("resource:act");
    /// Lecture de `legifrance://code/{code}/article/{num}` (M7), nom d'audit
    /// `resource:code_article`.
    pub const RESOURCE_CODE_ARTICLE: Self = Self("resource:code_article");
    /// Lecture de `legifrance://coverage` (M7), nom d'audit `resource:coverage`.
    pub const RESOURCE_COVERAGE: Self = Self("resource:coverage");

    /// Les vingt-deux outils enregistrés, dans l'ordre du catalogue (05 §3) : les huit de la v0.1,
    /// puis ceux de M6 et de M7, puis les deux du BOFiP (MB), les deux de Service-Public (MS),
    /// les deux de Judilibre (MJ), le calcul de délais (MT) et les deux du droit européen (MEU).
    /// Les nouveaux noms s'ajoutent à la fin : `ALL[..8]` désigne les outils de la v0.1 et
    /// `ALL[..13]` ceux de la v0.3 d'origine.
    pub const ALL: [Self; 22] = [
        Self::FR_SEARCH,
        Self::FR_GET_ACT,
        Self::FR_GET_TEXT,
        Self::FR_GET_DECISION,
        Self::FR_GET_DELIBERATION,
        Self::FR_GET_CONVENTION,
        Self::FR_GET_COMPANY_AGREEMENT,
        Self::FR_COVERAGE,
        Self::FR_VERIFY_CITATIONS,
        Self::FR_RESOLVE,
        Self::FR_GET_RELATED,
        Self::FR_DIFF_ARTICLE,
        Self::FR_SEARCH_ALL,
        Self::FR_SEARCH_BOFIP,
        Self::FR_GET_BOFIP,
        Self::FR_SEARCH_SERVICE_PUBLIC,
        Self::FR_GET_SERVICE_PUBLIC,
        Self::FR_SEARCH_JUDILIBRE,
        Self::FR_GET_JUDILIBRE,
        Self::FR_COMPUTE_DEADLINE,
        Self::FR_SEARCH_EU,
        Self::FR_GET_EU,
    ];

    /// Le nom tel qu'il apparaît dans `tools/list` et dans le journal d'audit.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::collections::HashSet;

    #[test]
    fn tool_names_are_unique_and_prefixed() {
        let names: Vec<&str> = ToolName::ALL.iter().map(|tool| tool.as_str()).collect();
        assert_eq!(
            names,
            [
                "fr_search",
                "fr_get_act",
                "fr_get_text",
                "fr_get_decision",
                "fr_get_deliberation",
                "fr_get_convention",
                "fr_get_company_agreement",
                "fr_coverage",
                "fr_verify_citations",
                "fr_resolve",
                "fr_get_related",
                "fr_diff_article",
                "fr_search_all",
                "fr_search_bofip",
                "fr_get_bofip",
                "fr_search_service_public",
                "fr_get_service_public",
                "fr_search_judilibre",
                "fr_get_judilibre",
                "fr_compute_deadline",
                "fr_search_eu",
                "fr_get_eu",
            ]
        );
        assert!(names.iter().all(|name| name.starts_with("fr_")));
        assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());
    }

    #[test]
    fn resources_have_constants_outside_all() {
        let later = [
            (ToolName::RESOURCE_ARTICLE, "resource:article"),
            (ToolName::RESOURCE_DECISION, "resource:decision"),
            (ToolName::RESOURCE_ACT, "resource:act"),
            (ToolName::RESOURCE_CODE_ARTICLE, "resource:code_article"),
            (ToolName::RESOURCE_COVERAGE, "resource:coverage"),
        ];
        for (tool, name) in later {
            assert_eq!(tool.as_str(), name);
            assert!(!ToolName::ALL.contains(&tool), "{name}");
        }
        let names: HashSet<&str> = later.iter().map(|(_, name)| *name).collect();
        assert_eq!(names.len(), later.len());
    }

    /// Les deux outils du BOFiP (T-MB-30), les deux de Service-Public (T-MS-30), les deux de
    /// Judilibre (T-MJ-30) et le calcul de délais (T-MT-11) viennent à la fin de `ALL` : les
    /// treize premiers noms, et leur ordre, sont ceux d'avant le jalon MB.
    #[test]
    fn bofip_then_service_public_then_judilibre_then_deadline_tools_are_the_last_seven_of_all() {
        assert_eq!(
            ToolName::ALL[13..],
            [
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
        );
        assert_eq!(ToolName::ALL[12], ToolName::FR_SEARCH_ALL);
        assert_eq!(ToolName::ALL[7], ToolName::FR_COVERAGE);
    }

    #[test]
    fn tool_name_all_matches_constants() {
        let constants = [
            ToolName::FR_SEARCH,
            ToolName::FR_GET_ACT,
            ToolName::FR_GET_TEXT,
            ToolName::FR_GET_DECISION,
            ToolName::FR_GET_DELIBERATION,
            ToolName::FR_GET_CONVENTION,
            ToolName::FR_GET_COMPANY_AGREEMENT,
            ToolName::FR_COVERAGE,
            ToolName::FR_VERIFY_CITATIONS,
            ToolName::FR_RESOLVE,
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
        ];
        assert_eq!(ToolName::ALL, constants);
        assert_eq!(ToolName::ALL.into_iter().collect::<HashSet<_>>().len(), constants.len());
    }
}
