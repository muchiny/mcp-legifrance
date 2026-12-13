//! Cas d'usage de `fr_get_act` (v0.1) : la lecture d'un texte consolidé et de sa table des matières (`GetActUseCase`).
//!
//! Ordre de validation (05 §5.2, §5.0.4) : `text_id`, `date`, `toc_offset`, `toc_limit`, tous avant
//! l'appel au port. La date servie est celle de `date`, sinon celle du suffixe de `text_id`
//! (conservée par `parse_versioned`), sinon aujourd'hui à Paris (00 §7). La table des matières est
//! aplatie en préordre (`Toc::page`), puis raccourcie en partant de la fin tant que son estimation
//! dépasse la cible du budget (05 §6.4, étape 1) : `next_toc_offset` suit la page réellement
//! rendue. Le découpage de la table est partagé avec `fr_get_convention` (`TocRequest`).
//!
//! Une version lue à une date choisie dont `date_fin_version` (hors sentinelle) est aujourd'hui à
//! Paris ou avant porte la `note` « past version » (L3-14) : `date_fin_version` est le premier jour
//! hors vigueur de la version, comme la `date_fin` d'un article ; `etat` est celui du texte, pas de
//! la version.
//!
//! Un `NotFound` du port pour une date choisie par l'appelant (`date` ou suffixe de `text_id`)
//! devient « No version of {id} is available on {date}… » : PISTE répond le même 400 pour un id
//! inconnu et pour une date avant la première version, et aucune sonde n'est faite pour les
//! distinguer (L3-11, Q12). Sans date choisie, le message générique de `messages` s'applique.

use std::num::NonZeroU32;

use lf_domain::{
    DomainError,
    date::{CivilDate, VersionDate, open_ended},
    entity::{Act, JorfAct, JorfArticle, Toc, TocEntry, TocEntryRef},
    id::{ActId, JorfTextId, LegiTextId, VersionedId},
    status::LegalStatus,
    text::window,
};

use crate::{
    budget::{ResponseBudget, bounded, estimate_chars, shrink_from_end},
    error::AppError,
    failure::port_failure,
    input::GetActInput,
    messages,
    output::get_act::{ActDocument, GetActOutput, TocLine},
    ports::{Clock, CorpusError, LegalCorpus},
    tools::ToolName,
};

const TOOL: ToolName = ToolName::FR_GET_ACT;

/// `note` d'un texte de nature `CODE` (05 §5.2, D-47) : une page de table des matières d'un code
/// est la seule lecture possible, et la plus utile est l'article lui-même.
pub(crate) const CODE_NOTE: &str = "This is a whole code: its table of contents can be very long. \
Page it with toc_offset/toc_limit, or find an article with fr_search fond=CODE.";

/// `note` d'une version terminée lue à une date choisie (gap4-12, L3-14) : `etat` est celui du
/// texte, pas celui de la version, et la sortie ne dit pas seule que la version est révolue.
pub(crate) const PAST_VERSION_NOTE: &str = "This is a past version of the text (see \
date_fin_version); the current text may differ: call without date.";

/// `CODE_NOTE` puis `PAST_VERSION_NOTE`, séparés par une espace (un test le vérifie) : une note
/// statique ne se concatène pas à l'exécution.
const CODE_PAST_VERSION_NOTE: &str = "This is a whole code: its table of contents can be very \
long. Page it with toc_offset/toc_limit, or find an article with fr_search fond=CODE. This is a \
past version of the text (see date_fin_version); the current text may differ: call without date.";

/// `note` d'un texte JORF disposant d'une version consolidée dans LODA (ADR-0041).
pub(crate) const JORF_CONSOLIDATED_NOTE: &str = "Initial Journal officiel publication (not \
consolidated). A consolidated version exists in LODA: use fr_search fond=LODA to find its \
LEGITEXT identifier.";

/// `note` d'un texte JORF sans version consolidée LODA (avis, décret individuel, etc.).
pub(crate) const JORF_NO_LODA_NOTE: &str = "Initial Journal officiel publication (not \
consolidated; no consolidated LODA version exists).";

/// `note` d'un texte JORF dont l'existence d'une version consolidée n'est pas renseignée.
pub(crate) const JORF_NOTE: &str = "Initial Journal officiel publication (not consolidated); \
verify current force in LODA or CODE.";

/// `note` d'un texte JORF protégé contre l'indexation ou la reproduction (CRPA art. R. 221-15 /
/// R. 221-16, V-283) : le corps est omis.
pub(crate) const JORF_RESTRICTED_NOTE: &str = "Protected Journal officiel publication (CRPA art. \
R. 221-15 / R. 221-16): full text is omitted; consult source_url on legifrance.gouv.fr.";

/// Marge réservée aux métadonnées et clés JSON d'un `JORFTEXT` dans le calcul de la fenêtre texte.
const JORF_JSON_OVERHEAD: usize = 512;

/// Champs de la réponse hors table des matières, pour l'estimation (`text_id`, dates, `citation`,
/// `source_url`, `toc`, `toc_total`...).
const ACT_FIELDS: usize = 20;

/// Caractères des champs de taille fixe de la réponse : identifiant, URL de la page, dates et état.
const ACT_FIXED_CHARS: usize = 200;

/// Cas d'usage de `fr_get_act` : un texte consolidé et une page de sa table des matières.
pub(crate) struct GetActUseCase<'a, C: LegalCorpus, K: Clock> {
    corpus: &'a C,
    clock: &'a K,
}

impl<'a, C: LegalCorpus, K: Clock> GetActUseCase<'a, C, K> {
    /// Cas d'usage sur `corpus` ; `clock` donne « aujourd'hui » à Paris.
    pub(crate) fn new(corpus: &'a C, clock: &'a K) -> Self {
        Self { corpus, clock }
    }

    /// Valide `input`, lit le texte à la date voulue et en rend une page de table des matières.
    ///
    /// # Errors
    ///
    /// `invalid_arg` pour un argument refusé (sans appel au port), l'erreur du port traduite par
    /// [`port_failure`] sinon, `invalid_arg` pour un `toc_offset` au-delà de la fin de la table.
    pub(crate) async fn execute(&self, input: GetActInput) -> Result<GetActOutput, AppError> {
        match text_id(input.text_id.as_deref())? {
            ActId::Legi(wanted) => self.execute_legi(wanted, input).await,
            ActId::Jorf(id) => self.execute_jorf(id, input).await,
        }
    }

    /// Lecture d'un texte consolidé (`LEGITEXT`) et d'une page de sa table des matières.
    async fn execute_legi(
        &self,
        wanted: VersionedId,
        input: GetActInput,
    ) -> Result<GetActOutput, AppError> {
        let date = self.version_date(&wanted, input.date.as_deref())?;
        let request = TocRequest::parse(input.toc_offset, input.toc_limit)?;
        let dated = input.date.is_some() || wanted.version_start.is_some();
        let mut act = self.corpus.get_act(&wanted.id, date).await.map_err(|error| {
            let failure = port_failure(TOOL, wanted.id.as_str(), &error);
            match error {
                // Le 400 de PISTE est le même pour un id inconnu et pour une date avant la
                // première version : sans sonde (L3-11), le message nomme la date demandée.
                CorpusError::NotFound { .. } if dated => no_version_on(&wanted.id, date),
                _ => failure,
            }
        })?;
        // La table est lue une fois, puis lâchée : la sortie ne porte que la page rendue.
        let toc = std::mem::take(&mut act.body.toc);
        let is_code =
            act.body.nature.as_deref().is_some_and(|nature| nature.eq_ignore_ascii_case("CODE"));
        // Une date choisie et une fin de version révolue (sentinelle exclue) : sans date choisie,
        // la version servie est celle d'aujourd'hui, et « call without date » n'apprendrait rien.
        let ended = dated
            && open_ended(act.body.date_fin_version)
                .is_some_and(|end| end <= self.clock.today_paris());
        let note = match (is_code, ended) {
            (true, true) => Some(CODE_PAST_VERSION_NOTE),
            (true, false) => Some(CODE_NOTE),
            (false, true) => Some(PAST_VERSION_NOTE),
            (false, false) => None,
        };
        let window = request.window(TOOL, &toc, metadata_cost(&act, note))?;
        Ok(GetActOutput {
            document: ActDocument::Consolidated(act),
            date,
            toc: window.lines,
            toc_total: window.total,
            next_toc_offset: window.next_offset,
            text: None,
            restricted_access: false,
            note,
        })
    }

