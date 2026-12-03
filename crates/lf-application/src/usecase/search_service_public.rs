//! Cas d'usage de `fr_search_service_public` (jalon MS) : la recherche dans les fiches de
//! Service-Public (`SearchServicePublicUseCase`, 05 §5.16).
//!
//! # Validation
//!
//! Sans réseau et dans l'ordre de la référence (ADR-0038, variante B1) : au moins un critère
//! parmi `query`, `legifrance_id` ou `cited_article` (`legifrance_id` et `cited_article` sont
//! mutuellement exclusifs ; `query` peut affiner l'un ou l'autre, sinon est réduit à ses mots),
//! puis `audience`, `page_size` (1 à 50), `page`. Le premier échec est rendu ; aucun appel au port
//! ne part.
//!
//! # Réponse du port
//!
//! Le cas d'usage ne s'en remet pas à l'adapter pour ce qui protège le modèle : une page qui porte
//! plus de résultats que `page_size`, ou un résultat d'un public qui n'a pas été cherché, n'est
//! pas conforme (`upstream_error`). Les archives rendues (`source_files`) sont celles des publics
//! cherchés, dans leur ordre ; le port n'en donne que la date.
//!
//! # Plafond de réponse (05 §6.4)
//!
//! Comme pour le BOFiP : la taille de la page est calculée au caractère près, comme le JSON
//! compact de la vue l'écrira, plus une réserve pour ses champs constants
//! ([`GUIDANCE_CONSTANTS_RESERVE_CHARS`]), puis comparée à la cible de 42 000 caractères. Un titre
//! peut faire 1 000 caractères : les titres des derniers résultats sont raccourcis à 120
//! caractères, avec une `note`, sans jamais retirer un résultat. Le chemin d'un résultat (Q41) a
//! trois intitulés de 120 caractères au plus (147 caractères mesurés en tout) : si la page
//! dépasse encore la cible, ce qui n'arrive qu'avec des titres faits de caractères échappés, le
//! chemin des derniers résultats est retiré, avec une seconde note. À 50 résultats au plus, la
//! page tient toujours (test `the_worst_page_fits_once_its_titles_and_paths_are_cut`).

use std::num::NonZeroU32;

use lf_domain::{
    DomainError,
    guidance::{
        ArticleQuery, AudienceFilter, GuidanceCriterion, GuidanceHit, GuidanceQuery, GuidanceTerms,
        ReverseMatchKind, ReverseTarget,
    },
    id::AnyId,
    search::{PageSize, has_more},
};

use super::search::{DEGRADE_NOTE_RESERVE, JsonObject, digits, join_notes, page_of};
use crate::{
    budget::{ResponseBudget, strip_from_end},
    error::AppError,
    failure::guidance_failure,
    input::SearchServicePublicInput,
    messages,
    output::search_service_public::{GUIDANCE_CONSTANTS_RESERVE_CHARS, SearchServicePublicOutput},
    ports::{ArchiveFile, GuidanceError, GuidanceFound, PublicGuidance},
    tools::ToolName,
};

/// Outil que ce cas d'usage sert : nom des messages et de l'audit.
const TOOL: ToolName = ToolName::FR_SEARCH_SERVICE_PUBLIC;

/// `page_size` maximal (05 §5.16).
pub(crate) const PAGE_SIZE_MAX: u32 = 50;

/// Note d'une recherche textuelle sans résultat : ce que la recherche lit, ce que l'appelant peut
/// changer, et que le vide ne prouve rien.
pub(crate) const NO_MATCH_NOTE: &str = "No sheet or folder has these words in its title or \
     summary (the search does not read the full text). Try fewer or other words, \
     audience=\"entreprendre\" or \"all\", or browse a folder (N... id) with \
     fr_get_service_public; an empty result does not mean nothing is published on the subject.";

/// Note d'une recherche inverse sans résultat (ADR-0038) : rappelle le périmètre et les pistes.
pub(crate) const NO_REVERSE_MATCH_NOTE: &str = "No Service-Public sheet matches this legal \
     reference in its legal_references for the selected audience. Try audience=\"all\", \
     cited_article instead of legifrance_id (a sheet may link to a section or another version), \
     or a word search with query; an empty result does not mean nothing is published on the \
     subject.";

/// Message quand aucun des trois critères de recherche n'est fourni (ADR-0038, B1).
pub(crate) const CRITERIA_REQUIRED: &str =
    "At least one of query, legifrance_id, or cited_article is required.";

/// Message quand `legifrance_id` et `cited_article` sont passés ensemble.
pub(crate) const REVERSE_FILTERS_CONFLICT: &str = "legifrance_id and cited_article cannot be used \
     together; pass legifrance_id for an exact Legifrance id, or cited_article for a code article.";

