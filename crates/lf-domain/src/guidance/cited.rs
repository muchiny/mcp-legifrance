//! Articles de code cités par les références légales d'une fiche de Service-Public (ADR-0038).
//!
//! Sur le modèle d'ADR-0032 ([`crate::doctrine::cited_articles`]), une fiche pratique peut être
//! plus ancienne que la loi qu'elle explique, et près de la moitié de ses références pointent vers
//! une section (`LEGISCTA`) sans `id` lisible directement. [`cited_articles_from_references`]
//! lit chaque titre de [`LegalReferences`] séparément afin que l'appelant puisse contrôler tous
//! les articles de code cités en un appel à `fr_verify_citations`, puis `fr_diff_article`.
//!
//! Chaque titre est analysé isolément : aucune anaphore (« du même code ») ne déborde jamais
//! d'une référence sur la suivante.

use crate::{
    citation::{ParseOptions, parse_with},
    doctrine::{CITED_ARTICLES_MAX, CitedArticles, code_articles},
};

use super::references::LegalReferences;

/// Articles de code cités par les titres de `references`, dans l'ordre de première apparition
/// (ADR-0038, décision 2 ; garantie G7).
///
/// - seuls les articles d'un code du dictionnaire ([`CodeRef::Known`](crate::citation::CodeRef::Known))
///   sont gardés ;
/// - une plage est dépliée en ses deux bornes canoniques ;
/// - [`CITED_ARTICLES_MAX`] articles au plus, sans doublon ;
/// - `truncated` vaut `true` si `references.truncated()` est vrai, si la fiche cite plus de
///   [`CITED_ARTICLES_MAX`] articles distincts ou si un titre atteint le garde-fou du parseur.
///
/// ```
/// use lf_domain::guidance::{cited_articles_from_references, legal_references};
///
/// let refs = legal_references([(
///     Some("Code des procédures civiles de l'exécution : articles L162-1 à L162-2"),
///     "https://www.legifrance.gouv.fr/codes/section_lc/LEGITEXT000025024948/LEGISCTA000025025791",
/// )]);
/// let cited = cited_articles_from_references(&refs);
/// assert_eq!(
///     cited.articles,
///     [
///         "Code des procédures civiles d'exécution, art. L162-1",
///         "Code des procédures civiles d'exécution, art. L162-2",
///     ]
/// );
/// assert!(!cited.truncated);
/// ```
#[must_use]
pub fn cited_articles_from_references(references: &LegalReferences) -> CitedArticles {
    cited_articles_with(references, &ParseOptions::default())
}