    /// Lecture d'un texte initial du Journal officiel (`JORFTEXT`, ADR-0041) : `date` refusée,
    /// garde `inap`/`dereferenced` (CRPA art. R. 221-15 / R. 221-16), pagination par articles
    /// sous le budget de réponse.
    async fn execute_jorf(
        &self,
        id: JorfTextId,
        input: GetActInput,
    ) -> Result<GetActOutput, AppError> {
        if input.date.is_some() {
            return Err(messages::invalid_argument(
                "date is not supported for a JORFTEXT identifier (a Journal officiel publication \
                 has a single initial text); omit date.",
            ));
        }
        let request = TocRequest::parse(input.toc_offset, input.toc_limit)?;
        let mut jorf = self
            .corpus
            .get_jorf(&id)
            .await
            .map_err(|error| port_failure(TOOL, id.as_str(), &error))?;
        let date = match jorf.body.date_parution.and_then(|day| VersionDate::try_from(day).ok()) {
            Some(day) => day,
            None => VersionDate::try_from(self.clock.today_paris())
                .map_err(|error| messages::domain(TOOL, &error))?,
        };
        if jorf.inap || jorf.dereferenced {
            jorf.articles.clear();
            return Ok(GetActOutput {
                document: ActDocument::Jorf(jorf),
                date,
                toc: Vec::new(),
                toc_total: 0,
                next_toc_offset: None,
                text: None,
                restricted_access: true,
                note: Some(JORF_RESTRICTED_NOTE),
            });
        }
        let articles = std::mem::take(&mut jorf.articles);
        let note = match jorf.has_consolidated_version {
            Some(true) => JORF_CONSOLIDATED_NOTE,
            Some(false) => JORF_NO_LODA_NOTE,
            None => JORF_NOTE,
        };
        let fixed = jorf_metadata_cost(&jorf, note);
        let page = paginate_jorf_articles(&articles, &request, fixed)?;
        Ok(GetActOutput {
            document: ActDocument::Jorf(jorf),
            date,
            toc: Vec::new(),
            toc_total: page.total,
            next_toc_offset: page.next_offset,
            text: page.text,
            restricted_access: false,
            note: Some(note),
        })
    }

    /// `date` si elle est donnée, sinon la date du suffixe de `text_id`, sinon aujourd'hui à Paris.
    fn version_date(
        &self,
        wanted: &VersionedId,
        explicit: Option<&str>,
    ) -> Result<VersionDate, AppError> {
        if let Some(raw) = explicit {
            return VersionDate::parse(raw).map_err(|error| messages::domain(TOOL, &error));
        }
        match wanted.version_start {
            Some(start) => VersionDate::try_from(start).map_err(|_| suffix_out_of_range(start)),
            None => VersionDate::try_from(self.clock.today_paris())
                .map_err(|error| messages::domain(TOOL, &error)),
        }
    }
}

/// `text_id` : absent ou blanc, `required` ; sinon un `LEGITEXT` (suffixe de version gardé) ou un
/// `JORFTEXT` (suffixe éventuel retiré).
fn text_id(raw: Option<&str>) -> Result<ActId, AppError> {
    let raw =
        raw.filter(|raw| !raw.trim().is_empty()).ok_or_else(|| messages::required("text_id"))?;
    ActId::parse(raw).map_err(|error| messages::domain(TOOL, &error))
}

/// `not_found` d'un texte demandé à une date choisie par l'appelant (date explicite ou suffixe).
fn no_version_on(id: &LegiTextId, date: VersionDate) -> AppError {
    AppError::not_found(format!(
        "No version of {id} is available on {date}. If the id is right, the text may exist only \
         from a later date: try a later date, or omit date."
    ))
}

/// Le suffixe de `text_id` est une vraie date, mais hors de la plage des versions servies.
fn suffix_out_of_range(start: CivilDate) -> AppError {
    messages::invalid_argument(format!(
        "text_id: the version suffix date {start} is outside {}..{}; pass date to choose the \
         version.",
        VersionDate::MIN,
        VersionDate::MAX
    ))
}

/// Page d'articles d'un texte JORF rendue sous le budget de réponse.
struct JorfPage {
    text: Option<String>,
    total: u32,
    next_offset: Option<u32>,
}

/// Estimation des champs de métadonnées d'un `JorfAct` (hors texte des articles).
#[expect(
    clippy::arithmetic_side_effects,
    reason = "estimation de taille : sommes de longueurs déjà en mémoire, donc sous `usize::MAX`"
)]
fn jorf_metadata_cost(jorf: &JorfAct, note: &str) -> usize {
    let texts = [
        jorf.body.title.as_deref(),
        jorf.body.nature.as_deref(),
        jorf.body.num_parution.as_deref(),
        jorf.body.jo_reference.as_deref(),
        jorf.body.nor.as_ref().map(lf_domain::contract::Nor::as_str),
        jorf.eli.as_ref().map(lf_domain::contract::Eli::as_str),
        Some(note),
    ];
    estimate_chars(ACT_FIELDS, ACT_FIXED_CHARS + JORF_JSON_OVERHEAD + text_chars(texts))
}

/// Formate un article JORF en texte brut : en-tête `Article <num>` s'il est numéroté, puis corps.
fn format_jorf_article(article: &JorfArticle) -> String {
    let body = article.text.as_str().trim();
    match (article.num.as_deref().map(str::trim).filter(|n| !n.is_empty()), body.is_empty()) {
        (Some(num), false) => format!("Article {num}\n{body}"),
        (Some(num), true) => format!("Article {num}"),
        (None, false) => body.to_owned(),
        (None, true) => String::new(),
    }
}

/// Pagine `articles` selon `request` et borne le texte assemblé sous la cible du budget (au moins
/// un article conservé si la tranche n'est pas vide, tronqué proprement s'il dépasse seul le
/// budget).
fn paginate_jorf_articles(
    articles: &[JorfArticle],
    request: &TocRequest,
    fixed: usize,
) -> Result<JorfPage, AppError> {
    let total = u32::try_from(articles.len()).unwrap_or(u32::MAX);
    if request.offset > 0 && request.offset >= total {
        return Err(messages::domain(
            TOOL,
            &DomainError::TocOffsetPastEnd { offset: request.offset, total },
        ));
    }
    let start = usize::try_from(request.offset).unwrap_or(articles.len());
    let limit = usize::try_from(request.limit.get()).unwrap_or(usize::MAX);
    let slice = articles.get(start..start.saturating_add(limit).min(articles.len())).unwrap_or(&[]);
    if slice.is_empty() {
        return Ok(JorfPage { text: None, total, next_offset: None });
    }
    let room = ResponseBudget::ESTIMATE_TARGET_CHARS.saturating_sub(fixed).max(1);
    let mut rendered = String::new();
    let mut used_chars = 0_usize;
    let mut kept = 0_usize;
    for article in slice {
        let formatted = format_jorf_article(article);
        let sep: usize = if rendered.is_empty() || formatted.is_empty() { 0 } else { 2 };
        let add = sep.saturating_add(formatted.chars().count());
        if kept > 0 && used_chars.saturating_add(add) > room {
            break;
        }
        if kept == 0 && add > room {
            window(&formatted, 0, room).text.trim_end().clone_into(&mut rendered);
            kept = 1;
            break;
        }
        if sep == 2 {
            rendered.push_str("\n\n");
        }
        rendered.push_str(&formatted);
        used_chars = used_chars.saturating_add(add);
        kept = kept.saturating_add(1);
    }
    let end = request.offset.saturating_add(u32::try_from(kept).unwrap_or(u32::MAX));
    let next_offset = (end < total).then_some(end);
    let text = (!rendered.is_empty()).then_some(rendered);
    Ok(JorfPage { text, total, next_offset })
}

