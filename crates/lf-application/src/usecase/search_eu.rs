//! Cas d'usage de `fr_search_eu` (jalon MEU, ADR-0043) : recherche sur EUR-Lex, CJUE (CELLAR) et
//! CEDH (HUDOC).
//!
//! # Validation
//!
//! Sans réseau et dans l'ordre du schéma : `query` (requise, mots normalisés en NFC avec accents
//! conservés), `source` (`all` par défaut), `language` (`fr` par défaut), `date_from`, `date_to`,
//! ordre des dates, `page_size` (`1..=50`, défaut 10), `page` (`>= 1`), fenêtre atteignable
//! (`page * page_size <= EU_OFFSET_MAX`).
//!
//! # Plafond de réponse
//!
//! La taille de la page est calculée au caractère près, comme le JSON compact de la vue
//! `lf-adapter-mcp` l'écrira, plus [`EU_LAW_CONSTANTS_RESERVE_CHARS`] et la réserve de note ;
//! les titres trop longs sont raccourcis par la fin à `TITLE_SHORT_CHARS` (160) caractères sans
//! retirer aucun résultat ; si la page ne tient toujours pas, `invalid_arg` propose la plus grande
//! `page_size` qui tiendrait.

use std::num::NonZeroU32;

use lf_domain::{
    DomainError,
    date::{DateRange, VersionDate},
    eu::{
        EU_OFFSET_MAX, EU_PAGE_SIZE_MAX, EuEcli, EuLanguage, EuSearchHit, EuSearchPage,
        EuSearchQuery, EuSourceFilter, EuTerms,
    },
    search::PageSize,
};

use super::search::{
    DEGRADE_NOTE_RESERVE, JsonObject, digits, join_notes, largest_page_size, page_of,
};
use crate::{
    budget::{ResponseBudget, strip_from_end},
    error::AppError,
    failure::eu_law_failure,
    input::SearchEuInput,
    messages,
    output::search_eu::{EU_LAW_CONSTANTS_RESERVE_CHARS, SearchEuOutput},
    ports::{EuLawError, EuropeanLaw},
    tools::ToolName,
};

/// Outil que ce cas d'usage sert.
const TOOL: ToolName = ToolName::FR_SEARCH_EU;

/// Note d'une recherche CELLAR sans résultat.
pub(crate) const NO_MATCH_NOTE_CELLAR: &str = "No CELLAR result matches: CELLAR SPARQL searches \
     titles and metadata with accent-sensitive words (for example 'données', not 'donnees'). Try \
     fewer or accented words, language=\"en\", or pass a CELEX/ECLI id directly to fr_get_eu.";

/// Note d'une recherche HUDOC (CEDH) sans résultat.
pub(crate) const NO_MATCH_NOTE_HUDOC: &str = "No ECHR decision in HUDOC matches these terms. Try \
     broader terms, check date_from/date_to, switch language to \"en\", or pass an ECLI/HUDOC id \
     directly to fr_get_eu.";

/// Note d'une recherche multi-sources (`source="all"`) sans résultat.
pub(crate) const NO_MATCH_NOTE_ALL: &str = "No EUR-Lex, CJEU (CELLAR) or ECHR (HUDOC) result \
     matches: CELLAR searches titles with accent-sensitive words (for example 'données'). Try \
     fewer or accented words, language=\"en\", or pass a CELEX/ECLI/HUDOC id directly to \
     fr_get_eu.";

/// Note d'une recherche sans résultat, adaptée à `source`.
const fn no_match_note(source: EuSourceFilter) -> &'static str {
    match source {
        EuSourceFilter::EurLex | EuSourceFilter::Cjue => NO_MATCH_NOTE_CELLAR,
        EuSourceFilter::Cedh => NO_MATCH_NOTE_HUDOC,
        EuSourceFilter::All => NO_MATCH_NOTE_ALL,
    }
}

/// Détail de journal d'une page plus longue que demandé.
const TOO_MANY_HITS: &str = "more hits than the requested page_size";

/// Longueur, en caractères, d'un titre raccourci par le plafond de réponse, `…` compris.
pub(crate) const TITLE_SHORT_CHARS: usize = 160;