/// Message quand `query` est fourni vide ou blanc alors qu'un filtre inverse est présent.
pub(crate) const OPTIONAL_QUERY_EMPTY: &str = "query, when provided, must contain at least one \
     searchable word; omit it or give a few plain words.";

/// Détail de journal d'une page plus longue que demandé.
const TOO_MANY_HITS: &str = "more hits than the requested page_size";

/// Détail de journal d'un résultat venu d'un public qui n'a pas été cherché.
const FOREIGN_AUDIENCE: &str = "a hit comes from an audience that was not searched";

/// Longueur, en caractères, d'un titre raccourci par le plafond de réponse, `…` compris.
pub(crate) const TITLE_SHORT_CHARS: usize = 120;

/// Longueur ISO d'une date rendue, `AAAA-MM-JJ`.
const ISO_DATE_CHARS: usize = 10;

/// Recherche dans les fiches de Service-Public : analyse des arguments, un appel au port,
/// politique de réponse.
pub(crate) struct SearchServicePublicUseCase<'a, G: PublicGuidance> {
    guidance: &'a G,
}

impl<'a, G: PublicGuidance> SearchServicePublicUseCase<'a, G> {
    /// Cas d'usage qui interroge `guidance`.
    pub(crate) fn new(guidance: &'a G) -> Self {
        Self { guidance }
    }

    /// Valide `input`, interroge le port et met la page en forme.
    ///
    /// # Errors
    ///
    /// `invalid_arg` pour tout argument refusé (sans appel au port) ; `upstream_error` pour une
    /// page non conforme ; sinon l'erreur du port, traduite par [`guidance_failure`].
    pub(crate) async fn execute(
        &self,
        input: SearchServicePublicInput,
    ) -> Result<SearchServicePublicOutput, AppError> {
        let query = query_of(&input)?;
        let found = self.guidance.search(&query).await;
        let found = found.and_then(|found| conforming(&query, found));
        let found = found.map_err(|error| guidance_failure(TOOL, None, &error))?;
        Ok(present(&query, found))
    }
}

/// Requête validée du port, ou premier argument refusé.
fn query_of(input: &SearchServicePublicInput) -> Result<GuidanceQuery, AppError> {
    let criterion = match (
        input.query.as_deref(),
        input.legifrance_id.as_deref(),
        input.cited_article.as_deref(),
    ) {
        (None, None, None) => return Err(messages::invalid_argument(CRITERIA_REQUIRED)),
        (_, Some(_), Some(_)) => return Err(messages::invalid_argument(REVERSE_FILTERS_CONFLICT)),
        (Some(raw), None, None) => GuidanceCriterion::Text(
            GuidanceTerms::parse(raw).map_err(|error| messages::domain(TOOL, &error))?,
        ),
        (raw_query, Some(raw_id), None) => {
            let terms = optional_terms(raw_query)?;
            let id = AnyId::parse(raw_id)
                .map_err(|error| messages::domain_arg(TOOL, Some("legifrance_id"), &error))?;
            GuidanceCriterion::Reverse { target: ReverseTarget::LegifranceId(id), terms }
        }
        (raw_query, None, Some(raw_article)) => {
            let terms = optional_terms(raw_query)?;
            let article =
                ArticleQuery::parse(raw_article).map_err(|error| messages::domain(TOOL, &error))?;
            GuidanceCriterion::Reverse { target: ReverseTarget::CitedArticle(article), terms }
        }
    };
    let audience = audience_of(input.audience.as_deref())?;
    let page_size = page_size_of(input.page_size)?;
    let page: NonZeroU32 = page_of(input.page)?;
    Ok(GuidanceQuery { criterion, audience, page, page_size })
}

/// Analyse `query` quand elle sert d'affinage facultatif d'une recherche inverse : une chaîne
/// vide ou blanche n'émet pas le message contradictoire « `query` is required ».
fn optional_terms(raw: Option<&str>) -> Result<Option<GuidanceTerms>, AppError> {
    let Some(raw) = raw else { return Ok(None) };
    GuidanceTerms::parse(raw).map(Some).map_err(|error| match error {
        DomainError::EmptyQuery => messages::invalid_argument(OPTIONAL_QUERY_EMPTY),
        other => messages::domain(TOOL, &other),
    })
}

/// `audience` : `particuliers` par défaut, insensible à la casse et aux espaces de bord.
fn audience_of(value: Option<&str>) -> Result<AudienceFilter, AppError> {
    let Some(value) = value else { return Ok(AudienceFilter::default()) };
    AudienceFilter::parse(value)
        .ok_or_else(|| messages::not_one_of("audience", value, &AudienceFilter::NAMES))
}

