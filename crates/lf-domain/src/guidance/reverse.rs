//! Index inverse local des références Légifrance des fiches de Service-Public (ADR-0038).
//!
//! Permet de partir d'un texte ou d'un article de loi vers les fiches pratiques qui le citent,
//! sans appel réseau supplémentaire :
//!
//! - **Identifiant exact** (`legifrance_id`) : tout identifiant cible d'une URL reconnue par
//!   [`legifrance_target_id`] (`LEGIARTI`, `LEGITEXT`, `LEGISCTA`, `JORFTEXT`, `JURITEXT`…) ;
//! - **Article de code** (`cited_article`) : couple `(CodeKey, ArticleNum)` lu dans les `<Titre>`
//!   des liens Légifrance de la fiche, par correspondance exacte (y compris sur les deux bornes
//!   d'une plage) ou par inclusion dans une **plage numérique simple** (Q57 : même code, même
//!   préfixe, même tronc, sans numéro spécial ni suffixe latin ou alphabétique, écart
//!   `end - start <= SIMPLE_RANGE_MAX_SPAN`).
//!
//! **Budget (V-260, mesure du 2026-12-02 sur 3 773 fiches)** : 22 385 clés distinctes et 53 596
//! postings mesurés ; plafonds durs figés à [`REVERSE_INDEX_MAX_KEYS`] clés,
//! [`REVERSE_INDEX_MAX_POSTINGS`] postings et [`REVERSE_INDEX_MAX_TEXT_BYTES`] octets de texte.

use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    num::NonZeroU32,
};

use crate::{
    citation::{
        Ambiguity, ArticleNum, ArticlePrefix, CitationRef, CodeKey, CodeRef, ParseOptions,
        parse_with,
    },
    error::{DomainError, echo},
    id::AnyId,
    search::PageSize,
};

use super::{
    audience::Audience,
    id::SheetId,
    index::{GuidanceHit, GuidanceIndex, GuidancePage, IndexedPage, by_number, paginate},
    line::clean_line,
    references::legifrance_target_id,
    terms::GuidanceTerms,
};

/// Clés distinctes d'un index inverse, au plus (ADR-0038, V-260 : 22 385 mesurées).
pub const REVERSE_INDEX_MAX_KEYS: usize = 100_000;

/// Couples (clé, fiche) d'un index inverse, au plus (ADR-0038, V-260 : 53 596 mesurés).
pub const REVERSE_INDEX_MAX_POSTINGS: usize = 250_000;

/// Octets de texte gardés par un index inverse, au plus (identifiants, clés d'article et libellés
/// de plages internés ; ADR-0038, V-260).
pub const REVERSE_INDEX_MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;

/// Écart numérique maximal `end - start` d'une plage simple indexée en intervalle (Q57, V-260 :
/// max mesuré = 269, p99 = 41). Au-delà, seules les deux bornes restent indexées en exact.
pub const SIMPLE_RANGE_MAX_SPAN: u32 = 500;

/// Longueur minimale d'une citation `cited_article` dans le schéma MCP (05 §5.16).
pub const CITED_ARTICLE_MIN_CHARS: usize = 3;

/// Longueur maximale d'une citation `cited_article`, en caractères (05 §5.16).
pub const CITED_ARTICLE_MAX_CHARS: usize = 200;

/// Longueur minimale d'un `legifrance_id` dans le schéma MCP (05 §5.16).
pub const LEGIFRANCE_ID_MIN_CHARS: usize = 12;

/// Longueur maximale d'un `legifrance_id` dans le schéma MCP (05 §5.16).
pub const LEGIFRANCE_ID_MAX_CHARS: usize = 40;

/// Index inverse refusé : dépasse son budget de clés, de postings ou de texte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "reverse index over budget ({keys} keys, {postings} postings, {text_bytes} bytes of text at \
     most)"
)]
pub struct ReverseIndexTooLarge {
    keys: usize,
    postings: usize,
    text_bytes: usize,
}

/// Bornes d'un index inverse.
#[derive(Debug, Clone, Copy)]
struct ReverseBudget {
    keys: usize,
    postings: usize,
    text_bytes: usize,
}

/// Le budget de production (V-260).
const REVERSE_BUDGET: ReverseBudget = ReverseBudget {
    keys: REVERSE_INDEX_MAX_KEYS,
    postings: REVERSE_INDEX_MAX_POSTINGS,
    text_bytes: REVERSE_INDEX_MAX_TEXT_BYTES,
};

/// Mode de correspondance d'un résultat de recherche inverse (ADR-0038, Q57).
///
/// L'ordre des variantes classe la correspondance la plus précise en premier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReverseMatchKind {
    /// Identifiant Légifrance exact dans l'URL d'une référence (`exact_id`).
    ExactId,
    /// Article de code exact (ou borne d'une plage) dans le titre d'une référence (`exact_article`).
    ExactArticle,
    /// Article intermédiaire couvert par une plage numérique simple (`range`, Q57).
    Range,
}

impl ReverseMatchKind {
    /// Nom JSON du mode de correspondance (`exact_id`, `exact_article`, `range`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExactId => "exact_id",
            Self::ExactArticle => "exact_article",
            Self::Range => "range",
        }
    }
}

/// Article de code validé pour la recherche inverse (`cited_article`, ADR-0038).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ArticleQuery {
    code: CodeKey,
    num: ArticleNum,
}

impl ArticleQuery {
    /// Valide et normalise une citation d'un article d'un code connu.
    ///
    /// Refuse les chaînes au-delà de [`CITED_ARTICLE_MAX_CHARS`] caractères, les citations
    /// multiples, les plages, les sigles ambigus (`CP`, `CC`, `CE`…), les textes non codifiés et
    /// les codes absents du dictionnaire.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidCitedArticle`] si l'entrée ne désigne pas exactement un article d'un
    /// code connu.
    ///
    /// ```
    /// use lf_domain::{citation::CodeKey, guidance::ArticleQuery};
    ///
    /// let article = ArticleQuery::parse("Code civil, art. 1240")?;
    /// assert_eq!(article.code(), CodeKey::CodeCivil);
    /// assert_eq!(article.num_key(), "1240");
    /// # Ok::<(), lf_domain::DomainError>(())
    /// ```
    pub fn parse(input: &str) -> Result<Self, DomainError> {
        let invalid = || DomainError::InvalidCitedArticle { input: echo(input) };
        let trimmed = input.trim();
        if trimmed.chars().nth(CITED_ARTICLE_MAX_CHARS).is_some() {
            return Err(invalid());
        }
        let mut iter = parse_with(trimmed, &ParseOptions::default()).into_iter();
        let (Some(spanned), None) = (iter.next(), iter.next()) else {
            return Err(invalid());
        };
        if matches!(spanned.ambiguity, Some(Ambiguity::SigleAmbigu(_))) {
            return Err(invalid());
        }
        match spanned.value {
            CitationRef::CodeArticle { code: CodeRef::Known(code), article, .. }
                if article.range_to.is_none() =>
            {
                Ok(Self { code, num: article.num })
            }
            _ => Err(invalid()),
        }
    }