/// Longueur ISO d'une date rendue, `AAAA-MM-JJ`.
const ISO_DATE_CHARS: usize = 10;

/// Recherche dans le droit européen : validation, un appel au port, mise en forme et budget.
pub(crate) struct SearchEuUseCase<'a, E: EuropeanLaw> {
    eu_law: &'a E,
}

impl<'a, E: EuropeanLaw> SearchEuUseCase<'a, E> {
    /// Cas d'usage qui interroge `eu_law`.
    pub(crate) fn new(eu_law: &'a E) -> Self {
        Self { eu_law }
    }

    /// Valide `input`, interroge le port et met la page en forme.
    ///
    /// # Errors
    ///
    /// `invalid_arg` pour tout argument refusé ou si la page ne tient pas sous le plafond ;
    /// `upstream_error` pour une page plus longue que demandé ; sinon l'erreur du port, traduite
    /// par [`eu_law_failure`].
    pub(crate) async fn execute(&self, input: SearchEuInput) -> Result<SearchEuOutput, AppError> {
        let query = query_of(&input)?;
        let page =
            self.eu_law.search(&query).await.map_err(|error| eu_law_failure(TOOL, None, &error))?;
        present(&query, page)
    }
}

/// Requête validée du port, ou premier argument refusé.
fn query_of(input: &SearchEuInput) -> Result<EuSearchQuery, AppError> {
    let raw_query = input.query.as_deref().ok_or_else(|| messages::required("query"))?;
    let terms = EuTerms::parse(raw_query).map_err(|error| messages::domain(TOOL, &error))?;
    let source = match input.source.as_deref() {
        Some(raw) => EuSourceFilter::parse(raw).map_err(|error| messages::domain(TOOL, &error))?,
        None => EuSourceFilter::default(),
    };
    let language = match input.language.as_deref() {
        Some(raw) => EuLanguage::parse(raw).map_err(|error| messages::domain(TOOL, &error))?,
        None => EuLanguage::default(),
    };
    let date_from = date_of("date_from", input.date_from.as_deref())?;
    let date_to = date_of("date_to", input.date_to.as_deref())?;
    DateRange::new(date_from, date_to).map_err(|error| messages::domain(TOOL, &error))?;
    let page_size = page_size_of(input.page_size)?;
    let page = page_of(input.page)?;
    let end = u64::from(page.get()).saturating_mul(u64::from(page_size.get()));
    if end > u64::from(EU_OFFSET_MAX) {
        return Err(messages::domain(
            TOOL,
            &DomainError::PageBeyondReach {
                page: page.get(),
                page_size: page_size.get(),
                max: u64::from(EU_OFFSET_MAX),
            },
        ));
    }
    Ok(EuSearchQuery {
        terms,
        source,
        language,
        date_from: date_from.map(VersionDate::as_civil),
        date_to: date_to.map(VersionDate::as_civil),
        page,
        page_size,
    })
}

/// Date `AAAA-MM-JJ` de l'argument `name`.
fn date_of(name: &'static str, value: Option<&str>) -> Result<Option<VersionDate>, AppError> {
    value
        .map(|raw| {
            VersionDate::parse(raw).map_err(|error| messages::domain_arg(TOOL, Some(name), &error))
        })
        .transpose()
}

/// `page_size` : 10 par défaut, de 1 à [`EU_PAGE_SIZE_MAX`] (50).
fn page_size_of(value: Option<i64>) -> Result<NonZeroU32, AppError> {
    let Some(value) = value else {
        return Ok(NonZeroU32::new(PageSize::DEFAULT.get()).unwrap_or(NonZeroU32::MIN));
    };
    u32::try_from(value)
        .ok()
        .filter(|&size| (1..=EU_PAGE_SIZE_MAX).contains(&size))
        .and_then(NonZeroU32::new)
        .ok_or_else(|| messages::out_of_range("page_size", value, 1, i64::from(EU_PAGE_SIZE_MAX)))
}