/// `page_size` : 10 par défaut, de 1 à [`PAGE_SIZE_MAX`].
fn page_size_of(value: Option<i64>) -> Result<PageSize, AppError> {
    let Some(value) = value else { return Ok(PageSize::DEFAULT) };
    u32::try_from(value)
        .ok()
        .filter(|size| *size <= PAGE_SIZE_MAX)
        .and_then(|size| PageSize::new(size).ok())
        .ok_or_else(|| {
            messages::out_of_range(
                "page_size",
                value,
                i64::from(PageSize::MIN),
                i64::from(PAGE_SIZE_MAX),
            )
        })
}

/// La réponse du port si elle est conforme : pas plus de résultats que demandé, tous d'un public
/// cherché.
fn conforming(query: &GuidanceQuery, found: GuidanceFound) -> Result<GuidanceFound, GuidanceError> {
    let asked = usize::try_from(query.page_size.get()).unwrap_or(usize::MAX);
    if found.page.hits.len() > asked {
        return Err(GuidanceError::Decode { detail: TOO_MANY_HITS.to_owned() });
    }
    let searched = query.audience.audiences();
    if found.page.hits.iter().any(|hit| !searched.contains(&hit.audience)) {
        return Err(GuidanceError::Decode { detail: FOREIGN_AUDIENCE.to_owned() });
    }
    Ok(found)
}

/// Met la page du port en forme : suite, archives, note, plafond de réponse.
fn present(query: &GuidanceQuery, found: GuidanceFound) -> SearchServicePublicOutput {
    let GuidanceFound { page, files: dated } = found;
    let date_of = |audience| {
        dated.iter().find(|file| file.audience == audience).and_then(|file| file.last_modified)
    };
    let files = query
        .audience
        .audiences()
        .iter()
        .map(|&audience| ArchiveFile { audience, last_modified: date_of(audience) })
        .collect();
    let empty = page.total == 0 && page.hits.is_empty();
    let empty_note = match query.criterion {
        GuidanceCriterion::Text(_) => NO_MATCH_NOTE,
        GuidanceCriterion::Reverse { .. } => NO_REVERSE_MATCH_NOTE,
    };
    let mut output = SearchServicePublicOutput {
        audience: query.audience,
        total: page.total,
        page: query.page.get(),
        has_more: has_more(query.page, query.page_size, page.total),
        hits: page.hits,
        files,
        note: empty.then(|| empty_note.to_owned()),
    };
    fit_under_target(&mut output);
    output
}

/// Raccourcit des titres, en partant du dernier résultat, jusqu'à ce que la taille de `output`
/// passe sous la cible (05 §6.4).
fn fit_under_target(output: &mut SearchServicePublicOutput) {
    let fixed = envelope_cost(output)
        .saturating_add(GUIDANCE_CONSTANTS_RESERVE_CHARS)
        .saturating_add(DEGRADE_NOTE_RESERVE);
    let over = |hits: &[GuidanceHit]| {
        fixed.saturating_add(page_cost(hits)) > ResponseBudget::ESTIMATE_TARGET_CHARS
    };
    let shortened = strip_from_end(&mut output.hits, over, shorten_title);
    let unplaced = strip_from_end(&mut output.hits, over, drop_path);
    let titles = (shortened > 0).then(|| titles_note(shortened));
    let paths = (unplaced > 0).then(|| paths_note(unplaced));
    output.note = join_notes([output.note.take(), titles, paths]);
}

/// Retire le chemin du résultat ; vrai s'il en avait un.
fn drop_path(hit: &mut GuidanceHit) -> bool {
    !std::mem::take(&mut hit.path).is_empty()
}

/// Note des chemins retirés : leur nombre, et où les lire.
fn paths_note(count: usize) -> String {
    let subject = if count == 1 {
        "The path of 1 hit was".to_owned()
    } else {
        format!("The paths of {count} hits were")
    };
    format!(
        "{subject} left out to keep the response under 45,000 characters; \
         fr_get_service_public gives the path of a page."
    )
}

/// Coupe le titre du résultat à [`TITLE_SHORT_CHARS`] caractères, `…` compris ; vrai s'il était
/// plus long.
fn shorten_title(hit: &mut GuidanceHit) -> bool {
    let long = hit.title.chars().count() > TITLE_SHORT_CHARS;
    if long {
        let kept = messages::clip(&hit.title, TITLE_SHORT_CHARS.saturating_sub(1));
        hit.title = format!("{kept}…");
    }
    long
}

/// Note des titres raccourcis : leur nombre, et comment les lire en entier.
fn titles_note(count: usize) -> String {
    let subject = if count == 1 {
        "1 long title was".to_owned()
    } else {
        format!("{count} long titles were")
    };
    format!(
        "{subject} shortened to keep the response under 45,000 characters; use a smaller \
         page_size, or fr_get_service_public, to get them whole."
    )
}