/// Comme [`cited_articles_from_references`], avec des [`ParseOptions`] explicites (permet de
/// tester le garde-fou `max_citations` sur des titres bornés à `LINE_MAX_CHARS`).
fn cited_articles_with(references: &LegalReferences, options: &ParseOptions) -> CitedArticles {
    let mut cited = CitedArticles { articles: Vec::new(), truncated: references.truncated() };
    for reference in references.references() {
        let Some(title) = reference.title() else { continue };
        let found = parse_with(title, options);
        if found.len() >= options.max_citations {
            cited.truncated = true;
        }
        for citation in &found {
            for article in code_articles(&citation.value) {
                if cited.articles.contains(&article) {
                    continue;
                }
                if cited.articles.len() == CITED_ARTICLES_MAX {
                    cited.truncated = true;
                    return cited;
                }
                cited.articles.push(article);
            }
        }
    }
    cited
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    use super::*;
    use crate::{
        citation::{format, parse},
        guidance::{LEGAL_REFERENCES_MAX, legal_references},
    };

    const SECTION_BASE: &str =
        "https://www.legifrance.gouv.fr/codes/section_lc/LEGITEXT000006070721/LEGISCTA";

    fn section_url(n: usize) -> String {
        format!("{SECTION_BASE}{n:012}")
    }

    fn reread(text: &str) -> Vec<String> {
        parse(text).iter().filter_map(|c| format::canonical(&c.value)).collect()
    }

    #[test]
    fn extracts_code_articles_from_sections_unfolds_ranges_and_deduplicates() {
        let refs = legal_references([
            (
                Some("Code des procédures civiles de l'exécution : articles L162-1 à L162-2"),
                "https://www.legifrance.gouv.fr/codes/section_lc/LEGITEXT000025024948/LEGISCTA000025025791",
            ),
            (
                Some("Code des procédures civiles d'exécution : article R162-7"),
                "https://www.legifrance.gouv.fr/codes/article_lc/LEGIARTI000025938454",
            ),
            (
                Some("Code des procédures civiles d'exécution : article L162-2"),
                "https://www.legifrance.gouv.fr/codes/article_lc/LEGIARTI000025938455",
            ),
            (
                Some("Décret n°2025-293 du 29 mars 2025 portant revalorisation du RSA"),
                "https://www.legifrance.gouv.fr/jorf/id/JORFTEXT000051393086",
            ),
            (None, "https://www.legifrance.gouv.fr/codes/article_lc/LEGIARTI000025938456"),
        ]);
        let cited = cited_articles_from_references(&refs);
        assert_eq!(
            cited,
            CitedArticles {
                articles: vec![
                    "Code des procédures civiles d'exécution, art. L162-1".to_owned(),
                    "Code des procédures civiles d'exécution, art. L162-2".to_owned(),
                    "Code des procédures civiles d'exécution, art. R162-7".to_owned(),
                ],
                truncated: false,
            }
        );
        assert_eq!(reread(&cited.articles.join("; ")), cited.articles);
    }

    #[test]
    fn anaphora_never_leaks_between_distinct_references() {
        let first = section_url(1);
        let second = section_url(2);
        let refs = legal_references([
            (Some("Code civil : article 9"), first.as_str()),
            (Some("Article 10 du même code"), second.as_str()),
        ]);
        let cited = cited_articles_from_references(&refs);
        assert_eq!(cited.articles, ["Code civil, art. 9"]);
        assert!(!cited.truncated);
    }

    #[test]
    fn truncated_references_propagate_truncation() {
        let urls: Vec<String> = (0..=LEGAL_REFERENCES_MAX).map(section_url).collect();
        let refs = legal_references(urls.iter().enumerate().map(|(i, url)| {
            let title = if i == 0 { Some("Code civil : article 9") } else { None };
            (title, url.as_str())
        }));
        assert!(refs.truncated());
        let cited = cited_articles_from_references(&refs);
        assert_eq!(cited.articles, ["Code civil, art. 9"]);
        assert!(cited.truncated);
    }

    #[test]
    fn stops_at_fifty_distinct_articles_and_marks_truncated() {
        let titles: Vec<String> =
            (1..=CITED_ARTICLES_MAX).map(|i| format!("Code civil : article {i}")).collect();
        let urls: Vec<String> = (1..=CITED_ARTICLES_MAX).map(section_url).collect();
        let fifty_refs =
            legal_references(titles.iter().zip(&urls).map(|(t, u)| (Some(t.as_str()), u.as_str())));
        let fifty = cited_articles_from_references(&fifty_refs);
        assert_eq!(fifty.articles.len(), CITED_ARTICLES_MAX);
        assert!(!fifty.truncated);

        // Doublon dans un titre déjà compté : pas de troncature.
        let mut with_dup = titles.clone();
        with_dup[0] = "Code civil : articles 1 et 2".to_owned();
        let dup_refs = legal_references(
            with_dup.iter().zip(&urls).map(|(t, u)| (Some(t.as_str()), u.as_str())),
        );
        assert_eq!(cited_articles_from_references(&dup_refs), fifty);

        // 51e article distinct dans le dernier titre : liste coupée à 50 et marquée tronquée.
        let mut with_extra = titles;
        with_extra[CITED_ARTICLES_MAX - 1] = "Code civil : articles 50 et 51".to_owned();
        let extra_refs = legal_references(
            with_extra.iter().zip(&urls).map(|(t, u)| (Some(t.as_str()), u.as_str())),
        );
        let more = cited_articles_from_references(&extra_refs);
        assert_eq!(more.articles, fifty.articles);
        assert!(more.truncated);
    }

    #[test]
    fn parser_guard_marks_truncated_at_exact_threshold() {
        let refs = legal_references([(
            Some("Code civil : articles 1, 2"),
            "https://www.legifrance.gouv.fr/codes/article_lc/LEGIARTI000006419288",
        )]);
        let below = ParseOptions { max_citations: 3, ..ParseOptions::default() };
        let at = ParseOptions { max_citations: 2, ..ParseOptions::default() };
        assert!(!cited_articles_with(&refs, &below).truncated);
        let hit = cited_articles_with(&refs, &at);
        assert_eq!(hit.articles, ["Code civil, art. 1", "Code civil, art. 2"]);
        assert!(hit.truncated);
    }

    fn dila_title() -> impl Strategy<Value = String> {
        let prefix = prop_oneof![Just(""), Just("L"), Just("R"), Just("D"), Just("A")];
        let code = prop_oneof![
            Just("Code civil"),
            Just("Code du commerce"),
            Just("Code du travail"),
            Just("Code des procédures civiles de l'exécution"),
            Just("Code général des impôts, annexe 3"),
            Just("Code de la sécurité sociale"),
        ];
        (code, prefix, 1_u16..500, 1_u16..50, any::<bool>()).prop_map(
            |(code, prefix, major, minor, range)| {
                if range {
                    format!(
                        "{code} : articles {prefix}{major}-{minor} à {prefix}{major}-{}",
                        minor.saturating_add(2)
                    )
                } else {
                    format!("{code} : article {prefix}{major}-{minor}")
                }
            },
        )
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 32,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        /// Garantie G7 : la liste tient sous 50 entrées, sans doublon, et chaque entrée est relue
        /// à l'identique par le parseur de citations, seule ou jointe par « ; ».
        #[test]
        fn every_cited_article_is_read_back_identically(
            titles in prop::collection::vec(dila_title(), 0..55),
        ) {
            let urls: Vec<String> = (0..titles.len()).map(section_url).collect();
            let refs = legal_references(
                titles.iter().zip(&urls).map(|(t, u)| (Some(t.as_str()), u.as_str())),
            );
            let cited = cited_articles_from_references(&refs);
            prop_assert!(cited.articles.len() <= CITED_ARTICLES_MAX);
            for (i, article) in cited.articles.iter().enumerate() {
                prop_assert!(!cited.articles[..i].contains(article));
                prop_assert_eq!(reread(article), vec![article.clone()]);
            }
            prop_assert_eq!(reread(&cited.articles.join("; ")), cited.articles.clone());
        }
    }
}