/// Met la page du port en forme : contrôle du nombre de hits, notes et budget.
fn present(query: &EuSearchQuery, page: EuSearchPage) -> Result<SearchEuOutput, AppError> {
    let asked = usize::try_from(query.page_size.get()).unwrap_or(usize::MAX);
    if page.hits.len() > asked {
        let error = EuLawError::Decode { detail: TOO_MANY_HITS.to_owned() };
        return Err(eu_law_failure(TOOL, None, &error));
    }
    let next_end = u64::from(query.page.get().saturating_add(1))
        .saturating_mul(u64::from(query.page_size.get()));
    let has_more = page.has_more && next_end <= u64::from(EU_OFFSET_MAX);
    let no_match = (page.hits.is_empty() && page.note.is_none())
        .then(|| no_match_note(query.source).to_owned());
    let note = join_notes([page.note, no_match]);
    let mut output = SearchEuOutput {
        total: page.total,
        page: query.page.get(),
        has_more,
        source: query.source,
        language: query.language,
        hits: page.hits,
        note,
    };
    fit_under_target(&mut output, query.page_size)?;
    Ok(output)
}

/// Raccourcit des titres jusqu'à passer sous la cible (42 000 car.), ou refuse la page.
fn fit_under_target(output: &mut SearchEuOutput, requested: NonZeroU32) -> Result<(), AppError> {
    let fixed = envelope_cost(output)
        .saturating_add(EU_LAW_CONSTANTS_RESERVE_CHARS)
        .saturating_add(DEGRADE_NOTE_RESERVE);
    let over = |hits: &[EuSearchHit]| {
        fixed.saturating_add(page_cost(hits)) > ResponseBudget::ESTIMATE_TARGET_CHARS
    };
    let shortened = strip_from_end(&mut output.hits, over, shorten_title);
    if over(&output.hits) {
        let largest = largest_page_size(&output.hits, fixed, hit_cost);
        return Err(messages::invalid_argument(format!(
            "page_size={} would exceed the 45,000-character response cap for this query; use \
             page_size <= {largest}.",
            requested.get()
        )));
    }
    let titles = (shortened > 0).then(|| titles_note(shortened));
    output.note = join_notes([output.note.take(), titles]);
    Ok(())
}

/// Coupe le titre du résultat à [`TITLE_SHORT_CHARS`] caractères, `…` compris ; vrai s'il était
/// plus long.
fn shorten_title(hit: &mut EuSearchHit) -> bool {
    let long = hit.title.chars().count() > TITLE_SHORT_CHARS;
    if long {
        let kept = messages::clip(&hit.title, TITLE_SHORT_CHARS.saturating_sub(1));
        hit.title = format!("{kept}…");
    }
    long
}

/// Note des titres raccourcis.
fn titles_note(count: usize) -> String {
    let subject = if count == 1 {
        "1 long title was".to_owned()
    } else {
        format!("{count} long titles were")
    };
    format!(
        "{subject} shortened to keep the response under 45,000 characters; use a smaller \
         page_size, or fr_get_eu, to get them whole."
    )
}

/// Longueur du JSON compact de l'enveloppe, `hits` vide et sans les champs constants de la vue.
fn envelope_cost(output: &SearchEuOutput) -> usize {
    let mut json = JsonObject::default();
    if let Some(total) = output.total {
        json.raw("total", digits(total));
    }
    json.raw("page", digits(u64::from(output.page)));
    json.raw("has_more", if output.has_more { 4 } else { 5 });
    json.raw("source", output.source.as_str().len().saturating_add(2));
    json.raw("language", output.language.as_str().len().saturating_add(2));
    json.raw("hits", 2);
    json.optional_text("note", output.note.as_deref());
    json.total()
}

/// Longueur du JSON compact des résultats, sans les crochets de la liste.
fn page_cost(hits: &[EuSearchHit]) -> usize {
    hits.iter()
        .map(hit_cost)
        .fold(0, usize::saturating_add)
        .saturating_add(hits.len().saturating_sub(1))
}