/// Longueur du JSON compact de l'enveloppe, `hits` vide et sans les champs constants de la vue :
/// `total`, `page`, `has_more`, `hits`, plus `note` quand elle est présente.
fn envelope_cost(output: &SearchServicePublicOutput) -> usize {
    let mut json = JsonObject::default();
    json.raw("total", digits(output.total));
    json.raw("page", digits(u64::from(output.page)));
    json.raw("has_more", if output.has_more { 4 } else { 5 });
    json.raw("hits", 2);
    json.optional_text("note", output.note.as_deref());
    json.total()
}

/// Longueur du JSON compact des résultats, sans les crochets de la liste : leurs objets et les
/// virgules qui les séparent.
fn page_cost(hits: &[GuidanceHit]) -> usize {
    hits.iter()
        .map(hit_cost)
        .fold(0, usize::saturating_add)
        .saturating_add(hits.len().saturating_sub(1))
}

/// Longueur du JSON compact d'un résultat, telle que la vue l'écrit : `id`, `audience`, `kind`,
/// `title` et `source_url` toujours ; `path` s'il n'est pas vide, `updated` s'il est connu,
/// `match_kind` et `matched_range` sur une recherche inverse.
fn hit_cost(hit: &GuidanceHit) -> usize {
    let mut json = JsonObject::default();
    json.text("id", hit.id.as_str());
    json.text("audience", hit.audience.name());
    json.text("kind", hit.kind.as_str());
    json.text("title", &hit.title);
    json.optional_texts("path", &hit.path);
    if hit.updated.is_some() {
        json.raw("updated", ISO_DATE_CHARS.saturating_add(2));
    }
    json.text("source_url", hit.source_url.as_str());
    json.optional_text("match_kind", hit.match_kind.map(ReverseMatchKind::as_str));
    json.optional_text("matched_range", hit.matched_range.as_deref());
    json.total()
}