    /// Code du dictionnaire.
    #[must_use]
    pub const fn code(&self) -> CodeKey {
        self.code
    }

    /// Clé canonique du numéro d'article (`L1234-1`, `1240`, `1135 bis`…).
    #[must_use]
    pub fn num_key(&self) -> String {
        self.num.num_key()
    }
}

/// Cible d'une recherche inverse : identifiant Légifrance exact ou article de code.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ReverseTarget {
    /// Identifiant Légifrance exact (`LEGIARTI…`, `LEGITEXT…`, `LEGISCTA…`, `JORFTEXT…`…).
    LegifranceId(AnyId),
    /// Article d'un code connu.
    CitedArticle(ArticleQuery),
}

/// Critère validé d'une recherche Service-Public : rend les combinaisons illégales
/// irreprésentables et garantit `G3` par typage.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GuidanceCriterion {
    /// Recherche textuelle seule sur titres et résumés (jamais d'index inverse).
    Text(GuidanceTerms),
    /// Recherche inverse sur les références légales, éventuellement affinée par des mots.
    Reverse {
        /// Cible juridique cherchée.
        target: ReverseTarget,
        /// Mots d'affinage éventuels (intersection avec le classement BM25).
        terms: Option<GuidanceTerms>,
    },
}

/// Lien brut d'une fiche transmis au constructeur d'index inverse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReverseLink<'a> {
    /// Titre du lien (`<Titre>` d'une `<Reference>`), `None` pour `dc:source`.
    pub title: Option<&'a str>,
    /// URL brute du lien (filtrée par [`legifrance_target_id`]).
    pub url: &'a str,
}

/// Tronc numérique simple d'un article de code (Q57) : code, préfixe éventuel et segments
/// précédant le dernier rang numérique (`L162-1` → `(code, Some(L), [162])`, dernier = `1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SimpleStem {
    code: CodeKey,
    prefix: Option<ArticlePrefix>,
    parent: Vec<u32>,
}

/// Décompose un article simple (sans numéro spécial ni suffixe latin ou alphabétique) en son tronc
/// et son dernier entier.
fn split_simple(code: CodeKey, num: &ArticleNum) -> Option<(SimpleStem, u32)> {
    let is_simple = num.special.is_none()
        && num.latin.is_none()
        && num.latin_sub.is_none()
        && num.letters.is_none()
        && num.latin_after.is_none();
    if !is_simple {
        return None;
    }
    let (&last, parent) = num.base.split_last()?;
    Some((SimpleStem { code, prefix: num.prefix, parent: parent.to_vec() }, last))
}

/// Entrée d'une plage numérique simple dans `ReverseIndex::by_range`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RangePosting {
    page: u32,
    start: u32,
    end: u32,
    label: usize,
}

/// Correspondance trouvée pour une fiche dans un [`ReverseIndex`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReverseMatch {
    kind: ReverseMatchKind,
    matched_range: Option<String>,
}

/// Index inverse des références Légifrance d'un public, aligné sur les rangs de [`GuidanceIndex`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReverseIndex {
    by_id: BTreeMap<String, Vec<u32>>,
    by_article: BTreeMap<(CodeKey, String), Vec<u32>>,
    by_range: BTreeMap<SimpleStem, Vec<RangePosting>>,
    labels: Vec<String>,
    keys: usize,
    postings: usize,
}

impl ReverseIndex {
    /// Constructeur incrémental sous le budget de production (`V-260`).
    #[must_use]
    pub fn builder() -> ReverseIndexBuilder {
        ReverseIndexBuilder::with_budget(REVERSE_BUDGET)
    }

    /// Nombre total de clés distinctes indexées (IDs, articles et troncs de plages).
    #[must_use]
    pub const fn keys(&self) -> usize {
        self.keys
    }

    /// Nombre total de postings indexés.
    #[must_use]
    pub const fn postings(&self) -> usize {
        self.postings
    }

    /// Rangs des pages correspondant à `target`, avec leur meilleur mode de correspondance.
    fn match_target(&self, target: &ReverseTarget) -> BTreeMap<u32, ReverseMatch> {
        let mut matched: BTreeMap<u32, ReverseMatch> = BTreeMap::new();
        match target {
            ReverseTarget::LegifranceId(id) => {
                if let Some(pages) = self.by_id.get(id.as_str()) {
                    for &page in pages {
                        matched.insert(
                            page,
                            ReverseMatch { kind: ReverseMatchKind::ExactId, matched_range: None },
                        );
                    }
                }
            }
            ReverseTarget::CitedArticle(article) => {
                if let Some(pages) = self.by_article.get(&(article.code, article.num.num_key())) {
                    for &page in pages {
                        matched.insert(
                            page,
                            ReverseMatch {
                                kind: ReverseMatchKind::ExactArticle,
                                matched_range: None,
                            },
                        );
                    }
                }
                if let Some((stem, last)) = split_simple(article.code, &article.num)
                    && let Some(ranges) = self.by_range.get(&stem)
                {
                    // Par fiche non déjà trouvée en exact : plage la plus étroite, puis borne de
                    // début croissante pour un choix déterministe.
                    let mut best_range: BTreeMap<u32, (u32, u32, usize)> = BTreeMap::new();
                    for posting in ranges {
                        if matched.contains_key(&posting.page) {
                            continue;
                        }
                        // Les bornes elles-mêmes sont déjà dans `matched` (ligne ci-dessus) :
                        // l'intervalle fermé évite un `<` équivalent à `<=` sous mutation.
                        if (posting.start..=posting.end).contains(&last) {
                            let span = posting.end.saturating_sub(posting.start);
                            let candidate = (span, posting.start, posting.label);
                            let current = best_range.entry(posting.page).or_insert(candidate);
                            *current = (*current).min(candidate);
                        }
                    }
                    for (page, (_, _, label_idx)) in best_range {
                        let matched_range = self.labels.get(label_idx).cloned();
                        matched.insert(
                            page,
                            ReverseMatch { kind: ReverseMatchKind::Range, matched_range },
                        );
                    }
                }
            }
        }
        matched
    }
}