/// Longueur du JSON compact d'un résultat, telle que la vue l'écrit.
fn hit_cost(hit: &EuSearchHit) -> usize {
    let mut json = JsonObject::default();
    json.text("id", &hit.id.canonical());
    json.raw("source", hit.source.as_str().len().saturating_add(2));
    json.raw("kind", hit.kind.as_str().len().saturating_add(2));
    json.text("title", &hit.title);
    if hit.date.is_some() {
        json.raw("date", ISO_DATE_CHARS.saturating_add(2));
    }
    json.optional_text("ecli", hit.ecli.as_ref().map(EuEcli::as_str));
    json.raw("language", hit.language.as_str().len().saturating_add(2));
    json.text("citation", &hit.citation);
    json.text("source_url", hit.source_url.as_str());
    json.total()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        audited::AuditMetric,
        error::{ErrorCode, UpstreamCause},
        testing::{EuLawRequest, FakeEuropeanLaw, fixtures::eu},
    };

    fn text(query: &str) -> SearchEuInput {
        SearchEuInput { query: Some(query.to_owned()), ..SearchEuInput::default() }
    }

    async fn run(
        input: SearchEuInput,
        response: Result<EuSearchPage, EuLawError>,
    ) -> (Result<SearchEuOutput, AppError>, FakeEuropeanLaw) {
        let eu_law = FakeEuropeanLaw::new();
        eu_law.push_search(response);
        let result = SearchEuUseCase::new(&eu_law).execute(input).await;
        (result, eu_law)
    }

    async fn rejected(input: SearchEuInput) -> String {
        let (result, eu_law) = run(input, Ok(eu::page(Vec::new(), false, None))).await;
        let error = result.unwrap_err();
        assert_eq!((error.code(), eu_law.calls()), (Some(ErrorCode::InvalidArg), 0));
        error.message().to_owned()
    }

    #[tokio::test]
    async fn search_sends_validated_query_and_returns_page() {
        let input = SearchEuInput {
            query: Some("protection des données".to_owned()),
            source: Some("CJUE".to_owned()),
            language: Some("en".to_owned()),
            date_from: Some("2020-01-01".to_owned()),
            date_to: Some("2025-12-31".to_owned()),
            page: Some(2),
            page_size: Some(5),
        };
        let found = vec![eu::cjue_hit("Schrems II")];
        let (result, eu_law) = run(input, Ok(eu::page(found.clone(), true, None))).await;
        let output = result.unwrap();
        assert_eq!(output.page, 2);
        assert!(output.has_more);
        assert_eq!(output.source, EuSourceFilter::Cjue);
        assert_eq!(output.language, EuLanguage::En);
        assert_eq!(output.hits, found);
        assert_eq!(output.note, None);
        assert_eq!(output.output_count_or_size(), 1);
        assert_eq!(
            eu_law.seen_requests(),
            vec![EuLawRequest::Search(EuSearchQuery {
                terms: EuTerms::parse("protection des données").unwrap(),
                source: EuSourceFilter::Cjue,
                language: EuLanguage::En,
                date_from: lf_domain::date::CivilDate::new(2020, 1, 1),
                date_to: lf_domain::date::CivilDate::new(2025, 12, 31),
                page: NonZeroU32::new(2).unwrap(),
                page_size: NonZeroU32::new(5).unwrap(),
            })]
        );
    }

    #[tokio::test]
    async fn defaults_and_validation_order_before_any_call() {
        let mut input = SearchEuInput {
            query: None,
            source: Some("bad".to_owned()),
            language: Some("de".to_owned()),
            date_from: Some("bad".to_owned()),
            date_to: Some("bad".to_owned()),
            page: Some(0),
            page_size: Some(51),
        };
        assert_eq!(rejected(input.clone()).await, "query is required.");
        input.query = Some("!!!".to_owned());
        assert!(rejected(input.clone()).await.contains("no searchable word"));
        input.query = Some("a".repeat(201));
        assert!(rejected(input.clone()).await.contains("too long"));
        input.query = Some("RGPD".to_owned());
        assert!(rejected(input.clone()).await.contains("source='bad'"));
        input.source = None;
        assert!(rejected(input.clone()).await.contains("language='de'"));
        input.language = None;
        assert!(rejected(input.clone()).await.contains("date_from='bad'"));
        input.date_from = Some("2025-01-01".to_owned());
        assert!(rejected(input.clone()).await.contains("date_to='bad'"));
        input.date_to = Some("2020-01-01".to_owned());
        assert_eq!(
            rejected(input.clone()).await,
            "date_from=2025-01-01 is after date_to=2020-01-01."
        );
        input.date_to = Some("2026-01-01".to_owned());
        assert_eq!(rejected(input.clone()).await, "page_size=51 out of range (1..50).");
        input.page_size = Some(0);
        assert_eq!(rejected(input.clone()).await, "page_size=0 out of range (1..50).");
        input.page_size = Some(50);
        assert_eq!(rejected(input.clone()).await, "page=0 out of range (1..).");
        input.page = Some(11);
        assert!(rejected(input.clone()).await.contains("beyond the 500 reachable results"));
        // Dernière page atteignable (10 * 50 == 500) : passe, mais has_more devient false.
        input.page = Some(10);
        let (result, eu_law) = run(input, Ok(eu::page(vec![eu::hit("RGPD")], true, None))).await;
        let out = result.unwrap();
        assert_eq!((out.has_more, eu_law.calls()), (false, 1));
    }

    #[tokio::test]
    async fn empty_result_adds_source_aware_no_match_note_unless_adapter_noted_partial_failure() {
        let (result, _) = run(text("zzzz"), Ok(eu::page(Vec::new(), false, Some(0)))).await;
        assert_eq!(result.unwrap().note.as_deref(), Some(NO_MATCH_NOTE_ALL));

        let cellar_input = SearchEuInput { source: Some("eurlex".to_owned()), ..text("zzzz") };
        let (result, _) = run(cellar_input, Ok(eu::page(Vec::new(), false, None))).await;
        assert_eq!(result.unwrap().note.as_deref(), Some(NO_MATCH_NOTE_CELLAR));

        let cedh_input = SearchEuInput { source: Some("cedh".to_owned()), ..text("zzzz") };
        let (result, _) = run(cedh_input, Ok(eu::page(Vec::new(), false, Some(0)))).await;
        assert_eq!(result.unwrap().note.as_deref(), Some(NO_MATCH_NOTE_HUDOC));

        let partial = EuSearchPage {
            hits: Vec::new(),
            has_more: false,
            total: None,
            note: Some("CELLAR indisponible.".to_owned()),
        };
        let (result, _) = run(text("zzzz"), Ok(partial)).await;
        assert_eq!(result.unwrap().note.as_deref(), Some("CELLAR indisponible."));
    }

    #[tokio::test]
    async fn too_many_hits_and_port_errors_are_mapped() {
        let input = SearchEuInput { page_size: Some(1), ..text("RGPD") };
        let (result, _) =
            run(input, Ok(eu::page(vec![eu::hit("A"), eu::hit("B")], false, None))).await;
        assert_eq!(
            result.unwrap_err(),
            AppError::Upstream {
                message: "unexpected response from EU law sources; report it.".to_owned(),
                cause: UpstreamCause::Decode,
            }
        );

        let (result, _) = run(text("RGPD"), Err(EuLawError::Disabled)).await;
        assert_eq!(result.unwrap_err().code(), Some(ErrorCode::ConfigError));
    }

    #[test]
    fn hit_and_envelope_costs_match_compact_json_exactly() {
        let hit = eu::cjue_hit("Arrêt \"Schrems\"");
        let json = format!(
            r#"{{"id":"{}","source":"cjue","kind":"cjue_judgment","title":"Arrêt \"Schrems\"","date":"2020-07-16","ecli":"ECLI:EU:C:2020:559","language":"fr","citation":"{}","source_url":"{}"}}"#,
            hit.id.canonical(),
            hit.citation,
            hit.source_url,
        );
        assert_eq!(hit_cost(&hit), json.chars().count());

        let bare = EuSearchHit { date: None, ecli: None, ..eu::hit("RGPD") };
        let bare_json = format!(
            r#"{{"id":"{}","source":"eurlex","kind":"regulation","title":"RGPD","language":"fr","citation":"{}","source_url":"{}"}}"#,
            bare.id.canonical(),
            bare.citation,
            bare.source_url,
        );
        assert_eq!(hit_cost(&bare), bare_json.chars().count());

        let mut env = SearchEuOutput {
            total: Some(42),
            page: 1,
            has_more: true,
            source: EuSourceFilter::All,
            language: EuLanguage::Fr,
            hits: Vec::new(),
            note: Some("note".to_owned()),
        };
        let env_json = r#"{"total":42,"page":1,"has_more":true,"source":"all","language":"fr","hits":[],"note":"note"}"#;
        assert_eq!(envelope_cost(&env), env_json.chars().count());
        env.total = None;
        env.has_more = false;
        env.note = None;
        let env_min = r#"{"page":1,"has_more":false,"source":"all","language":"fr","hits":[]}"#;
        assert_eq!(envelope_cost(&env), env_min.chars().count());
    }

    #[tokio::test]
    async fn budget_shortens_long_titles_and_rejects_oversized_pages() {
        // 50 titres longs de 1 200 car. : raccourcis pour tenir sous 42 000 car.
        let hits: Vec<EuSearchHit> = (0..50).map(|_| eu::hit(&"t".repeat(1_200))).collect();
        let input = SearchEuInput { page_size: Some(50), ..text("RGPD") };
        let (result, _) = run(input.clone(), Ok(eu::page(hits, false, None))).await;
        let out = result.unwrap();
        assert_eq!(out.hits.len(), 50);
        assert!(out.note.as_deref().unwrap().contains("long titles were shortened"));

        // 1 seul titre long qui déclenche le singulier, et la borne exacte `== ESTIMATE_TARGET_CHARS`
        // qui ne raccourcit rien.
        let base_hits: Vec<EuSearchHit> = (0..49).map(|_| eu::hit(&"s".repeat(150))).collect();
        let used = envelope_cost(&SearchEuOutput {
            total: None,
            page: 1,
            has_more: false,
            source: EuSourceFilter::All,
            language: EuLanguage::Fr,
            hits: Vec::new(),
            note: None,
        }) + EU_LAW_CONSTANTS_RESERVE_CHARS
            + DEGRADE_NOTE_RESERVE
            + page_cost(&base_hits);
        // Titre à la borne exacte `TITLE_SHORT_CHARS` (160) : `shorten_title` rend `false`.
        let mut exact_title = eu::hit(&"x".repeat(TITLE_SHORT_CHARS));
        assert!(!shorten_title(&mut exact_title));
        assert_eq!(exact_title.title.chars().count(), TITLE_SHORT_CHARS);

        // Page tombant exactement sur `ESTIMATE_TARGET_CHARS` : aucun titre raccourci (`note == None`).
        let empty_last = eu::hit("");
        let exact_fill = ResponseBudget::ESTIMATE_TARGET_CHARS
            .saturating_sub(used)
            .saturating_sub(hit_cost(&empty_last) + 1);
        let mut at_target = base_hits.clone();
        at_target.push(eu::hit(&"x".repeat(exact_fill)));
        let (result, _) = run(input.clone(), Ok(eu::page(at_target, false, None))).await;
        assert_eq!(result.unwrap().note, None);

        // +1 caractère au-dessus de la cible : 1 seul titre raccourci (singulier).
        let mut one_long = base_hits;
        one_long.push(eu::hit(&"x".repeat(exact_fill + 1)));
        let (result, _) = run(input.clone(), Ok(eu::page(one_long, false, None))).await;
        assert!(result.unwrap().note.as_deref().unwrap().contains("1 long title was shortened"));

        // Citations énormes (non raccourcissables) : dépassement impossible à résorber -> invalid_arg.
        let huge: Vec<EuSearchHit> = (0..50)
            .map(|_| EuSearchHit { citation: "c".repeat(1_200), ..eu::hit("Court") })
            .collect();
        let (result, _) = run(input, Ok(eu::page(huge, false, None))).await;
        let err = result.unwrap_err();
        assert_eq!(err.code(), Some(ErrorCode::InvalidArg));
        assert!(err.message().contains("page_size <="));
    }
}