#[cfg(test)]
mod tests {
    use lf_domain::guidance::{Audience, MENU_DEPTH_MAX, MENU_TITLE_MAX_CHARS};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        audited::AuditMetric,
        error::{ErrorCode, UpstreamCause},
        testing::{
            FakeGuidance, GuidanceRequest,
            fixtures::service_public::{archive_date, file, found, hit, query},
        },
    };

    fn words(query: &str) -> SearchServicePublicInput {
        SearchServicePublicInput { query: Some(query.to_owned()), ..Default::default() }
    }

    async fn run(
        input: SearchServicePublicInput,
        response: Result<GuidanceFound, GuidanceError>,
    ) -> (Result<SearchServicePublicOutput, AppError>, FakeGuidance) {
        let guidance = FakeGuidance::new();
        guidance.push_search(response);
        let result = SearchServicePublicUseCase::new(&guidance).execute(input).await;
        (result, guidance)
    }

    /// `count` résultats Particuliers, de numéros F1, F2…, tous de titre `title`.
    fn hits(count: u32, title: &str) -> Vec<GuidanceHit> {
        (1..=count).map(|n| hit(Audience::Particuliers, &format!("F{n}"), title)).collect()
    }

    #[tokio::test]
    async fn a_search_returns_the_page_with_the_archive_of_each_audience() {
        let all = SearchServicePublicInput {
            audience: Some(" ALL ".to_owned()),
            page_size: Some(2),
            ..words("compte bancaire")
        };
        let page = vec![
            hit(Audience::Particuliers, "F1437", "Compte bancaire"),
            hit(Audience::Entreprendre, "F31901", "Compte professionnel"),
        ];
        // Le port rend les archives dans un autre ordre, et une de trop : seules comptent les
        // dates des publics cherchés.
        let mut response = found(AudienceFilter::All, 3, page.clone());
        response.files.reverse();
        let (output, guidance) = run(all, Ok(response)).await;
        let output = output.unwrap();
        assert_eq!(
            output,
            SearchServicePublicOutput {
                audience: AudienceFilter::All,
                total: 3,
                page: 1,
                has_more: true,
                hits: page,
                files: vec![file(Audience::Particuliers), file(Audience::Entreprendre)],
                note: None,
            }
        );
        assert_eq!(output.output_count_or_size(), 2);
        let sent = GuidanceQuery {
            page_size: PageSize::new(2).unwrap(),
            ..query("compte bancaire", AudienceFilter::All)
        };
        assert_eq!(guidance.seen_requests(), [GuidanceRequest::Search(sent)]);
    }

    #[tokio::test]
    async fn particuliers_is_the_default_audience_and_a_missing_date_stays_unknown() {
        let mut response = found(AudienceFilter::All, 0, Vec::new());
        response.files.retain(|archive| archive.audience == Audience::Entreprendre);
        let (output, guidance) = run(words("logement"), Ok(response)).await;
        let output = output.unwrap();
        assert_eq!(output.audience, AudienceFilter::Particuliers);
        assert_eq!(
            output.files,
            [ArchiveFile { audience: Audience::Particuliers, last_modified: None }]
        );
        assert_eq!(
            guidance.seen_requests(),
            [GuidanceRequest::Search(query("logement", AudienceFilter::Particuliers))]
        );
        assert_eq!(archive_date().to_rfc3339(), "2026-11-24T14:26:09+00:00");
    }

    #[tokio::test]
    async fn no_match_says_what_the_search_reads_and_what_to_try() {
        let (output, _) =
            run(words("zzz"), Ok(found(AudienceFilter::Particuliers, 0, Vec::new()))).await;
        let output = output.unwrap();
        assert_eq!((output.total, output.has_more), (0, false));
        assert_eq!(output.note.as_deref(), Some(NO_MATCH_NOTE));
        // Une page vide au-delà de la fin d'une recherche qui a des résultats n'a pas de note.
        let beyond = SearchServicePublicInput { page: Some(9), ..words("compte") };
        let (output, guidance) =
            run(beyond, Ok(found(AudienceFilter::Particuliers, 4, Vec::new()))).await;
        let output = output.unwrap();
        assert_eq!((output.total, output.page, output.has_more, output.note), (4, 9, false, None));
        assert_eq!(guidance.calls(), 1);
    }

    #[tokio::test]
    async fn arguments_are_checked_in_order_before_any_call() {
        let without_words = messages::domain(TOOL, &GuidanceTerms::parse("?!").unwrap_err());
        let bad_id =
            messages::domain_arg(TOOL, Some("legifrance_id"), &AnyId::parse("BAD").unwrap_err());
        let bad_article = messages::domain(TOOL, &ArticleQuery::parse("article 9").unwrap_err());
        let rows = [
            (SearchServicePublicInput::default(), CRITERIA_REQUIRED),
            (
                SearchServicePublicInput {
                    legifrance_id: Some("LEGIARTI000025938454".to_owned()),
                    cited_article: Some("Code civil, art. 1240".to_owned()),
                    ..Default::default()
                },
                REVERSE_FILTERS_CONFLICT,
            ),
            (words(""), "query is required."),
            (words(" ?! "), without_words.message()),
            (
                SearchServicePublicInput {
                    query: Some("   ".to_owned()),
                    legifrance_id: Some("LEGIARTI000025938454".to_owned()),
                    ..Default::default()
                },
                OPTIONAL_QUERY_EMPTY,
            ),
            (
                SearchServicePublicInput {
                    query: Some("?!".to_owned()),
                    cited_article: Some("Code civil, art. 1240".to_owned()),
                    ..Default::default()
                },
                without_words.message(),
            ),
            (
                SearchServicePublicInput {
                    legifrance_id: Some("BAD".to_owned()),
                    audience: Some("inconnu".to_owned()),
                    ..Default::default()
                },
                bad_id.message(),
            ),
            (
                SearchServicePublicInput {
                    cited_article: Some("article 9".to_owned()),
                    audience: Some("inconnu".to_owned()),
                    ..Default::default()
                },
                bad_article.message(),
            ),
            (
                SearchServicePublicInput {
                    audience: Some("associations".to_owned()),
                    page_size: Some(0),
                    ..words("aide")
                },
                "audience='associations' must be one of ['all', 'entreprendre', 'particuliers'].",
            ),
            (
                SearchServicePublicInput { page_size: Some(51), page: Some(0), ..words("aide") },
                "page_size=51 out of range (1..50).",
            ),
            (
                SearchServicePublicInput { page_size: Some(0), ..words("aide") },
                "page_size=0 out of range (1..50).",
            ),
            (
                SearchServicePublicInput { page_size: Some(-3), ..words("aide") },
                "page_size=-3 out of range (1..50).",
            ),
            (
                SearchServicePublicInput { page: Some(0), ..words("aide") },
                "page=0 out of range (1..).",
            ),
        ];
        for (input, message) in rows {
            let guidance = FakeGuidance::new();
            let error =
                SearchServicePublicUseCase::new(&guidance).execute(input).await.unwrap_err();
            assert_eq!((error.code(), error.message()), (Some(ErrorCode::InvalidArg), message));
            assert_eq!(guidance.calls(), 0);
        }
    }

    #[tokio::test]
    async fn reverse_lookups_forward_their_target_optional_terms_and_empty_note() {
        // 1. Par `legifrance_id` seul.
        let by_id = SearchServicePublicInput {
            legifrance_id: Some(" legiarti000025938454 ".to_owned()),
            ..Default::default()
        };
        let (output, guidance) =
            run(by_id, Ok(found(AudienceFilter::Particuliers, 0, Vec::new()))).await;
        let output = output.unwrap();
        assert_eq!(output.note.as_deref(), Some(NO_REVERSE_MATCH_NOTE));
        assert_eq!(
            guidance.seen_requests(),
            [GuidanceRequest::Search(GuidanceQuery {
                criterion: GuidanceCriterion::Reverse {
                    target: ReverseTarget::LegifranceId(
                        AnyId::parse("LEGIARTI000025938454").unwrap(),
                    ),
                    terms: None,
                },
                audience: AudienceFilter::Particuliers,
                page: NonZeroU32::MIN,
                page_size: PageSize::DEFAULT,
            })]
        );

        // 2. Par `legifrance_id` + affinage `query`.
        let by_id_narrowed = SearchServicePublicInput {
            query: Some("saisie".to_owned()),
            legifrance_id: Some("LEGIARTI000025938454".to_owned()),
            ..Default::default()
        };
        let (output, guidance) =
            run(by_id_narrowed, Ok(found(AudienceFilter::Particuliers, 0, Vec::new()))).await;
        assert_eq!(output.unwrap().note.as_deref(), Some(NO_REVERSE_MATCH_NOTE));
        assert_eq!(
            guidance.seen_requests(),
            [GuidanceRequest::Search(GuidanceQuery {
                criterion: GuidanceCriterion::Reverse {
                    target: ReverseTarget::LegifranceId(
                        AnyId::parse("LEGIARTI000025938454").unwrap(),
                    ),
                    terms: Some(GuidanceTerms::parse("saisie").unwrap()),
                },
                audience: AudienceFilter::Particuliers,
                page: NonZeroU32::MIN,
                page_size: PageSize::DEFAULT,
            })]
        );

        // 3. Par `cited_article` + affinage `query`.
        let by_article = SearchServicePublicInput {
            query: Some("saisie".to_owned()),
            cited_article: Some("Code civil, art. 1240".to_owned()),
            audience: Some("all".to_owned()),
            ..Default::default()
        };
        let (output, guidance) =
            run(by_article, Ok(found(AudienceFilter::All, 0, Vec::new()))).await;
        assert_eq!(output.unwrap().note.as_deref(), Some(NO_REVERSE_MATCH_NOTE));
        assert_eq!(
            guidance.seen_requests(),
            [GuidanceRequest::Search(GuidanceQuery {
                criterion: GuidanceCriterion::Reverse {
                    target: ReverseTarget::CitedArticle(
                        ArticleQuery::parse("Code civil, art. 1240").unwrap(),
                    ),
                    terms: Some(GuidanceTerms::parse("saisie").unwrap()),
                },
                audience: AudienceFilter::All,
                page: NonZeroU32::MIN,
                page_size: PageSize::DEFAULT,
            })]
        );
    }

    #[tokio::test]
    async fn the_page_size_bounds_are_accepted() {
        for size in [1, 50] {
            let input = SearchServicePublicInput { page_size: Some(size), ..words("aide") };
            let (output, guidance) =
                run(input, Ok(found(AudienceFilter::Particuliers, 0, Vec::new()))).await;
            assert!(output.is_ok());
            let page_size = PageSize::new(u32::try_from(size).unwrap()).unwrap();
            let sent = GuidanceQuery { page_size, ..query("aide", AudienceFilter::Particuliers) };
            assert_eq!(guidance.seen_requests(), [GuidanceRequest::Search(sent)]);
        }
    }

    #[tokio::test]
    async fn a_page_longer_than_asked_or_from_another_audience_is_refused() {
        let long = SearchServicePublicInput { page_size: Some(1), ..words("compte") };
        let (error, _) =
            run(long, Ok(found(AudienceFilter::Particuliers, 2, hits(2, "Compte")))).await;
        let foreign = vec![hit(Audience::Entreprendre, "F31901", "Compte")];
        let (other, _) =
            run(words("compte"), Ok(found(AudienceFilter::Particuliers, 1, foreign))).await;
        for error in [error.unwrap_err(), other.unwrap_err()] {
            assert_eq!(error.code(), Some(ErrorCode::UpstreamError));
            assert_eq!(error.cause(), Some(UpstreamCause::Decode));
            assert_eq!(error.message(), "the Service-Public archive could not be read; report it.");
        }
    }

    #[tokio::test]
    async fn port_errors_are_translated_without_the_search_words() {
        let (error, _) = run(words("allocation logement"), Err(GuidanceError::Downloading)).await;
        let error = error.unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::UpstreamError));
        assert_eq!(
            error.message(),
            "Service-Public archive is still downloading; retry in a minute."
        );
        assert!(!error.message().contains("logement"));
        let (error, _) = run(words("aide"), Err(GuidanceError::Disabled)).await;
        assert_eq!(error.unwrap_err().code(), Some(ErrorCode::ConfigError));
    }

    /// Le pire cas : 50 résultats aux titres de 1 000 guillemets (2 000 caractères une fois
    /// échappés). Les derniers titres sont raccourcis jusqu'à tenir sous la cible ; aucun résultat
    /// n'est retiré.
    #[tokio::test]
    async fn the_worst_page_fits_once_its_titles_and_paths_are_cut() {
        let title = "\"".repeat(1_000);
        let worst_path = vec!["\"".repeat(MENU_TITLE_MAX_CHARS); MENU_DEPTH_MAX];
        let page = hits(50, &title)
            .into_iter()
            .map(|hit| GuidanceHit { path: worst_path.clone(), ..hit })
            .collect();
        let input = SearchServicePublicInput { page_size: Some(50), ..words("aide") };
        let response = found(AudienceFilter::Particuliers, 9_999, page);
        let (output, _) = run(input, Ok(response)).await;
        let output = output.unwrap();
        assert_eq!(output.hits.len(), 50);
        // Tous les titres raccourcis d'abord, puis les chemins des derniers résultats retirés.
        assert!(output.hits.iter().all(|hit| hit.title.chars().count() == TITLE_SHORT_CHARS));
        let unplaced = output.hits.iter().filter(|hit| hit.path.is_empty()).count();
        assert!(unplaced > 0 && unplaced < 50, "{unplaced}");
        for (index, hit) in output.hits.iter().enumerate() {
            assert_eq!(hit.path.is_empty(), index >= 50 - unplaced);
        }
        let size =
            envelope_cost(&output) + page_cost(&output.hits) + GUIDANCE_CONSTANTS_RESERVE_CHARS;
        assert!(size <= ResponseBudget::ESTIMATE_TARGET_CHARS, "{size}");
        assert_eq!(output.note, Some(format!("{} {}", titles_note(50), paths_note(unplaced))));
    }

    /// Une page de titres longs, aux chemins de taille réelle (147 caractères au plus, mesure du
    /// 2026-11-24) : seuls des titres sont raccourcis, aucun chemin n'est retiré.
    #[tokio::test]
    async fn real_sized_paths_are_kept_whole() {
        let real_path = vec!["a".repeat(60), "b".repeat(40), "c".repeat(47)];
        let page = hits(50, &"\"".repeat(1_000))
            .into_iter()
            .map(|hit| GuidanceHit { path: real_path.clone(), ..hit })
            .collect();
        let input = SearchServicePublicInput { page_size: Some(50), ..words("aide") };
        let (output, _) = run(input, Ok(found(AudienceFilter::Particuliers, 50, page))).await;
        let output = output.unwrap();
        assert!(output.hits.iter().all(|hit| hit.path == real_path));
        let shortened = output.hits.iter().filter(|hit| hit.title.ends_with('…')).count();
        assert_eq!(output.note, Some(titles_note(shortened)));
    }

    #[test]
    fn one_hit_without_its_path_is_named_in_the_singular() {
        assert_eq!(
            paths_note(1),
            "The path of 1 hit was left out to keep the response under 45,000 characters; \
             fr_get_service_public gives the path of a page."
        );
        assert!(paths_note(3).starts_with("The paths of 3 hits were left out"));
    }

    /// Seuls les derniers titres sont raccourcis, et un titre court n'est pas compté.
    #[tokio::test]
    async fn only_the_last_long_titles_are_shortened() {
        let long = "a".repeat(1_000);
        let mut page = hits(40, &long);
        page.push(hit(Audience::Particuliers, "F99", "Court"));
        let input = SearchServicePublicInput { page_size: Some(50), ..words("aide") };
        let (output, _) = run(input, Ok(found(AudienceFilter::Particuliers, 41, page))).await;
        let output = output.unwrap();
        let shortened = output.hits.iter().filter(|hit| hit.title.ends_with('…')).count();
        assert!(shortened > 1 && shortened < 40, "{shortened}");
        assert_eq!(output.hits[0].title, long);
        assert_eq!(output.hits[40].title, "Court");
        assert_eq!(
            output.note,
            Some(format!(
                "{shortened} long titles were shortened to keep the response under 45,000 \
                 characters; use a smaller page_size, or fr_get_service_public, to get them whole."
            ))
        );
        let size =
            envelope_cost(&output) + page_cost(&output.hits) + GUIDANCE_CONSTANTS_RESERVE_CHARS;
        assert!(size <= ResponseBudget::ESTIMATE_TARGET_CHARS, "{size}");
    }

    /// L'enveloppe compte le JSON compact de ses champs, la note comprise.
    #[test]
    fn the_envelope_costs_its_compact_json() {
        let output = SearchServicePublicOutput {
            audience: AudienceFilter::Particuliers,
            total: 123,
            page: 2,
            has_more: false,
            hits: Vec::new(),
            files: Vec::new(),
            note: None,
        };
        let json = r#"{"total":123,"page":2,"has_more":false,"hits":[]}"#;
        assert_eq!(envelope_cost(&output), json.chars().count());
        let noted = SearchServicePublicOutput {
            has_more: true,
            note: Some("Un \"mot\"".to_owned()),
            ..output
        };
        let json = r#"{"total":123,"page":2,"has_more":true,"hits":[],"note":"Un \"mot\""}"#;
        assert_eq!(envelope_cost(&noted), json.chars().count());
    }

    /// Un titre d'exactement 120 caractères n'est pas long : il reste entier.
    #[test]
    fn a_title_of_exactly_the_short_length_is_kept() {
        let exact = "a".repeat(TITLE_SHORT_CHARS);
        let mut kept = hit(Audience::Particuliers, "F1", &exact);
        assert!(!shorten_title(&mut kept));
        assert_eq!(kept.title, exact);
        let mut cut = hit(Audience::Particuliers, "F1", &format!("{exact}b"));
        assert!(shorten_title(&mut cut));
        assert_eq!(cut.title, format!("{}…", "a".repeat(TITLE_SHORT_CHARS - 1)));
    }

    /// Une page juste à la cible se rend entière ; un caractère de plus raccourcit le dernier
    /// titre.
    #[test]
    fn a_page_exactly_at_the_target_is_kept_whole() {
        let page_with = |last: usize| {
            let mut page = hits(30, &"a".repeat(1_000));
            page.push(hit(Audience::Particuliers, "F99", &"b".repeat(last)));
            SearchServicePublicOutput {
                audience: AudienceFilter::Particuliers,
                total: 31,
                page: 1,
                has_more: false,
                hits: page,
                files: Vec::new(),
                note: None,
            }
        };
        let probe = page_with(200);
        let fixed = envelope_cost(&probe) + GUIDANCE_CONSTANTS_RESERVE_CHARS + DEGRADE_NOTE_RESERVE;
        let last = 200 + ResponseBudget::ESTIMATE_TARGET_CHARS - fixed - page_cost(&probe.hits);
        let mut exact = page_with(last);
        fit_under_target(&mut exact);
        assert_eq!(exact.note, None);
        assert_eq!(exact.hits[30].title.chars().count(), last);
        let mut over = page_with(last + 1);
        fit_under_target(&mut over);
        assert_eq!(over.note, Some(titles_note(1)));
    }

    #[test]
    fn one_shortened_title_is_named_in_the_singular() {
        assert_eq!(
            titles_note(1),
            "1 long title was shortened to keep the response under 45,000 characters; use a \
             smaller page_size, or fr_get_service_public, to get them whole."
        );
    }

    /// La taille calculée est celle du JSON compact que la vue écrira pour un résultat.
    #[test]
    fn a_hit_costs_its_compact_json() {
        let dated = hit(Audience::Entreprendre, "F31901", "Compte \"pro\"");
        let json = format!(
            r#"{{"id":"F31901","audience":"entreprendre","kind":"sheet","title":"Compte \"pro\"","path":["Argent","Banque","Compte bancaire"],"updated":"2026-04-01","source_url":"{}"}}"#,
            dated.source_url
        );
        assert_eq!(hit_cost(&dated), json.chars().count());
        let undated = GuidanceHit { updated: None, ..dated.clone() };
        assert_eq!(hit_cost(&undated), json.chars().count() - r#","updated":"2026-04-01""#.len());
        let unplaced = GuidanceHit { path: Vec::new(), ..dated.clone() };
        let path = r#","path":["Argent","Banque","Compte bancaire"]"#;
        assert_eq!(hit_cost(&unplaced), json.chars().count() - path.len());
        let quoted = GuidanceHit { path: vec!["\"a\"".to_owned()], ..dated.clone() };
        assert_eq!(hit_cost(&quoted), hit_cost(&unplaced) + r#","path":["\"a\""]"#.len());
        let ranged = GuidanceHit {
            match_kind: Some(ReverseMatchKind::Range),
            matched_range: Some("Code civil, art. 1240 à 1244".to_owned()),
            ..dated
        };
        let reverse_tail =
            r#","match_kind":"range","matched_range":"Code civil, art. 1240 à 1244""#;
        assert_eq!(hit_cost(&ranged), json.chars().count() + reverse_tail.chars().count());
        assert_eq!(page_cost(&[]), 0);
    }
}