/// Estimation des champs de la réponse hors table des matières (05 §6.4).
#[expect(
    clippy::arithmetic_side_effects,
    reason = "estimation de taille : sommes de longueurs de textes et de compteurs déjà en mémoire, donc sous `usize::MAX`"
)]
fn metadata_cost(act: &Act, note: Option<&str>) -> usize {
    let body = &act.body;
    let aliases = body.aliases.iter().map(|alias| Some(alias.as_str()));
    let texts = [body.title.as_deref(), body.nature.as_deref(), body.num_parution.as_deref()]
        .into_iter()
        .chain([body.jo_reference.as_deref(), note])
        .chain(aliases);
    estimate_chars(ACT_FIELDS + body.aliases.len(), ACT_FIXED_CHARS + text_chars(texts))
}

/// Nombre de caractères des textes présents.
pub(crate) fn text_chars<'a>(texts: impl IntoIterator<Item = Option<&'a str>>) -> usize {
    texts.into_iter().flatten().map(|text| text.chars().count()).sum()
}

/// Fenêtre de table des matières demandée : `toc_offset` et `toc_limit` validés.
pub(crate) struct TocRequest {
    offset: u32,
    limit: NonZeroU32,
}

/// Page de table des matières rendue : les entrées gardées après estimation, le total de la
/// table et le début de la page suivante.
pub(crate) struct TocWindow {
    pub(crate) lines: Vec<TocLine>,
    pub(crate) total: u32,
    pub(crate) next_offset: Option<u32>,
}

impl TocRequest {
    /// `toc_offset` (0 par défaut, au plus `u32::MAX`) puis `toc_limit` (100 par défaut, 1 à 500).
    ///
    /// # Errors
    ///
    /// `invalid_arg` (`toc_offset=-1 out of range (0..4294967295).`) pour une valeur hors bornes.
    pub(crate) fn parse(offset: Option<i64>, limit: Option<i64>) -> Result<Self, AppError> {
        let offset = match offset {
            None => 0,
            Some(value) => u32::try_from(value)
                .map_err(|_| messages::out_of_range("toc_offset", value, 0, i64::from(u32::MAX)))?,
        };
        let limit = bounded(
            "toc_limit",
            limit,
            ResponseBudget::TOC_LIMIT_DEFAULT,
            1,
            ResponseBudget::TOC_LIMIT_MAX,
        )?;
        // `bounded` a ramené la valeur dans 1..=500 : la conversion ne retombe jamais sur 1.
        let limit = u32::try_from(limit).ok().and_then(NonZeroU32::new).unwrap_or(NonZeroU32::MIN);
        Ok(Self { offset, limit })
    }

    /// La page demandée de `toc`, raccourcie en partant de la fin tant que son estimation, avec
    /// `fixed` (les champs hors table), dépasse la cible du budget. Une entrée au moins est
    /// gardée : sans cela `next_toc_offset` ne ferait plus avancer la lecture.
    ///
    /// # Errors
    ///
    /// `invalid_arg` si `toc_offset` est au-delà de la fin de la table.
    pub(crate) fn window(
        &self,
        tool: ToolName,
        toc: &Toc,
        fixed: usize,
    ) -> Result<TocWindow, AppError> {
        let page =
            toc.page(self.offset, self.limit).map_err(|error| messages::domain(tool, &error))?;
        let mut lines: Vec<TocLine> = page.entries.iter().map(line_of).collect();
        shrink_from_end(&mut lines, |kept| {
            kept.len() > 1
                && cost(kept).saturating_add(fixed) > ResponseBudget::ESTIMATE_TARGET_CHARS
        });
        let end = self.offset.saturating_add(u32::try_from(lines.len()).unwrap_or(u32::MAX));
        Ok(TocWindow { lines, total: page.total, next_offset: (end < page.total).then_some(end) })
    }
}

/// Entrée rendue d'une entrée aplatie de la table.
fn line_of(entry: &TocEntry<'_>) -> TocLine {
    match entry.node {
        TocEntryRef::Section { title } => {
            TocLine::Section { depth: entry.depth, title: title.to_owned() }
        }
        TocEntryRef::Article(article) => TocLine::Article {
            depth: entry.depth,
            article_id: article.article_id.clone(),
            num: article.num.clone(),
            etat: article.etat.clone(),
        },
    }
}

/// Estimation d'une page : une section rend `depth` et `title` ; un article `depth`,
/// `article_id`, et `num` et `etat` quand ils existent (l'`etat` égal à celui du texte sera omis
/// par la vue, l'estimation le compte quand même).
#[expect(
    clippy::arithmetic_side_effects,
    reason = "estimation de taille : sommes de longueurs de textes et de compteurs déjà en mémoire, donc sous `usize::MAX`"
)]
fn cost(lines: &[TocLine]) -> usize {
    lines.iter().fold(0, |total, line| {
        let (fields, chars) = match line {
            TocLine::Section { title, .. } => (2, title.chars().count()),
            TocLine::Article { article_id, num, etat, .. } => (
                2 + usize::from(num.is_some()) + usize::from(etat.is_some()),
                article_id.as_str().len()
                    + text_chars([num.as_deref(), etat.as_ref().map(LegalStatus::as_api_code)]),
            ),
        };
        total.saturating_add(estimate_chars(fields, chars))
    })
}

#[expect(
    clippy::arithmetic_side_effects,
    reason = "tests : valeurs bornées par les données du test"
)]
#[cfg(test)]
pub(crate) mod fixtures {
    //! Textes de test partagés par les cas d'usage `fr_get_act` et `fr_get_convention`, par leurs
    //! façades et par leurs sorties.

    use lf_domain::{
        entity::{Act, ArticleDraft, SectionDraft, TextBody, Toc, TocDraft},
        id::LegiTextId,
        status::LegalStatus,
    };

    /// Article de brouillon : identifiant `LEGIARTI` à 12 chiffres, numéro `n`, abrogé si `n` est
    /// pair et sans état sinon.
    pub(crate) fn article(n: u32) -> ArticleDraft {
        ArticleDraft {
            id: Some(format!("LEGIARTI{n:012}")),
            num: Some(n.to_string()),
            etat: n.is_multiple_of(2).then(|| "ABROGE".to_owned()),
            ..ArticleDraft::default()
        }
    }

    /// Table de `sections` sections titrées `title`, chacune avec `articles` articles : elle
    /// compte `sections * (1 + articles)` entrées.
    pub(crate) fn toc(sections: u32, articles: u32, title: &str) -> Toc {
        let mut next = 0;
        let sections = (0..sections)
            .map(|index| SectionDraft {
                id: Some(format!("LEGISCTA{:012}", index + 1)),
                title: Some(format!("{title} {index}")),
                articles: (0..articles)
                    .map(|_| {
                        next += 1;
                        article(next)
                    })
                    .collect(),
                ..SectionDraft::default()
            })
            .collect();
        Toc::build(TocDraft { sections, articles: Vec::new() }).unwrap()
    }