/// Constructeur incrémental d'un [`ReverseIndex`], borné par son budget (`V-260`).
pub struct ReverseIndexBuilder {
    budget: ReverseBudget,
    by_id: BTreeMap<String, Vec<u32>>,
    by_article: BTreeMap<(CodeKey, String), Vec<u32>>,
    by_range: BTreeMap<SimpleStem, Vec<RangePosting>>,
    label_ids: BTreeMap<String, usize>,
    labels: Vec<String>,
    keys: usize,
    postings: usize,
    text_bytes: usize,
}

impl ReverseIndexBuilder {
    fn with_budget(budget: ReverseBudget) -> Self {
        Self {
            budget,
            by_id: BTreeMap::new(),
            by_article: BTreeMap::new(),
            by_range: BTreeMap::new(),
            label_ids: BTreeMap::new(),
            labels: Vec::new(),
            keys: 0,
            postings: 0,
            text_bytes: 0,
        }
    }

    /// Ajoute les liens Légifrance de la page de rang `page_rank` ; s'arrête au premier
    /// dépassement du budget.
    ///
    /// Les liens hors grammaire ([`legifrance_target_id`]) sont ignorés ; les clés d'une même
    /// page sont dédupliquées avant comptage des postings.
    ///
    /// # Errors
    ///
    /// [`ReverseIndexTooLarge`] au-delà du budget de clés, de postings ou d'octets de texte.
    pub fn add_page<'a>(
        &mut self,
        page_rank: u32,
        links: impl IntoIterator<Item = ReverseLink<'a>>,
    ) -> Result<(), ReverseIndexTooLarge> {
        self.add_page_iter(page_rank, &mut links.into_iter())
    }

    fn add_page_iter<'a>(
        &mut self,
        page_rank: u32,
        links: &mut dyn Iterator<Item = ReverseLink<'a>>,
    ) -> Result<(), ReverseIndexTooLarge> {
        let mut ids: BTreeSet<&'a str> = BTreeSet::new();
        let mut articles: BTreeSet<(CodeKey, String)> = BTreeSet::new();
        let mut ranges: BTreeMap<(SimpleStem, u32, u32), String> = BTreeMap::new();
        let options = ParseOptions::default();

        for link in links {
            let Some(target_id) = legifrance_target_id(link.url) else { continue };
            ids.insert(target_id);
            let Some(raw_title) = link.title else { continue };
            let title = clean_line(raw_title);
            if title.is_empty() {
                continue;
            }
            for citation in parse_with(&title, &options) {
                // Parité voulue avec `doctrine::cited` (ADR-0032) : tout code reconnu du
                // dictionnaire est indexé sans filtre supplémentaire sur `SigleAmbigu`.
                let CitationRef::CodeArticle { code: CodeRef::Known(code), article, .. } =
                    citation.value
                else {
                    continue;
                };
                let start_key = article.num.num_key();
                articles.insert((code, start_key.clone()));
                if let Some(end) = &article.range_to {
                    let end_key = end.num_key();
                    articles.insert((code, end_key.clone()));
                    if let (Some((start_stem, start_last)), Some((end_stem, end_last))) =
                        (split_simple(code, &article.num), split_simple(code, end))
                        && start_stem == end_stem
                        && let Some(span) = end_last.checked_sub(start_last)
                        && (2..=SIMPLE_RANGE_MAX_SPAN).contains(&span)
                    {
                        let label = format!("{}, art. {start_key} à {end_key}", code.title());
                        ranges.entry((start_stem, start_last, end_last)).or_insert(label);
                    }
                }
            }
        }

        for id in ids {
            self.insert_id(id, page_rank)?;
        }
        for (code, num_key) in articles {
            self.insert_article(code, num_key, page_rank)?;
        }
        for ((stem, start, end), label) in ranges {
            self.insert_range(stem, start, end, label, page_rank)?;
        }
        Ok(())
    }

    /// Finalise l'index construit.
    #[must_use]
    pub fn finish(self) -> ReverseIndex {
        ReverseIndex {
            by_id: self.by_id,
            by_article: self.by_article,
            by_range: self.by_range,
            labels: self.labels,
            keys: self.keys,
            postings: self.postings,
        }
    }

    const fn over(&self) -> ReverseIndexTooLarge {
        ReverseIndexTooLarge {
            keys: self.budget.keys,
            postings: self.budget.postings,
            text_bytes: self.budget.text_bytes,
        }
    }

    fn count_key(&mut self, text_bytes: usize) -> Result<(), ReverseIndexTooLarge> {
        self.keys = self.keys.saturating_add(1);
        if self.keys > self.budget.keys {
            return Err(self.over());
        }
        self.count_text(text_bytes)
    }

    fn count_posting(&mut self) -> Result<(), ReverseIndexTooLarge> {
        self.postings = self.postings.saturating_add(1);
        if self.postings > self.budget.postings {
            return Err(self.over());
        }
        Ok(())
    }

    fn count_text(&mut self, bytes: usize) -> Result<(), ReverseIndexTooLarge> {
        self.text_bytes = self.text_bytes.saturating_add(bytes);
        if self.text_bytes > self.budget.text_bytes {
            return Err(self.over());
        }
        Ok(())
    }

    fn insert_id(&mut self, id: &str, page: u32) -> Result<(), ReverseIndexTooLarge> {
        self.count_posting()?;
        if let Some(pages) = self.by_id.get_mut(id) {
            pages.push(page);
            return Ok(());
        }
        self.count_key(id.len())?;
        self.by_id.insert(id.to_owned(), vec![page]);
        Ok(())
    }

    fn insert_article(
        &mut self,
        code: CodeKey,
        num_key: String,
        page: u32,
    ) -> Result<(), ReverseIndexTooLarge> {
        self.count_posting()?;
        let text_len = num_key.len();
        let key = (code, num_key);
        if let Some(known) = self.by_article.get_mut(&key) {
            known.push(page);
            return Ok(());
        }
        self.count_key(text_len)?;
        self.by_article.insert(key, vec![page]);
        Ok(())
    }

    fn insert_range(
        &mut self,
        stem: SimpleStem,
        start: u32,
        end: u32,
        label: String,
        page: u32,
    ) -> Result<(), ReverseIndexTooLarge> {
        self.count_posting()?;
        let label_idx = self.intern_label(label)?;
        let posting = RangePosting { page, start, end, label: label_idx };
        if let Some(known) = self.by_range.get_mut(&stem) {
            known.push(posting);
            return Ok(());
        }
        self.count_key(0)?;
        self.by_range.insert(stem, vec![posting]);
        Ok(())
    }

    fn intern_label(&mut self, label: String) -> Result<usize, ReverseIndexTooLarge> {
        if let Some(&idx) = self.label_ids.get(&label) {
            return Ok(idx);
        }
        self.count_text(label.len())?;
        let idx = self.labels.len();
        self.label_ids.insert(label.clone(), idx);
        self.labels.push(label);
        Ok(idx)
    }
}