    /// Loi `LEGITEXT000033205014` de nature `nature`, état en vigueur, avec la table `toc`.
    pub(crate) fn act(nature: &str, toc: Toc) -> Act {
        Act {
            text_id: LegiTextId::parse("LEGITEXT000033205014").unwrap(),
            body: TextBody {
                title: Some(
                    "LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique".into(),
                ),
                nature: Some(nature.into()),
                etat: LegalStatus::parse("VIGUEUR"),
                num_parution: Some("0235".into()),
                jo_reference: Some("JORF n°0235 du 8 octobre 2016".into()),
                aliases: vec!["loi Lemaire".into(), "loi numérique".into()],
                toc,
                ..TextBody::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        budget::{ResponseBudget, estimate_chars},
        error::ErrorCode,
        input::GetActInput,
        testing::{FakeCorpus, FixedClock, PortRequest},
        tools::ToolName,
    };
    use chrono::{DateTime, Utc};
    use fixtures::{act, toc};
    use lf_domain::{
        date::{CivilDate, VersionDate},
        id::{ArticleId, LegiTextId},
    };
    use pretty_assertions::assert_eq;

    const TEXT_ID: &str = "LEGITEXT000033205014";

    fn utc(rfc3339: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(rfc3339).unwrap().to_utc()
    }

    fn day(year: u16, month: u8, day: u8) -> CivilDate {
        CivilDate::new(year, month, day).unwrap()
    }

    fn version(text: &str) -> VersionDate {
        VersionDate::parse(text).unwrap()
    }

    fn id(text: &str) -> LegiTextId {
        LegiTextId::parse(text).unwrap()
    }

    /// Aujourd'hui à Paris : le 29 octobre 2026.
    fn clock() -> FixedClock {
        FixedClock::new(DateTime::UNIX_EPOCH, day(2026, 10, 29))
    }

    fn input(text_id: &str) -> GetActInput {
        GetActInput { text_id: Some(text_id.to_owned()), ..GetActInput::default() }
    }

    /// Corpus qui répond `act` à son premier appel.
    fn corpus_with(act: lf_domain::entity::Act) -> FakeCorpus {
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Ok(act));
        corpus
    }

    async fn run(
        corpus: &FakeCorpus,
        clock: &FixedClock,
        input: GetActInput,
    ) -> Result<crate::output::get_act::GetActOutput, crate::error::AppError> {
        GetActUseCase::new(corpus, clock).execute(input).await
    }

    /// Code et message d'un échec, pour les comparer d'un bloc.
    fn failure(error: &crate::error::AppError) -> (Option<ErrorCode>, &str) {
        (error.code(), error.message())
    }

    #[tokio::test]
    async fn get_act_default_date_is_today_paris() {
        // 22:30 UTC le 14 juillet est 00:30 le 15 à Paris (heure d'été) : la version servie est
        // celle du 15, jamais celle de la veille (D-19).
        let clock = FixedClock::new(utc("2026-07-14T22:30:00Z"), day(2026, 7, 15));
        let corpus = corpus_with(act("LOI", toc(1, 2, "Titre")));

        let output = run(&corpus, &clock, input(TEXT_ID)).await.unwrap();

        assert_eq!(
            corpus.seen_requests(),
            [PortRequest::GetAct(id(TEXT_ID), version("2026-07-15"))]
        );
        assert_eq!(output.date, version("2026-07-15"));
    }

    #[tokio::test]
    async fn get_act_suffix_date_is_default_date() {
        let corpus = corpus_with(act("LOI", toc(1, 2, "Titre")));

        let output =
            run(&corpus, &clock(), input("LEGITEXT000033205014_15-07-2020")).await.unwrap();

        // L'identifiant nu part au port, avec la date du suffixe.
        assert_eq!(
            corpus.seen_requests(),
            [PortRequest::GetAct(id(TEXT_ID), version("2020-07-15"))]
        );
        assert_eq!(output.date, version("2020-07-15"));
    }

    #[tokio::test]
    async fn get_act_explicit_date_beats_the_suffix() {
        let corpus = corpus_with(act("LOI", toc(1, 2, "Titre")));
        let wanted = GetActInput {
            date: Some("2016-10-07".to_owned()),
            ..input("LEGITEXT000033205014_15-07-2020")
        };

        let output = run(&corpus, &clock(), wanted).await.unwrap();

        assert_eq!(
            corpus.seen_requests(),
            [PortRequest::GetAct(id(TEXT_ID), version("2016-10-07"))]
        );
        assert_eq!(output.date, version("2016-10-07"));
    }

    #[tokio::test]
    async fn get_act_trims_and_uppercases_the_identifier() {
        let corpus = corpus_with(act("LOI", toc(1, 1, "Titre")));

        run(&corpus, &clock(), input(" legitext000033205014\n")).await.unwrap();

        assert_eq!(
            corpus.seen_requests(),
            [PortRequest::GetAct(id(TEXT_ID), version("2026-10-29"))]
        );
    }

    #[tokio::test]
    async fn get_act_rejects_bad_arguments_in_order_without_network() {
        let corpus = FakeCorpus::new();
        let cases: [(GetActInput, &str); 8] = [
            (GetActInput::default(), "text_id is required."),
            (input("  "), "text_id is required."),
            (
                input("JURITEXT000037999394"),
                "text_id='JURITEXT000037999394' must be a Legifrance LEGITEXT... or JORFTEXT... \
                 identifier. JURITEXT... identifies a court decision: use fr_get_decision.",
            ),
            (
                input("LEGITEXT000033205014_31-02-2023"),
                "text_id='LEGITEXT000033205014_31-02-2023': invalid version suffix (expected \
                 _DD-MM-YYYY, e.g. _08-09-2023).",
            ),
            (
                GetActInput { date: Some("2016-13-45".to_owned()), ..input(TEXT_ID) },
                "date='2016-13-45' is not a valid date (expected YYYY-MM-DD, e.g. 2026-10-15).",
            ),
            (
                GetActInput { toc_offset: Some(-1), ..input(TEXT_ID) },
                "toc_offset=-1 out of range (0..4294967295).",
            ),
            (
                GetActInput { toc_limit: Some(0), ..input(TEXT_ID) },
                "toc_limit=0 out of range (1..500).",
            ),
            (
                GetActInput { toc_limit: Some(501), ..input(TEXT_ID) },
                "toc_limit=501 out of range (1..500).",
            ),
        ];
        for (wanted, message) in cases {
            let error = run(&corpus, &clock(), wanted.clone()).await.unwrap_err();
            assert_eq!(failure(&error), (Some(ErrorCode::InvalidArg), message), "{wanted:?}");
        }
        // Le premier argument fautif est celui qui parle : l'identifiant avant la date.
        let both = GetActInput {
            date: Some("2016-13-45".to_owned()),
            toc_limit: Some(0),
            ..input("JURITEXT000037999394")
        };
        let error = run(&corpus, &clock(), both).await.unwrap_err();
        assert_eq!(error.message().split('=').next(), Some("text_id"));
        let both = GetActInput {
            date: Some("2016-13-45".to_owned()),
            toc_limit: Some(0),
            ..input(TEXT_ID)
        };
        let error = run(&corpus, &clock(), both).await.unwrap_err();
        assert_eq!(error.message().split('=').next(), Some("date"));
        assert_eq!(corpus.calls(), 0, "aucun appel au port pour un rejet local");
    }

    #[tokio::test]
    async fn get_act_toc_offset_beyond_u32_is_out_of_range() {
        let corpus = FakeCorpus::new();
        let wanted = GetActInput { toc_offset: Some(5_000_000_000), ..input(TEXT_ID) };

        let error = run(&corpus, &clock(), wanted).await.unwrap_err();

        assert_eq!(
            failure(&error),
            (Some(ErrorCode::InvalidArg), "toc_offset=5000000000 out of range (0..4294967295).")
        );
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn get_act_suffix_outside_the_supported_range_asks_for_a_date() {
        let corpus = FakeCorpus::new();

        let error =
            run(&corpus, &clock(), input("LEGITEXT000033205014_01-01-1400")).await.unwrap_err();

        assert_eq!(
            failure(&error),
            (
                Some(ErrorCode::InvalidArg),
                "text_id: the version suffix date 1400-01-01 is outside 1500-01-01..2221-12-31; \
                 pass date to choose the version."
            )
        );
        assert_eq!(corpus.calls(), 0);
        // Une date explicite évite le suffixe : la requête part.
        let corpus = corpus_with(act("LOI", toc(1, 1, "Titre")));
        let wanted = GetActInput {
            date: Some("2016-10-07".to_owned()),
            ..input("LEGITEXT000033205014_01-01-1400")
        };
        run(&corpus, &clock(), wanted).await.unwrap();
        assert_eq!(corpus.calls(), 1);
    }

    #[tokio::test]
    async fn get_act_a_broken_clock_is_an_invalid_date() {
        // Une horloge hors de la plage des versions ne part jamais au port.
        let broken = FixedClock::new(DateTime::UNIX_EPOCH, day(2999, 1, 1));
        let corpus = FakeCorpus::new();

        let error = run(&corpus, &broken, input(TEXT_ID)).await.unwrap_err();

        assert_eq!(
            failure(&error),
            (
                Some(ErrorCode::InvalidArg),
                "date='2999-01-01' is outside the supported range (1500-01-01..2221-12-31)."
            )
        );
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn toc_page_bounds() {
        // 4 sections de 21 articles : 88 entrées (la fixture de 05 §5.2).
        let all = || corpus_with(act("LOI", toc(4, 21, "Titre")));
        let window = |offset: Option<i64>, limit: Option<i64>| GetActInput {
            toc_offset: offset,
            toc_limit: limit,
            ..input(TEXT_ID)
        };

        // Par défaut : tout tient dans une page de 100.
        let output = run(&all(), &clock(), window(None, None)).await.unwrap();
        assert_eq!((output.toc.len(), output.toc_total, output.next_toc_offset), (88, 88, None));

        // Une fenêtre au milieu : `next_toc_offset` = offset + longueur.
        let output = run(&all(), &clock(), window(Some(80), Some(5))).await.unwrap();
        assert_eq!((output.toc.len(), output.toc_total, output.next_toc_offset), (5, 88, Some(85)));

        // La dernière fenêtre exacte n'a pas de suite.
        let output = run(&all(), &clock(), window(Some(83), Some(5))).await.unwrap();
        assert_eq!((output.toc.len(), output.toc_total, output.next_toc_offset), (5, 88, None));

        // `toc_limit` = 500 est admis ; 1 aussi.
        let output = run(&all(), &clock(), window(None, Some(500))).await.unwrap();
        assert_eq!(output.toc.len(), 88);
        let output = run(&all(), &clock(), window(None, Some(1))).await.unwrap();
        assert_eq!((output.toc.len(), output.next_toc_offset), (1, Some(1)));

        // Au-delà de la fin : `invalid_arg`, avec le total.
        let error = run(&all(), &clock(), window(Some(88), None)).await.unwrap_err();
        assert_eq!(
            failure(&error),
            (
                Some(ErrorCode::InvalidArg),
                "toc_offset=88 is past the end of the table of contents (toc_total=88); restart \
                 from toc_offset=0."
            )
        );

        // Une table vide se lit à 0 ; à 1 elle est déjà trop loin.
        let empty = || corpus_with(act("LOI", toc(0, 0, "Titre")));
        let output = run(&empty(), &clock(), window(None, None)).await.unwrap();
        assert_eq!((output.toc.len(), output.toc_total, output.next_toc_offset), (0, 0, None));
        let error = run(&empty(), &clock(), window(Some(1), None)).await.unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::InvalidArg));
    }

    #[tokio::test]
    async fn toc_lines_carry_depth_titles_and_article_ids() {
        use crate::output::get_act::TocLine;
        let corpus = corpus_with(act("LOI", toc(1, 2, "Chapitre")));

        let output = run(&corpus, &clock(), input(TEXT_ID)).await.unwrap();

        let shape: Vec<String> = output
            .toc
            .iter()
            .map(|line| match line {
                TocLine::Section { depth, title } => format!("S{depth} {title}"),
                TocLine::Article { depth, article_id, num, etat } => {
                    format!("A{depth} {} {num:?} {etat:?}", article_id.as_str())
                }
            })
            .collect();
        assert_eq!(
            shape,
            [
                "S1 Chapitre 0",
                r#"A2 LEGIARTI000000000001 Some("1") None"#,
                r#"A2 LEGIARTI000000000002 Some("2") Some(Abroge)"#,
            ]
        );
    }

    #[tokio::test]
    async fn toc_shrunk_under_estimate_with_next_offset() {
        // 500 sections de 100 caractères de titre : environ 164 caractères estimés par entrée,
        // soit 82 000 pour la page : elle ne tient pas sous la cible de 42 000.
        let title = "T".repeat(100);
        let corpus = corpus_with(act("LOI", toc(500, 0, &title)));
        let wanted = GetActInput { toc_limit: Some(500), ..input(TEXT_ID) };

        let output = run(&corpus, &clock(), wanted).await.unwrap();

        let kept = output.toc.len();
        assert!(0 < kept && kept < 500, "{kept}");
        assert_eq!(output.toc_total, 500);
        assert_eq!(output.next_toc_offset, Some(u32::try_from(kept).unwrap()));
        // L'estimation des entrées gardées tient dans la cible, et une de plus n'y tiendrait pas.
        let per_entry = estimate_chars(2, 100 + 4);
        assert!(kept * per_entry <= ResponseBudget::ESTIMATE_TARGET_CHARS, "{kept}");
        assert!((kept + 1) * per_entry > ResponseBudget::ESTIMATE_TARGET_CHARS - 2_000, "{kept}");
    }

    #[tokio::test]
    async fn toc_shrunk_page_continues_from_its_own_offset() {
        let title = "T".repeat(100);
        let corpus = corpus_with(act("LOI", toc(500, 0, &title)));
        let wanted = GetActInput { toc_offset: Some(100), toc_limit: Some(400), ..input(TEXT_ID) };

        let output = run(&corpus, &clock(), wanted).await.unwrap();

        let kept = u32::try_from(output.toc.len()).unwrap();
        assert!(0 < kept && kept < 400, "{kept}");
        assert_eq!(output.next_toc_offset, Some(100 + kept));
    }

    #[tokio::test]
    async fn toc_shrinking_always_keeps_one_entry() {
        // Une seule entrée démesurée : la page ne se vide jamais, sinon `next_toc_offset` ne
        // ferait plus avancer la lecture.
        let corpus = corpus_with(act("LOI", toc(3, 0, &"T".repeat(50_000))));

        let output = run(&corpus, &clock(), input(TEXT_ID)).await.unwrap();

        assert_eq!(output.toc.len(), 1);
        assert_eq!(output.next_toc_offset, Some(1));
    }

    #[test]
    fn a_page_that_reaches_the_target_exactly_is_kept_whole() {
        let table = toc(3, 0, "Titre");
        let request = TocRequest::parse(None, None).unwrap();
        let page = table.page(0, NonZeroU32::MAX).unwrap();
        let lines: Vec<TocLine> = page.entries.iter().map(line_of).collect();
        let fixed = ResponseBudget::ESTIMATE_TARGET_CHARS - cost(&lines);

        let whole = request.window(TOOL, &table, fixed).unwrap();
        assert_eq!(whole.lines.len(), 3);
        assert_eq!(whole.next_offset, None);
        // Un caractère de plus : la dernière entrée part, la page suivante commence là.
        let shrunk = request.window(TOOL, &table, fixed + 1).unwrap();
        assert_eq!(shrunk.lines.len(), 2);
        assert_eq!(shrunk.next_offset, Some(2));
    }

    #[test]
    fn the_cost_of_a_toc_line_counts_its_fields_and_its_text() {
        let article_id = ArticleId::parse("LEGIARTI000006419288").unwrap();
        let line = |num: Option<&str>, etat: Option<LegalStatus>| TocLine::Article {
            depth: 2,
            article_id: article_id.clone(),
            num: num.map(str::to_owned),
            etat,
        };
        let section = || TocLine::Section { depth: 1, title: "Titre Ier".to_owned() };
        // Une section : `depth` et `title`.
        assert_eq!(cost(&[section()]), estimate_chars(2, 9));
        // Un article : `depth` et `article_id` (20 caractères), puis `num` et `etat` (son code
        // d'API) quand ils existent.
        assert_eq!(cost(&[line(None, None)]), estimate_chars(2, 20));
        assert_eq!(cost(&[line(Some("12"), None)]), estimate_chars(3, 20 + 2));
        assert_eq!(cost(&[line(None, Some(LegalStatus::Abroge))]), estimate_chars(3, 20 + 6));
        let full = line(Some("12"), Some(LegalStatus::Abroge));
        assert_eq!(cost(std::slice::from_ref(&full)), estimate_chars(4, 20 + 2 + 6));
        // Une page est la somme de ses entrées.
        assert_eq!(cost(&[section(), full]), estimate_chars(2, 9) + estimate_chars(4, 28));
    }

    #[test]
    fn the_metadata_estimate_counts_one_field_per_alias_and_every_text() {
        let law = act("LOI", toc(1, 0, "Titre"));
        // Titre, nature, numéro de parution, référence au JO et les deux alias de la fixture.
        let texts = [
            "LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique",
            "LOI",
            "0235",
            "JORF n°0235 du 8 octobre 2016",
            "loi Lemaire",
            "loi numérique",
        ];
        let chars: usize = texts.iter().map(|text| text.chars().count()).sum();
        // 20 champs et 200 caractères fixes, plus un champ par alias.
        assert_eq!(metadata_cost(&law, None), estimate_chars(20 + 2, 200 + chars));
        let note = "Une note.";
        assert_eq!(metadata_cost(&law, Some(note)), estimate_chars(20 + 2, 200 + chars + 9));
    }

    #[tokio::test]
    async fn get_act_on_code_adds_note() {
        for nature in ["CODE", "code"] {
            let corpus = corpus_with(act(nature, toc(1, 1, "Titre")));
            let output = run(&corpus, &clock(), input(TEXT_ID)).await.unwrap();
            assert_eq!(
                output.note,
                Some(
                    "This is a whole code: its table of contents can be very long. Page it with \
                     toc_offset/toc_limit, or find an article with fr_search fond=CODE."
                ),
                "{nature}"
            );
        }
        for nature in ["LOI", "DECRET"] {
            let corpus = corpus_with(act(nature, toc(1, 1, "Titre")));
            let output = run(&corpus, &clock(), input(TEXT_ID)).await.unwrap();
            assert_eq!(output.note, None, "{nature}");
        }
        // Sans nature : un texte LODA, donc sans note.
        let mut unnamed = act("LOI", toc(1, 1, "Titre"));
        unnamed.body.nature = None;
        let output = run(&corpus_with(unnamed), &clock(), input(TEXT_ID)).await.unwrap();
        assert_eq!(output.note, None);
    }

    /// `act` de nature `nature` dont la version se termine le `end`.
    fn act_ending(nature: &str, end: CivilDate) -> lf_domain::entity::Act {
        let mut ended = act(nature, toc(1, 1, "Titre"));
        ended.body.date_fin_version = Some(end);
        ended
    }

    fn dated(date: &str) -> GetActInput {
        GetActInput { date: Some(date.to_owned()), ..input(TEXT_ID) }
    }

    #[tokio::test]
    async fn get_act_on_a_dated_ended_version_says_it_is_a_past_version() {
        // gap4-12 : la Constitution au 2007-01-01 (version du 2005-03-02 au 2007-02-24), etat
        // VIGUEUR. Aujourd'hui (2026-10-29) est postérieur à la fin : la version est révolue.
        let ended = act_ending("LOI", day(2007, 2, 24));
        let output = run(&corpus_with(ended.clone()), &clock(), dated("2007-01-01")).await.unwrap();
        assert_eq!(output.note, Some(PAST_VERSION_NOTE));

        // Même chose quand la date vient du suffixe de `text_id`.
        let suffixed = input("LEGITEXT000033205014_01-01-2007");
        let output = run(&corpus_with(ended), &clock(), suffixed).await.unwrap();
        assert_eq!(output.note, Some(PAST_VERSION_NOTE));

        // La veille d'aujourd'hui est révolue (le jour même aussi : test suivant).
        let output =
            run(&corpus_with(act_ending("LOI", day(2026, 10, 28))), &clock(), dated("2026-10-01"))
                .await
                .unwrap();
        assert_eq!(output.note, Some(PAST_VERSION_NOTE));
    }

    #[tokio::test]
    async fn get_act_keeps_no_note_for_a_version_still_in_force() {
        // Jumeau : fin demain, fin future (abrogation programmée), sentinelle de l'API et fin
        // absente ne disent jamais « version passée ».
        for end in [Some(day(2026, 10, 30)), Some(day(2027, 1, 1)), Some(day(2999, 1, 1)), None] {
            let mut current = act("LOI", toc(1, 1, "Titre"));
            current.body.date_fin_version = end;
            let output = run(&corpus_with(current), &clock(), dated("2026-10-01")).await.unwrap();
            assert_eq!(output.note, None, "{end:?}");
        }
    }

    #[tokio::test]
    async fn get_act_on_a_dated_version_ending_today_says_it_is_a_past_version() {
        // D19 : `date_fin_version` est le premier jour hors vigueur (comme `date_fin` d'un
        // article) : le jour même, la version est déjà révolue. Aujourd'hui : 2026-10-29.
        let output =
            run(&corpus_with(act_ending("LOI", day(2026, 10, 29))), &clock(), dated("2026-10-01"))
                .await
                .unwrap();
        assert_eq!(output.note, Some(PAST_VERSION_NOTE));
        let output =
            run(&corpus_with(act_ending("CODE", day(2026, 10, 29))), &clock(), dated("2026-10-01"))
                .await
                .unwrap();
        assert_eq!(
            output.note.map(str::to_owned),
            Some(format!("{CODE_NOTE} {PAST_VERSION_NOTE}"))
        );
    }

    #[tokio::test]
    async fn get_act_without_a_chosen_date_never_says_past_version() {
        // Un texte abrogé lu sans date : « call without date » ne mènerait nulle part.
        let repealed = act_ending("LOI", day(2007, 2, 24));
        let output = run(&corpus_with(repealed), &clock(), input(TEXT_ID)).await.unwrap();
        assert_eq!(output.note, None);
    }

    #[tokio::test]
    async fn get_act_on_a_dated_ended_code_joins_both_notes() {
        let ended = act_ending("CODE", day(2007, 2, 24));
        let output = run(&corpus_with(ended), &clock(), dated("2007-01-01")).await.unwrap();
        assert_eq!(
            output.note.map(str::to_owned),
            Some(format!("{CODE_NOTE} {PAST_VERSION_NOTE}"))
        );
        // Un code encore en vigueur garde sa seule note.
        let current = act("CODE", toc(1, 1, "Titre"));
        let output = run(&corpus_with(current), &clock(), dated("2026-10-01")).await.unwrap();
        assert_eq!(output.note, Some(CODE_NOTE));
    }

    #[tokio::test]
    async fn output_metric_counts_the_returned_toc_entries() {
        use crate::audited::AuditMetric;
        let corpus = corpus_with(act("LOI", toc(2, 3, "Titre")));
        let wanted = GetActInput { toc_limit: Some(5), ..input(TEXT_ID) };

        let output = run(&corpus, &clock(), wanted).await.unwrap();

        assert_eq!(output.output_count_or_size(), 5);
        // Le total est celui de la table entière, pas de la page.
        assert_eq!(output.toc_total, 8);
    }

    #[tokio::test]
    async fn port_failures_become_the_get_act_messages() {
        let cases = [
            (
                CorpusError::NotFound { what: "LEGITEXT000033205014".to_owned() },
                ErrorCode::NotFound,
                "No text found for LEGITEXT000033205014. Check the id, or search with fr_search \
                 fond=LODA or CODE.",
            ),
            (
                CorpusError::TooLarge { detail: "32 MiB".to_owned() },
                ErrorCode::UpstreamError,
                "this text is too large for fr_get_act; read its articles with fr_get_text, or \
                 find them with fr_search fond=CODE.",
            ),
        ];
        for (port_error, code, message) in cases {
            let corpus = FakeCorpus::new();
            corpus.push_get_act(Err(port_error));
            let error = run(&corpus, &clock(), input(TEXT_ID)).await.unwrap_err();
            assert_eq!(failure(&error), (Some(code), message));
        }
        // Le nom d'outil des messages est celui de l'audit.
        assert_eq!(ToolName::FR_GET_ACT.as_str(), "fr_get_act");
    }

    #[tokio::test]
    async fn not_found_cites_the_bare_identifier_not_the_suffix() {
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Err(CorpusError::NotFound { what: "x".to_owned() }));

        let error =
            run(&corpus, &clock(), input("LEGITEXT000033205014_15-07-2020")).await.unwrap_err();

        assert!(error.message().starts_with("No version of LEGITEXT000033205014 is available on "));
    }

    #[tokio::test]
    async fn a_date_without_a_version_says_so_without_a_second_call() {
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Err(CorpusError::NotFound { what: "x".to_owned() }));
        let input = GetActInput { date: Some("1700-01-01".to_owned()), ..input(TEXT_ID) };

        let error = run(&corpus, &clock(), input).await.unwrap_err();

        assert_eq!(
            failure(&error),
            (
                Some(ErrorCode::NotFound),
                "No version of LEGITEXT000033205014 is available on 1700-01-01. If the id is \
                 right, the text may exist only from a later date: try a later date, or omit \
                 date."
            )
        );
        assert_eq!(corpus.calls(), 1);
    }

    #[tokio::test]
    async fn a_suffix_date_without_a_version_says_so_with_the_bare_identifier() {
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Err(CorpusError::NotFound { what: "x".to_owned() }));

        let error =
            run(&corpus, &clock(), input("LEGITEXT000033205014_06-01-1978")).await.unwrap_err();

        assert_eq!(
            failure(&error),
            (
                Some(ErrorCode::NotFound),
                "No version of LEGITEXT000033205014 is available on 1978-01-06. If the id is \
                 right, the text may exist only from a later date: try a later date, or omit \
                 date."
            )
        );
    }

    #[tokio::test]
    async fn an_unknown_text_without_a_date_keeps_the_generic_message() {
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Err(CorpusError::NotFound { what: "x".to_owned() }));

        let error = run(&corpus, &clock(), input(TEXT_ID)).await.unwrap_err();

        assert_eq!(
            failure(&error),
            (
                Some(ErrorCode::NotFound),
                "No text found for LEGITEXT000033205014. Check the id, or search with fr_search \
                 fond=LODA or CODE."
            )
        );
    }

    #[tokio::test]
    async fn a_dated_call_keeps_the_other_port_failures_unmasked() {
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Err(CorpusError::TooLarge { detail: "32 MiB".to_owned() }));
        let input = GetActInput { date: Some("2020-01-01".to_owned()), ..input(TEXT_ID) };

        let error = run(&corpus, &clock(), input).await.unwrap_err();

        assert_eq!(error.code(), Some(ErrorCode::UpstreamError));
        assert!(error.message().starts_with("this text is too large for fr_get_act"));
    }

    // ---- JORF (ADR-0041) --------------------------------------------------------------------

    fn jorf_act(
        has_consolidated_version: Option<bool>,
        inap: bool,
        dereferenced: bool,
        articles: Vec<JorfArticle>,
    ) -> JorfAct {
        use lf_domain::{
            contract::{Eli, Nor},
            entity::TextBody,
        };
        JorfAct {
            text_id: JorfTextId::parse("JORFTEXT000054341315").unwrap(),
            body: TextBody {
                title: Some(
                    "Arrêté du 26 juin 2026 relatif à la fixation du taux de l'intérêt légal"
                        .to_owned(),
                ),
                nature: Some("ARRETE".to_owned()),
                nor: Some(Nor::parse("ECOT2616798A").unwrap()),
                date_parution: Some(day(2026, 6, 30)),
                num_parution: Some("0151".to_owned()),
                jo_reference: Some("JORF n°0151 du 30 juin 2026".to_owned()),
                ..TextBody::default()
            },
            eli: Some(Eli::parse("/eli/arrete/2026/6/26/ECOT2616798A/jo/texte").unwrap()),
            has_consolidated_version,
            inap,
            dereferenced,
            articles,
        }
    }

    fn jorf_article(num: Option<&str>, text: &str) -> JorfArticle {
        use lf_domain::text::LongText;
        JorfArticle {
            num: num.map(str::to_owned),
            section_path: Vec::new(),
            text: LongText::from_plain(text).unwrap(),
        }
    }

    #[tokio::test]
    async fn get_act_on_jorf_renders_articles_notes_and_strips_suffix() {
        use crate::audited::AuditMetric;
        let articles = vec![
            jorf_article(Some("1"), "Premier article."),
            jorf_article(None, "Bloc non numéroté."),
            jorf_article(Some("3"), ""),
            jorf_article(None, ""),
        ];
        for (has_loda, expected_note) in [
            (Some(true), JORF_CONSOLIDATED_NOTE),
            (Some(false), JORF_NO_LODA_NOTE),
            (None, JORF_NOTE),
        ] {
            let corpus = FakeCorpus::new();
            corpus.push_get_jorf(Ok(jorf_act(has_loda, false, false, articles.clone())));
            let output =
                run(&corpus, &clock(), input("JORFTEXT000054341315_01-01-2999")).await.unwrap();
            assert_eq!(
                corpus.seen_requests(),
                [PortRequest::GetJorf(JorfTextId::parse("JORFTEXT000054341315").unwrap())]
            );
            assert_eq!(output.date, version("2026-06-30"));
            assert_eq!(output.toc, []);
            assert_eq!(output.toc_total, 4);
            assert_eq!(output.next_toc_offset, None);
            assert!(!output.restricted_access);
            assert_eq!(output.note, Some(expected_note));
            assert_eq!(
                output.text.as_deref(),
                Some("Article 1\nPremier article.\n\nBloc non numéroté.\n\nArticle 3")
            );
            assert_eq!(
                output.output_count_or_size(),
                u64::try_from(output.text.as_deref().unwrap().chars().count()).unwrap()
            );
        }
    }

    #[tokio::test]
    async fn get_act_on_jorf_rejects_date_and_invalid_offset() {
        let corpus = FakeCorpus::new();
        let dated_jorf =
            GetActInput { date: Some("2026-06-30".to_owned()), ..input("JORFTEXT000054341315") };
        let error = run(&corpus, &clock(), dated_jorf).await.unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::InvalidArg));
        assert!(error.message().contains("date is not supported for a JORFTEXT"));
        assert_eq!(corpus.calls(), 0);

        let bad_limit = GetActInput { toc_limit: Some(0), ..input("JORFTEXT000054341315") };
        let error = run(&corpus, &clock(), bad_limit).await.unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::InvalidArg));
        assert_eq!(corpus.calls(), 0);

        // Offset au-delà du total des articles : `invalid_arg` (égal ou strictement supérieur).
        for offset in [1, 2] {
            let corpus = FakeCorpus::new();
            corpus.push_get_jorf(Ok(jorf_act(
                Some(false),
                false,
                false,
                vec![jorf_article(Some("1"), "Seul.")],
            )));
            let past = GetActInput { toc_offset: Some(offset), ..input("JORFTEXT000054341315") };
            let error = run(&corpus, &clock(), past).await.unwrap_err();
            assert_eq!(error.code(), Some(ErrorCode::InvalidArg));
            assert!(error.message().contains("toc_total=1"));
        }

        // Estimation des métadonnées et bornes exactes de `paginate_jorf_articles`.
        let sample = jorf_act(Some(true), false, false, Vec::new());
        let expected_cost = estimate_chars(
            ACT_FIELDS,
            ACT_FIXED_CHARS
                + JORF_JSON_OVERHEAD
                + text_chars([
                    sample.body.title.as_deref(),
                    sample.body.nature.as_deref(),
                    sample.body.num_parution.as_deref(),
                    sample.body.jo_reference.as_deref(),
                    sample.body.nor.as_ref().map(lf_domain::contract::Nor::as_str),
                    sample.eli.as_ref().map(lf_domain::contract::Eli::as_str),
                    Some(JORF_CONSOLIDATED_NOTE),
                ]),
        );
        assert_eq!(jorf_metadata_cost(&sample, JORF_CONSOLIDATED_NOTE), expected_cost);

        // Bornes exactes : 1 article qui tient pile dans `room`, puis `room + 1` (tronqué),
        // puis 2 articles qui tiennent pile vs un 3e qui fait déborder `room`.
        let fixed = ResponseBudget::ESTIMATE_TARGET_CHARS - 20;
        let req = TocRequest::parse(Some(0), Some(10)).unwrap();
        let exact_one = paginate_jorf_articles(
            &[jorf_article(None, &"a".repeat(20)), jorf_article(None, "")],
            &req,
            fixed,
        )
        .unwrap();
        assert_eq!(exact_one.text.as_deref(), Some("a".repeat(20).as_str()));
        assert_eq!(exact_one.next_offset, None);

        let over_one =
            paginate_jorf_articles(&[jorf_article(None, &"a".repeat(21))], &req, fixed).unwrap();
        assert!(over_one.text.as_deref().unwrap().chars().count() <= 20);
        assert_eq!(over_one.next_offset, None);

        let two_exact = paginate_jorf_articles(
            &[
                jorf_article(None, &"a".repeat(9)),
                jorf_article(None, &"b".repeat(9)),
                jorf_article(None, "c"),
            ],
            &req,
            fixed,
        )
        .unwrap();
        assert_eq!(two_exact.text.as_deref(), Some("aaaaaaaaa\n\nbbbbbbbbb"));
        assert_eq!(two_exact.next_offset, Some(2));

        let empty_only = paginate_jorf_articles(&[jorf_article(None, "")], &req, fixed).unwrap();
        assert_eq!(empty_only.text, None);
        assert_eq!(empty_only.next_offset, None);
    }

    #[tokio::test]
    async fn get_act_on_jorf_protects_inap_and_dereferenced_texts() {
        use crate::audited::AuditMetric;
        for (inap, dereferenced) in [(true, false), (false, true), (true, true)] {
            let corpus = FakeCorpus::new();
            corpus.push_get_jorf(Ok(jorf_act(
                Some(false),
                inap,
                dereferenced,
                vec![jorf_article(Some("1"), "Nom personnel sensible.")],
            )));
            let output = run(&corpus, &clock(), input("JORFTEXT000054341315")).await.unwrap();
            assert!(output.restricted_access);
            assert_eq!(output.text, None);
            assert_eq!(output.toc_total, 0);
            assert_eq!(output.next_toc_offset, None);
            assert_eq!(output.note, Some(JORF_RESTRICTED_NOTE));
            assert_eq!(output.output_count_or_size(), 0);
        }
    }

    #[tokio::test]
    async fn get_act_on_jorf_paginates_and_caps_oversized_articles() {
        // Pagination classique par toc_offset / toc_limit.
        let corpus = FakeCorpus::new();
        corpus.push_get_jorf(Ok(jorf_act(
            Some(true),
            false,
            false,
            vec![
                jorf_article(Some("1"), "Un."),
                jorf_article(Some("2"), "Deux."),
                jorf_article(Some("3"), "Trois."),
            ],
        )));
        let page = GetActInput {
            toc_offset: Some(1),
            toc_limit: Some(1),
            ..input("JORFTEXT000054341315")
        };
        let output = run(&corpus, &clock(), page).await.unwrap();
        assert_eq!(output.text.as_deref(), Some("Article 2\nDeux."));
        assert_eq!(output.toc_total, 3);
        assert_eq!(output.next_toc_offset, Some(2));

        // Plusieurs gros articles : la coupe se fait entre articles sous la cible.
        let big = "Phrase de texte officiel. ".repeat(1_000);
        let corpus = FakeCorpus::new();
        corpus.push_get_jorf(Ok(jorf_act(
            Some(true),
            false,
            false,
            vec![
                jorf_article(Some("1"), &big),
                jorf_article(Some("2"), &big),
                jorf_article(Some("3"), &big),
            ],
        )));
        let output = run(&corpus, &clock(), input("JORFTEXT000054341315")).await.unwrap();
        assert_eq!(output.next_toc_offset, Some(1));
        assert!(output.text.as_deref().unwrap().starts_with("Article 1\n"));

        // Un seul article démesuré : gardé (next_toc_offset avance) et tronqué proprement.
        let huge = "Mot ".repeat(15_000);
        let corpus = FakeCorpus::new();
        corpus.push_get_jorf(Ok(jorf_act(
            Some(true),
            false,
            false,
            vec![jorf_article(Some("1"), &huge), jorf_article(Some("2"), "Fin.")],
        )));
        let output = run(&corpus, &clock(), input("JORFTEXT000054341315")).await.unwrap();
        assert_eq!(output.next_toc_offset, Some(1));
        assert!(
            output.text.as_deref().unwrap().chars().count() < ResponseBudget::ESTIMATE_TARGET_CHARS
        );

        // Date de parution absente : repli sur l'horloge ; 0 article : text None.
        let mut empty = jorf_act(Some(false), false, false, Vec::new());
        empty.body.date_parution = None;
        let corpus = FakeCorpus::new();
        corpus.push_get_jorf(Ok(empty));
        let output = run(&corpus, &clock(), input("JORFTEXT000054341315")).await.unwrap();
        assert_eq!(output.date, version("2026-10-29"));
        assert_eq!(output.text, None);
        assert_eq!(output.toc_total, 0);
        assert_eq!(output.next_toc_offset, None);

        // Port error sur JORFTEXT.
        let corpus = FakeCorpus::new();
        corpus.push_get_jorf(Err(CorpusError::NotFound { what: "/consult/jorf".to_owned() }));
        let error = run(&corpus, &clock(), input("JORFTEXT000054341315")).await.unwrap_err();
        assert_eq!(
            failure(&error),
            (
                Some(ErrorCode::NotFound),
                "No Journal officiel text found for JORFTEXT000054341315. Check the id, or \
                 search with fr_search fond=JORF."
            )
        );

        // Horloge hors plage sans date_parution : rejeté avant tout.
        let mut no_date = jorf_act(Some(false), false, false, Vec::new());
        no_date.body.date_parution = None;
        let corpus = FakeCorpus::new();
        corpus.push_get_jorf(Ok(no_date));
        let broken = FixedClock::new(DateTime::UNIX_EPOCH, day(2999, 1, 1));
        let error = run(&corpus, &broken, input("JORFTEXT000054341315")).await.unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::InvalidArg));
    }
}