/// Candidat de recherche inverse avant déduplication entre publics et pagination.
struct ReverseCandidate<'a> {
    audience: Audience,
    page: &'a IndexedPage,
    matched: ReverseMatch,
    score: f64,
}

/// Cherche `target` (éventuellement affiné par `terms`) dans les index inverses donnés, publics
/// dans l'ordre de [`AudienceFilter::audiences`](super::AudienceFilter::audiences), et rend la
/// page demandée.
///
/// Un numéro présent dans plusieurs publics n'est rendu qu'une fois : le meilleur mode de
/// correspondance l'emporte (`ExactId` / `ExactArticle` avant `Range`), puis le premier public
/// (`Particuliers` avant `Entreprendre`). Classement : mode de correspondance, score BM25
/// décroissant si `terms` est présent, puis numéro croissant.
pub fn search_reverse<'a>(
    archives: impl IntoIterator<Item = (Audience, &'a GuidanceIndex, &'a ReverseIndex)>,
    target: &ReverseTarget,
    terms: Option<&GuidanceTerms>,
    page: NonZeroU32,
    page_size: PageSize,
) -> GuidancePage {
    search_reverse_iter(&mut archives.into_iter(), target, terms, page, page_size)
}

fn search_reverse_iter<'a>(
    archives: &mut dyn Iterator<Item = (Audience, &'a GuidanceIndex, &'a ReverseIndex)>,
    target: &ReverseTarget,
    terms: Option<&GuidanceTerms>,
    page: NonZeroU32,
    page_size: PageSize,
) -> GuidancePage {
    let mut by_sheet: BTreeMap<&'a SheetId, ReverseCandidate<'a>> = BTreeMap::new();
    for (audience, index, reverse) in archives {
        let matched = reverse.match_target(target);
        if matched.is_empty() {
            continue;
        }
        let scores = terms.map(|t| index.ranked_scores(t));
        for (rank, found) in matched {
            let Some(indexed) = usize::try_from(rank).ok().and_then(|i| index.pages().get(i))
            else {
                continue;
            };
            let score = match &scores {
                Some(map) => {
                    let Some(&score) = map.get(&rank) else { continue };
                    score
                }
                None => 0.0,
            };
            let candidate = ReverseCandidate { audience, page: indexed, matched: found, score };
            match by_sheet.entry(&indexed.id) {
                Entry::Vacant(slot) => {
                    slot.insert(candidate);
                }
                Entry::Occupied(mut slot) => {
                    if candidate.matched.kind < slot.get().matched.kind {
                        slot.insert(candidate);
                    }
                }
            }
        }
    }
    let mut found: Vec<ReverseCandidate<'a>> = by_sheet.into_values().collect();
    found.sort_by(|left, right| {
        left.matched
            .kind
            .cmp(&right.matched.kind)
            .then_with(|| right.score.total_cmp(&left.score))
            .then_with(|| by_number(&left.page.id, &right.page.id))
    });
    paginate(found, page, page_size, |candidate| GuidanceHit {
        audience: candidate.audience,
        id: candidate.page.id.clone(),
        kind: candidate.page.kind,
        title: candidate.page.title.clone(),
        path: candidate.page.path.clone(),
        updated: candidate.page.updated,
        source_url: candidate.page.source_url.clone(),
        match_kind: Some(candidate.matched.kind),
        matched_range: candidate.matched.matched_range,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    use super::*;
    use crate::{
        citation::{LatinAdverb, SpecialNum},
        guidance::{GuidanceKind, ServicePublicUrl},
    };

    const ART_1: &str = "https://www.legifrance.gouv.fr/codes/article_lc/LEGIARTI000025938454";
    const SEC_1: &str =
        "https://www.legifrance.gouv.fr/codes/section_lc/LEGITEXT000025024948/LEGISCTA000025025791";
    const SEC_2: &str =
        "https://www.legifrance.gouv.fr/codes/section_lc/LEGITEXT000006070721/LEGISCTA000006150009";
    const JORF_1: &str = "https://www.legifrance.gouv.fr/jorf/id/JORFTEXT000051393086";

    fn page(audience: Audience, id: &str, title: &str, summary: &str) -> IndexedPage {
        let id = SheetId::parse(id).unwrap();
        IndexedPage {
            source_url: ServicePublicUrl::read(None, audience, &id),
            kind: GuidanceKind::Sheet,
            id,
            title: title.to_owned(),
            path: Vec::new(),
            summary: summary.to_owned(),
            updated: None,
        }
    }

    fn build_reverse(pages: &[Vec<(Option<&str>, &str)>]) -> ReverseIndex {
        let mut builder = ReverseIndex::builder();
        for (rank, links) in pages.iter().enumerate() {
            builder
                .add_page(
                    u32::try_from(rank).unwrap(),
                    links.iter().map(|&(title, url)| ReverseLink { title, url }),
                )
                .unwrap();
        }
        builder.finish()
    }

    #[test]
    fn match_kind_names_and_order_are_fixed() {
        assert_eq!(ReverseMatchKind::ExactId.as_str(), "exact_id");
        assert_eq!(ReverseMatchKind::ExactArticle.as_str(), "exact_article");
        assert_eq!(ReverseMatchKind::Range.as_str(), "range");
        assert!(ReverseMatchKind::ExactId < ReverseMatchKind::ExactArticle);
        assert!(ReverseMatchKind::ExactArticle < ReverseMatchKind::Range);
    }

    #[test]
    fn article_query_accepts_one_known_code_article_and_rejects_everything_else() {
        let civil = ArticleQuery::parse("  Code civil, art. 1240  ").unwrap();
        assert_eq!(civil.code(), CodeKey::CodeCivil);
        assert_eq!(civil.num_key(), "1240");

        let travail = ArticleQuery::parse("article L. 1234-1 du code du travail").unwrap();
        assert_eq!(travail.code(), CodeKey::CodeDuTravail);
        assert_eq!(travail.num_key(), "L1234-1");

        let dila_alias =
            ArticleQuery::parse("Code des procédures civiles de l'exécution : article L162-1")
                .unwrap();
        assert_eq!(dila_alias.code(), CodeKey::CodeDesProceduresCivilesDExecution);
        assert_eq!(dila_alias.num_key(), "L162-1");

        // Exactement à la borne de 200 caractères : accepté ; 201 caractères : refusé.
        let pad_ok = " ".repeat(CITED_ARTICLE_MAX_CHARS - "Code civil,art. 1240".len());
        let at_max = format!("Code civil,{pad_ok}art. 1240");
        assert_eq!(at_max.chars().count(), CITED_ARTICLE_MAX_CHARS);
        assert!(ArticleQuery::parse(&at_max).is_ok());

        let over_max = format!("Code civil, {pad_ok}art. 1240");
        assert_eq!(over_max.chars().count(), CITED_ARTICLE_MAX_CHARS + 1);
        assert!(ArticleQuery::parse(&over_max).is_err());

        for bad in [
            "",
            "   ",
            "ab",
            "aucune citation ici",
            "Code civil : articles 1240 à 1242",
            "Code civil, art. 1240 ; Code civil, art. 1241",
            "article 121-3 CP",
            "art. L. 52-8 CE",
            "article 9",
            "article 12 du code imaginaire",
            "article 3 de la loi n° 89-462 du 6 juillet 1989",
            "LEGIARTI000025938454",
        ] {
            assert!(ArticleQuery::parse(bad).is_err());
        }
    }

    #[test]
    fn split_simple_accepts_plain_numbers_and_rejects_every_non_simple_field() {
        let plain: ArticleNum = "L162-3".parse().unwrap();
        assert_eq!(
            split_simple(CodeKey::CodeCivil, &plain),
            Some((
                SimpleStem {
                    code: CodeKey::CodeCivil,
                    prefix: Some(ArticlePrefix::L),
                    parent: vec![162],
                },
                3,
            ))
        );

        let no_prefix: ArticleNum = "1240".parse().unwrap();
        assert_eq!(
            split_simple(CodeKey::CodeCivil, &no_prefix),
            Some((SimpleStem { code: CodeKey::CodeCivil, prefix: None, parent: Vec::new() }, 1240))
        );

        let with_special = ArticleNum {
            prefix: None,
            special: Some(SpecialNum::Premier),
            base: vec![1],
            latin: None,
            latin_sub: None,
            letters: None,
            latin_after: None,
        };
        let with_latin = ArticleNum {
            prefix: None,
            special: None,
            base: vec![1240],
            latin: Some(LatinAdverb::Bis),
            latin_sub: None,
            letters: None,
            latin_after: None,
        };
        let with_latin_sub = ArticleNum {
            prefix: None,
            special: None,
            base: vec![1240],
            latin: None,
            latin_sub: Some(0),
            letters: None,
            latin_after: None,
        };
        let with_letters = ArticleNum {
            prefix: None,
            special: None,
            base: vec![1240],
            latin: None,
            latin_sub: None,
            letters: Some("A".to_owned()),
            latin_after: None,
        };
        let with_latin_after = ArticleNum {
            prefix: None,
            special: None,
            base: vec![1240],
            latin: None,
            latin_sub: None,
            letters: None,
            latin_after: Some(LatinAdverb::Ter),
        };
        let empty_base = ArticleNum {
            prefix: None,
            special: None,
            base: Vec::new(),
            latin: None,
            latin_sub: None,
            letters: None,
            latin_after: None,
        };
        for rejected in
            [with_special, with_latin, with_latin_sub, with_letters, with_latin_after, empty_base]
        {
            assert_eq!(split_simple(CodeKey::CodeCivil, &rejected), None);
        }
    }

    fn fixture_index_and_reverse() -> (GuidanceIndex, ReverseIndex) {
        let index = GuidanceIndex::build([
            page(Audience::Particuliers, "F10", "Saisie bancaire", "Solde"),
            page(Audience::Particuliers, "F20", "Responsabilité civile", "Dommage"),
            page(Audience::Particuliers, "F30", "Plage large et bornes", "Bornes"),
        ])
        .unwrap();
        let reverse = build_reverse(&[
            vec![
                (
                    Some("Code des procédures civiles de l'exécution : articles L162-1 à L162-5"),
                    SEC_1,
                ),
                (Some("Code des procédures civiles d'exécution : article R162-7"), ART_1),
                (Some("Décret n°2025-293 du 29 mars 2025"), JORF_1),
                (None, "https://example.org/hors-legifrance"),
                (None, SEC_1),
                (Some("   "), SEC_1),
            ],
            vec![
                // Deux plages recouvrantes sur la même fiche : la plus étroite gagne.
                (Some("Code civil : articles 1230 à 1250"), SEC_1),
                (Some("Code civil : articles 1238 à 1242"), SEC_2),
            ],
            vec![
                // Écart = 1 : aucun entier intermédiaire, pas d'entrée de plage.
                (Some("Code civil : articles 10 à 11"), SEC_1),
                // Écart = 500 : inclus dans la plage simple.
                (Some("Code civil : articles 1000 à 1500"), SEC_2),
                // Écart = 501 : trop large pour la plage, mais bornes indexées.
                (Some("Code du travail : articles L1000 à L1501"), ART_1),
            ],
        ]);
        (index, reverse)
    }

    #[test]
    fn exact_id_and_exact_article_bounds_match_in_reverse_index() {
        let (index, reverse) = fixture_index_and_reverse();
        let one = NonZeroU32::new(1).unwrap();
        let ten = PageSize::new(10).unwrap();

        for (raw_id, expected_ids) in [
            ("LEGIARTI000025938454", vec!["F10", "F30"]),
            ("LEGISCTA000025025791", vec!["F10", "F20", "F30"]),
            ("JORFTEXT000051393086", vec!["F10"]),
            ("LEGIARTI999999999999", Vec::new()),
        ] {
            let target = ReverseTarget::LegifranceId(AnyId::parse(raw_id).unwrap());
            let found = search_reverse(
                [(Audience::Particuliers, &index, &reverse)],
                &target,
                None,
                one,
                ten,
            );
            let ids: Vec<&str> = found.hits.iter().map(|h| h.id.as_str()).collect();
            assert_eq!(ids, expected_ids);
            assert!(found.hits.iter().all(|h| h.match_kind == Some(ReverseMatchKind::ExactId)));
            assert!(found.hits.iter().all(|h| h.matched_range.is_none()));
        }

        for bound in [
            "Code des procédures civiles d'exécution, art. L162-1",
            "Code des procédures civiles d'exécution, art. L162-5",
            "Code des procédures civiles d'exécution, art. R162-7",
        ] {
            let target = ReverseTarget::CitedArticle(ArticleQuery::parse(bound).unwrap());
            let found = search_reverse(
                [(Audience::Particuliers, &index, &reverse)],
                &target,
                None,
                one,
                ten,
            );
            assert_eq!(found.hits.len(), 1);
            assert_eq!(found.hits[0].id.as_str(), "F10");
            assert_eq!(found.hits[0].match_kind, Some(ReverseMatchKind::ExactArticle));
            assert_eq!(found.hits[0].matched_range, None);
        }
    }

    #[test]
    fn q57_simple_ranges_match_interiors_enforce_span_and_exclude_suffixes() {
        let (index, reverse) = fixture_index_and_reverse();
        let one = NonZeroU32::new(1).unwrap();
        let ten = PageSize::new(10).unwrap();

        let mid = ReverseTarget::CitedArticle(
            ArticleQuery::parse("Code des procédures civiles d'exécution, art. L162-3").unwrap(),
        );
        let found =
            search_reverse([(Audience::Particuliers, &index, &reverse)], &mid, None, one, ten);
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].id.as_str(), "F10");
        assert_eq!(found.hits[0].match_kind, Some(ReverseMatchKind::Range));
        assert_eq!(
            found.hits[0].matched_range.as_deref(),
            Some("Code des procédures civiles d'exécution, art. L162-1 à L162-5")
        );

        for excluded in [
            "Code des procédures civiles d'exécution, art. L162-3 bis",
            "Code des procédures civiles d'exécution, art. L162-3 A",
            "Code des procédures civiles d'exécution, art. R162-3",
            "Code des procédures civiles d'exécution, art. L162-3-1",
            "Code des procédures civiles d'exécution, art. L162-6",
        ] {
            let target = ReverseTarget::CitedArticle(ArticleQuery::parse(excluded).unwrap());
            let found = search_reverse(
                [(Audience::Particuliers, &index, &reverse)],
                &target,
                None,
                one,
                ten,
            );
            assert_eq!(found.total, 0);
        }

        // Exact bat Range sur la même fiche : F20 porte la plage 1230..=1250 et la borne 1238.
        let art_1238 =
            ReverseTarget::CitedArticle(ArticleQuery::parse("Code civil, art. 1238").unwrap());
        let found =
            search_reverse([(Audience::Particuliers, &index, &reverse)], &art_1238, None, one, ten);
        assert_eq!(found.hits.len(), 2);
        assert_eq!(found.hits[0].id.as_str(), "F20");
        assert_eq!(found.hits[0].match_kind, Some(ReverseMatchKind::ExactArticle));
        assert_eq!(found.hits[0].matched_range, None);
        assert_eq!(found.hits[1].id.as_str(), "F30");
        assert_eq!(found.hits[1].match_kind, Some(ReverseMatchKind::Range));

        let art_1240 =
            ReverseTarget::CitedArticle(ArticleQuery::parse("Code civil, art. 1240").unwrap());
        let found =
            search_reverse([(Audience::Particuliers, &index, &reverse)], &art_1240, None, one, ten);
        assert_eq!(found.hits.len(), 2);
        assert_eq!(found.hits[0].id.as_str(), "F20");
        assert_eq!(found.hits[0].matched_range.as_deref(), Some("Code civil, art. 1238 à 1242"));
        assert_eq!(found.hits[1].id.as_str(), "F30");
        assert_eq!(found.hits[1].matched_range.as_deref(), Some("Code civil, art. 1000 à 1500"));

        let too_wide_mid = ReverseTarget::CitedArticle(
            ArticleQuery::parse("Code du travail, art. L1250").unwrap(),
        );
        assert_eq!(
            search_reverse(
                [(Audience::Particuliers, &index, &reverse)],
                &too_wide_mid,
                None,
                one,
                ten
            )
            .total,
            0
        );
        for bound in ["Code du travail, art. L1000", "Code du travail, art. L1501"] {
            let target = ReverseTarget::CitedArticle(ArticleQuery::parse(bound).unwrap());
            let found = search_reverse(
                [(Audience::Particuliers, &index, &reverse)],
                &target,
                None,
                one,
                ten,
            );
            assert_eq!(found.hits.len(), 1);
            assert_eq!(found.hits[0].id.as_str(), "F30");
            assert_eq!(found.hits[0].match_kind, Some(ReverseMatchKind::ExactArticle));
        }
    }

    #[test]
    fn exact_article_beats_range_and_terms_narrow_and_rank_results() {
        let part_index = GuidanceIndex::build([
            page(Audience::Particuliers, "F1", "Bail locatif", "Loyer"),
            page(Audience::Particuliers, "F2", "Caution et loyer", "Garantie"),
            page(Audience::Particuliers, "F2408", "Partagée plage", "Loyer"),
        ])
        .unwrap();
        let part_reverse = build_reverse(&[
            vec![(Some("Code civil : articles 1238 à 1242"), SEC_1)],
            vec![(Some("Code civil : article 1240"), SEC_1)],
            vec![(Some("Code civil : articles 1238 à 1242"), SEC_1)],
        ]);
        let pro_index = GuidanceIndex::build([
            page(Audience::Entreprendre, "F2408", "Partagée exacte", "Loyer"),
            page(Audience::Entreprendre, "F2", "Doublon exact", "Loyer"),
        ])
        .unwrap();
        let pro_reverse = build_reverse(&[
            vec![(Some("Code civil : article 1240"), SEC_1)],
            vec![(Some("Code civil : article 1240"), SEC_1)],
        ]);
        let target =
            ReverseTarget::CitedArticle(ArticleQuery::parse("Code civil, art. 1240").unwrap());
        let one = NonZeroU32::new(1).unwrap();
        let ten = PageSize::new(10).unwrap();

        // Sans mots : ExactArticle avant Range ; F2 reste Particuliers à mode égal, F2408 bascule
        // sur Entreprendre car ExactArticle bat Range.
        let found = search_reverse(
            [
                (Audience::Particuliers, &part_index, &part_reverse),
                (Audience::Entreprendre, &pro_index, &pro_reverse),
            ],
            &target,
            None,
            one,
            ten,
        );
        let rows: Vec<(&str, &str, Option<ReverseMatchKind>)> =
            found.hits.iter().map(|h| (h.audience.name(), h.id.as_str(), h.match_kind)).collect();
        assert_eq!(
            rows,
            [
                ("particuliers", "F2", Some(ReverseMatchKind::ExactArticle)),
                ("entreprendre", "F2408", Some(ReverseMatchKind::ExactArticle)),
                ("particuliers", "F1", Some(ReverseMatchKind::Range)),
            ]
        );

        // Affinage par `terms` : filtre sur les pages portant le mot, trié par mode puis BM25.
        let terms = GuidanceTerms::parse("bail").unwrap();
        let narrowed = search_reverse(
            [(Audience::Particuliers, &part_index, &part_reverse)],
            &target,
            Some(&terms),
            one,
            ten,
        );
        assert_eq!(narrowed.hits.len(), 1);
        assert_eq!(narrowed.hits[0].id.as_str(), "F1");

        // Affinage BM25 départage deux fiches de même mode.
        let loyer = GuidanceTerms::parse("loyer").unwrap();
        let two_ranges_index = GuidanceIndex::build([
            page(Audience::Particuliers, "F10", "Autre sujet", "Loyer"),
            page(Audience::Particuliers, "F20", "Loyer principal", "Loyer"),
        ])
        .unwrap();
        let two_ranges_rev = build_reverse(&[
            vec![(Some("Code civil : articles 1238 à 1242"), SEC_1)],
            vec![(Some("Code civil : articles 1238 à 1242"), SEC_1)],
        ]);
        let ranked = search_reverse(
            [(Audience::Particuliers, &two_ranges_index, &two_ranges_rev)],
            &target,
            Some(&loyer),
            one,
            ten,
        );
        let ids: Vec<&str> = ranked.hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["F20", "F10"]);
    }

    #[test]
    fn equal_span_ranges_break_ties_by_start_and_deduplicate_per_page() {
        let index = GuidanceIndex::build([page(Audience::Particuliers, "F1", "Test", "")]).unwrap();
        let reverse = build_reverse(&[vec![
            (Some("Code civil : articles 1239 à 1243"), SEC_1),
            (Some("Code civil : articles 1238 à 1242"), SEC_2),
            // Doublon exact sur la même page : ne crée qu'un posting.
            (Some("Code civil : articles 1238 à 1242"), SEC_2),
        ]]);
        // Clés : 2 IDs + 4 bornes (1238, 1239, 1242, 1243) + 1 tronc de plage = 7.
        // Postings : 2 IDs + 4 bornes + 2 plages = 8.
        assert_eq!((reverse.keys(), reverse.postings()), (7, 8));

        let target =
            ReverseTarget::CitedArticle(ArticleQuery::parse("Code civil, art. 1240").unwrap());
        let found = search_reverse(
            [(Audience::Particuliers, &index, &reverse)],
            &target,
            None,
            NonZeroU32::new(1).unwrap(),
            PageSize::new(10).unwrap(),
        );
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].matched_range.as_deref(), Some("Code civil, art. 1238 à 1242"));

        // Même résultat si la plage au début plus grand arrive d'abord dans `by_range`.
        let mut ordered = ReverseIndex::builder();
        ordered
            .add_page(
                0,
                [ReverseLink { title: Some("Code civil : articles 1239 à 1243"), url: SEC_1 }],
            )
            .unwrap();
        ordered
            .add_page(
                0,
                [ReverseLink { title: Some("Code civil : articles 1238 à 1242"), url: SEC_2 }],
            )
            .unwrap();
        let ordered_rev = ordered.finish();
        let found_ordered = search_reverse(
            [(Audience::Particuliers, &index, &ordered_rev)],
            &target,
            None,
            NonZeroU32::new(1).unwrap(),
            PageSize::new(10).unwrap(),
        );
        assert_eq!(found_ordered.hits.len(), 1);
        assert_eq!(
            found_ordered.hits[0].matched_range.as_deref(),
            Some("Code civil, art. 1238 à 1242")
        );
    }

    #[test]
    fn non_simple_cross_stem_and_inverted_ranges_index_only_bounds() {
        let index = GuidanceIndex::build([page(Audience::Particuliers, "F1", "Test", "")]).unwrap();
        let reverse = build_reverse(&[vec![
            // Troncs différents (`L1234-` vs `L1235-`) malgré `5 - 1 == 4` dans `2..=500`.
            (Some("Code du travail : articles L1234-1 à L1235-5"), SEC_1),
            // Borne suffixée (`bis`).
            (Some("Code civil : articles 1240 bis à 1244"), SEC_2),
            // Plage inversée (`1242` > `1238`).
            (Some("Code civil : articles 1242 à 1238"), SEC_1),
        ]]);
        // 2 IDs + 6 bornes distinctes (`L1234-1`, `L1235-5`, `1240 bis`, `1244`, `1242`, `1238`),
        // 0 tronc de plage.
        assert_eq!((reverse.keys(), reverse.postings()), (8, 8));

        let one = NonZeroU32::new(1).unwrap();
        let ten = PageSize::new(10).unwrap();
        for interior in
            ["Code du travail, art. L1234-3", "Code civil, art. 1241", "Code civil, art. 1240"]
        {
            let target = ReverseTarget::CitedArticle(ArticleQuery::parse(interior).unwrap());
            assert_eq!(
                search_reverse(
                    [(Audience::Particuliers, &index, &reverse)],
                    &target,
                    None,
                    one,
                    ten
                )
                .total,
                0,
                "{interior}"
            );
        }
        for bound in [
            "Code du travail, art. L1234-1",
            "Code du travail, art. L1235-5",
            "Code civil, art. 1240 bis",
            "Code civil, art. 1244",
            "Code civil, art. 1242",
            "Code civil, art. 1238",
        ] {
            let target = ReverseTarget::CitedArticle(ArticleQuery::parse(bound).unwrap());
            let found = search_reverse(
                [(Audience::Particuliers, &index, &reverse)],
                &target,
                None,
                one,
                ten,
            );
            assert_eq!(found.hits.len(), 1, "{bound}");
            assert_eq!(found.hits[0].match_kind, Some(ReverseMatchKind::ExactArticle), "{bound}");
        }
    }

    #[test]
    fn adjacent_bounds_create_no_range_posting_while_span_two_does() {
        let adjacent = build_reverse(&[vec![(Some("Code civil : articles 10 à 11"), SEC_1)]]);
        // 1 ID + 2 bornes = 3 clés, 3 postings (aucune plage).
        assert_eq!((adjacent.keys(), adjacent.postings()), (3, 3));

        let span_two = build_reverse(&[vec![(Some("Code civil : articles 10 à 12"), SEC_1)]]);
        // 1 ID + 2 bornes + 1 tronc de plage = 4 clés, 4 postings.
        assert_eq!((span_two.keys(), span_two.postings()), (4, 4));
    }

    #[test]
    fn builder_enforces_keys_postings_and_text_budgets_at_exact_boundaries() {
        let link = ReverseLink { title: Some("Code civil : articles 10 à 12"), url: SEC_1 };
        // Une fiche : 1 ID (20 o) + 2 articles ("10", "12" = 4 o) + 1 tronc + label ("Code civil, art. 10 à 12" = 25 o)
        // Total : 4 clés, 4 postings, 49 octets.
        let label_bytes = "Code civil, art. 10 à 12".len();
        let total_bytes = 20 + 2 + 2 + label_bytes;

        let exact = ReverseBudget { keys: 4, postings: 4, text_bytes: total_bytes };
        let mut ok = ReverseIndexBuilder::with_budget(exact);
        assert!(ok.add_page(0, [link]).is_ok());
        // Une deuxième fiche avec la même plage réutilise les mêmes clés et le même libellé interné.
        let reuse = ReverseBudget { keys: 4, postings: 8, text_bytes: total_bytes };
        let mut two = ReverseIndexBuilder::with_budget(reuse);
        assert!(two.add_page(0, [link]).is_ok());
        assert!(two.add_page(1, [link]).is_ok());
        let built = two.finish();
        assert_eq!((built.keys(), built.postings()), (4, 8));

        // 1 clé de moins → ReverseIndexTooLarge.
        let mut low_keys = ReverseIndexBuilder::with_budget(ReverseBudget { keys: 3, ..exact });
        assert_eq!(
            low_keys.add_page(0, [link]),
            Err(ReverseIndexTooLarge { keys: 3, postings: 4, text_bytes: total_bytes })
        );

        // 1 posting de moins → ReverseIndexTooLarge.
        let mut low_postings =
            ReverseIndexBuilder::with_budget(ReverseBudget { postings: 3, ..exact });
        let err = low_postings.add_page(0, [link]).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "reverse index over budget (4 keys, 3 postings, {total_bytes} bytes of text at most)"
            )
        );

        // 1 octet de texte de moins → ReverseIndexTooLarge.
        let mut low_text = ReverseIndexBuilder::with_budget(ReverseBudget {
            text_bytes: total_bytes - 1,
            ..exact
        });
        assert!(low_text.add_page(0, [link]).is_err());

        // Budgets coupés dès `insert_id` (0 posting / 0 clé) et dès `insert_article` (1 posting / 1 clé).
        let mut zero_postings =
            ReverseIndexBuilder::with_budget(ReverseBudget { postings: 0, ..exact });
        assert!(zero_postings.add_page(0, [link]).is_err());
        let mut zero_keys = ReverseIndexBuilder::with_budget(ReverseBudget { keys: 0, ..exact });
        assert!(zero_keys.add_page(0, [link]).is_err());
        let mut one_posting =
            ReverseIndexBuilder::with_budget(ReverseBudget { postings: 1, ..exact });
        assert!(one_posting.add_page(0, [link]).is_err());
        let mut one_key = ReverseIndexBuilder::with_budget(ReverseBudget { keys: 1, ..exact });
        assert!(one_key.add_page(0, [link]).is_err());

        // Budgets de production figés par V-260.
        assert_eq!(
            (
                REVERSE_INDEX_MAX_KEYS,
                REVERSE_INDEX_MAX_POSTINGS,
                REVERSE_INDEX_MAX_TEXT_BYTES,
                SIMPLE_RANGE_MAX_SPAN,
                CITED_ARTICLE_MIN_CHARS,
                CITED_ARTICLE_MAX_CHARS,
                LEGIFRANCE_ID_MIN_CHARS,
                LEGIFRANCE_ID_MAX_CHARS,
            ),
            (100_000, 250_000, 8_388_608, 500, 3, 200, 12, 40)
        );
    }

    #[test]
    fn stale_page_rank_outside_index_is_ignored_without_panicking() {
        let empty = GuidanceIndex::default();
        let reverse = build_reverse(&[vec![(Some("Code civil : article 9"), SEC_1)]]);
        let target = ReverseTarget::LegifranceId(AnyId::parse("LEGISCTA000025025791").unwrap());
        let found = search_reverse(
            [(Audience::Particuliers, &empty, &reverse)],
            &target,
            None,
            NonZeroU32::new(1).unwrap(),
            PageSize::new(10).unwrap(),
        );
        assert_eq!(found, GuidancePage::default());
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 64,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        /// Pour toute plage simple `start..=end` d'écart 2..=500, les bornes matchent en
        /// `ExactArticle`, tout entier strictement intermédiaire matche en `Range`, et l'extérieur
        /// ne matche pas.
        #[test]
        fn simple_ranges_match_bounds_as_exact_and_interior_as_range(
            start in 10_u32..1000,
            span in 2_u32..=20,
            probe_offset in 0_u32..=22,
        ) {
            let end = start.saturating_add(span);
            let title = format!("Code civil : articles L100-{start} à L100-{end}");
            let index = GuidanceIndex::build([page(Audience::Particuliers, "F1", "Test", "")]).unwrap();
            let reverse = build_reverse(&[vec![(Some(title.as_str()), SEC_1)]]);
            let probe = start.saturating_sub(1).saturating_add(probe_offset);
            let query_text = format!("Code civil, art. L100-{probe}");
            let target = ReverseTarget::CitedArticle(ArticleQuery::parse(&query_text).unwrap());
            let found = search_reverse(
                [(Audience::Particuliers, &index, &reverse)],
                &target,
                None,
                NonZeroU32::new(1).unwrap(),
                PageSize::new(10).unwrap(),
            );
            if probe == start || probe == end {
                prop_assert_eq!(found.hits.len(), 1);
                prop_assert_eq!(found.hits[0].match_kind, Some(ReverseMatchKind::ExactArticle));
                prop_assert_eq!(&found.hits[0].matched_range, &None);
            } else if probe > start && probe < end {
                let expected = format!("Code civil, art. L100-{start} à L100-{end}");
                prop_assert_eq!(found.hits.len(), 1);
                prop_assert_eq!(found.hits[0].match_kind, Some(ReverseMatchKind::Range));
                prop_assert_eq!(found.hits[0].matched_range.as_deref(), Some(expected.as_str()));
            } else {
                prop_assert_eq!(found.total, 0);
            }
        }
    }
}
