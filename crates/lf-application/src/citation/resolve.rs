//! Moteur de résolution d'une citation (annexe B §7.1 à §7.6), partagé par `fr_verify_citations`
//! et, en V4, par `fr_resolve`.
//!
//! `Resolver::resolve_ref` prend une citation reconnue par le parseur et rend une
//! `Resolution` : un `Outcome` (vérifiée, en écart, plusieurs enregistrements, absente,
//! non résoluble, échec amont) et, quand le texte officiel a été lu, ce texte, que l'appelant
//! compare à l'extrait cité. Le moteur ne sait rien du transport ni du format de sortie.
//!
//! # Règles
//!
//! - **Identifiant lu, jamais construit** (§7.1) : tout [`ResolvedRecord`] vient d'une réponse du
//!   corpus. Une citation `LegifranceId` consulte l'identifiant tel quel.
//! - **Pas d'absence sans preuve** (§7.2) : `Outcome::Absent` n'est rendu que si la table
//!   `policy::POLICY` l'autorise pour la famille ; ailleurs, l'absence est
//!   `Unresolvable`. Dans une source qui ne prouve rien (bac à sable de PISTE, instantané local de
//!   l'index DILA, voir `Proof`), `Outcome::status` la rend `unresolvable` (jamais `not_found`).
//! - **Hors ligne d'abord** : `offline` tranche sans appel ce que les drapeaux, les ambiguïtés et
//!   la résolvabilité du parseur permettent de trancher (N02, N20, N32…).
//!
//! # Limites de cette version
//!
//! L'article d'un texte est cherché par `find_article` sur le `LEGITEXT` résolu ; seul l'échec de
//! toutes les variantes de sa clé fait lire la table des matières du texte (jamais pour un code),
//! qui seule prouve l'absence (U10). Un texte cité par sa seule date, la formation du Conseil d'État, le
//! siège d'une cour d'appel ou d'un tribunal, les avenants et les alinéas du Préambule ne sont pas
//! contrôlés (`NotSupported`, `NumberlessText` ou ignorés). La chambre de la Cour de cassation l'est, sur les seules
//! chambres modernes (`check_chamber`).

use std::{collections::HashMap, num::NonZeroU32, sync::Arc};

use futures::lock::Mutex;

use lf_domain::{
    citation::{
        Ambiguity, ArticleNum, ArticleRef, BofipCite, CaseNumber, CitationRef, CnilCite,
        CnilNumber, CodeRef, Confidence, ConventionCite, Court, DecisionCite, EuCite, Flag,
        LegifranceIdRef, Resolvability, Spanned, TextCite, TextNature, TextNumber, UnresolvableWhy,
        UnsupportedFamily, VersionQualifier,
        dict::courts::{CaaSeat, CassChamber, CcType},
        parse,
    },
    contract::{Citable, Eli, Nor},
    date::{CivilDate, VersionDate},
    doctrine::{BoiId, DoctrineDoc, is_before_bofip_epoch},
    ecli::Ecli,
    entity::{Act, ArticleText, CodeListing, Decision, SearchHit, Toc, TocArticle, TocNode},
    eu::{EuDocId, EuLanguage},
    fond::Fond,
    id::{ArticleId, CnilTextId, DecisionId, DocumentId, LegiTextId},
    search::{
        MatchMode, NUMBER_VALUE_MAX_CHARS, NumberKind, NumberQuery, NumberValue, PageSize,
        QueryText, SearchQuery,
    },
    status::LegalStatus,
    url::WEB_BASE,
};

use super::{
    Candidate, CandidateKind, CheckStatus, Field, NotCheckedReason, Note, ResolvedRecord, Validity,
    notes::FOUND_DATES_MAX,
    policy::{self, Absence, CONSULT_LIMIT, Family, MAX_CANDIDATES, fold_line, fold_words},
};
use crate::ports::{
    ArticleAt, CorpusError, DoctrineError, EuLawError, EuropeanLaw, LegalCorpus, NoDoctrine,
    NoEuropeanLaw, PisteEnvironment, TaxDoctrine,
};

/// Ce que la résolution d'une citation a établi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Enregistrement trouvé, champs cités cohérents.
    Verified {
        /// Le document.
        record: ResolvedRecord,
        /// Confiance de la correspondance (§7.8).
        confidence: Confidence,
        /// Information ou réserve à rendre avec le verdict.
        note: Option<Note>,
    },
    /// Enregistrement trouvé, mais un champ dur cité diffère.
    Mismatch {
        /// Le document réel.
        record: ResolvedRecord,
        /// Le champ en écart.
        note: Note,
    },
    /// Syntaxe impossible : aucune recherche.
    Invalid {
        /// Le fait relevé.
        note: Note,
    },
    /// Plusieurs lectures ou plusieurs enregistrements possibles.
    Candidates {
        /// Les enregistrements (au plus [`MAX_CANDIDATES`]), vide si la citation n'a pas pu être
        /// cherchée.
        items: Vec<Candidate>,
        /// Pourquoi.
        note: Note,
    },
    /// Preuve d'absence réunie (§7.2) : `not_found` quand la source la prouve (production).
    Absent {
        /// Note de production (`NotInForce`, `NoRecord`).
        prod: Note,
        /// Ce qui a été cherché en vain : sert les notes des sources qui ne prouvent rien.
        miss: Miss,
    },
    /// Contrôle impossible, pour la raison de la note.
    Unresolvable {
        /// Pourquoi.
        note: Note,
    },
    /// Le corpus a échoué : la citation n'a pas été contrôlée.
    Failed(CorpusError),
}

/// Ce que prouve l'absence d'un enregistrement, selon la source interrogée (§7.2, §7.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proof {
    /// PISTE en production, interrogée en direct : l'absence établit l'inexistence (`not_found`).
    Production,
    /// Bac à sable de PISTE : ses données diffèrent de la production (`unresolvable`).
    Sandbox,
    /// Index local DILA : un instantané peut être périmé, l'absence ne prouve rien
    /// (`unresolvable`).
    Snapshot,
}

impl Proof {
    /// La source que désignent l'environnement de la politique d'audit et le drapeau d'instantané
    /// local de la configuration. L'index local se déclare `production` dans l'audit : le drapeau
    /// l'emporte, sinon un dump périmé ferait déclarer inexistant un texte récent.
    pub(crate) const fn of(env: PisteEnvironment, local_snapshot: bool) -> Self {
        match (local_snapshot, env) {
            (true, _) => Self::Snapshot,
            (false, PisteEnvironment::Production) => Self::Production,
            (false, PisteEnvironment::Sandbox) => Self::Sandbox,
        }
    }
}

/// Ce qui a été cherché en vain : la famille (vocabulaire fermé), la valeur canonique et la date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Miss {
    family: &'static str,
    value: String,
    date: Option<VersionDate>,
    /// Une date a été donnée (par l'appelant ou la citation) : voir `Note::NotInForce` (U01-N).
    date_given: bool,
}

impl Miss {
    /// Note d'une absence constatée dans le bac à sable de PISTE.
    fn in_sandbox(&self) -> Note {
        Note::NotInSandbox {
            family: self.family,
            value: self.value.clone(),
            date: self.date,
            date_given: self.date_given,
        }
    }

    /// Note d'une absence constatée dans l'instantané local.
    fn in_snapshot(&self) -> Note {
        Note::NotInSnapshot { family: self.family, value: self.value.clone(), date: self.date }
    }
}

impl Outcome {
    /// Statut rendu pour cette issue pour la source `proof` (§7.6) : une absence n'est `not_found`
    /// que si la source la prouve, sinon elle est `unresolvable`.
    pub(crate) fn status(&self, proof: Proof) -> CheckStatus {
        match self {
            Self::Verified { .. } => CheckStatus::Verified,
            Self::Mismatch { .. } | Self::Invalid { .. } => CheckStatus::Invalid,
            Self::Candidates { .. } => CheckStatus::Ambiguous,
            Self::Absent { .. } if proof == Proof::Production => CheckStatus::NotFound,
            Self::Absent { .. } | Self::Unresolvable { .. } | Self::Failed(_) => {
                CheckStatus::Unresolvable
            }
        }
    }

    /// Document trouvé, y compris quand il contredit la citation.
    pub(crate) fn record(&self) -> Option<&ResolvedRecord> {
        match self {
            Self::Verified { record, .. } | Self::Mismatch { record, .. } => Some(record),
            _ => None,
        }
    }

    /// Note de l'issue pour la source `proof`.
    pub(crate) fn note(&self, proof: Proof) -> Option<Note> {
        match self {
            Self::Verified { note, .. } => note.clone(),
            Self::Mismatch { note, .. }
            | Self::Invalid { note }
            | Self::Candidates { note, .. }
            | Self::Unresolvable { note } => Some(note.clone()),
            Self::Absent { prod, miss } => Some(match proof {
                Proof::Production => prod.clone(),
                Proof::Sandbox => miss.in_sandbox(),
                Proof::Snapshot => miss.in_snapshot(),
            }),
            Self::Failed(_) => Some(Note::NotChecked { reason: NotCheckedReason::Upstream }),
        }
    }
}

/// Résultat de la résolution d'une citation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolution {
    /// Ce qui a été établi.
    pub(crate) outcome: Outcome,
    /// Texte officiel lu (article, décision), pour comparer l'extrait cité (§7.9).
    pub(crate) official: Option<String>,
}

impl Resolution {
    fn of(outcome: Outcome) -> Self {
        Self { outcome, official: None }
    }

    fn unresolvable(note: Note) -> Self {
        Self::of(Outcome::Unresolvable { note })
    }

    fn failed(error: CorpusError) -> Self {
        Self::of(Outcome::Failed(error))
    }

    fn ambiguous(note: Note) -> Self {
        Self::of(Outcome::Candidates { items: Vec::new(), note })
    }

    fn mismatch(record: ResolvedRecord, field: Field, cited: String, actual: String) -> Self {
        Self::of(Outcome::Mismatch { record, note: Note::Mismatch { field, cited, actual } })
    }

    /// Budget de temps épuisé avant la fin de la résolution.
    pub(crate) fn out_of_time() -> Self {
        Self::unresolvable(Note::NotChecked { reason: NotCheckedReason::TimeBudget })
    }
}

/// Liste des codes (`/list/code`), chargée une fois par appel.
#[derive(Debug)]
pub(crate) struct CodeTable(Result<Vec<CodeListing>, CorpusError>);

impl CodeTable {
    /// Table vide, pour les appels qui ne citent aucun code.
    pub(crate) const fn empty() -> Self {
        Self(Ok(Vec::new()))
    }

    /// Table obtenue du corpus (ou son erreur, rendue à chaque citation qui en dépend).
    pub(crate) fn from_result(result: Result<Vec<CodeListing>, CorpusError>) -> Self {
        Self(result)
    }

    /// Entrée dont le titre replié égale celui de `title` ; à titre égal, la version en vigueur.
    fn find(&self, title: &str) -> Result<Option<&CodeListing>, &CorpusError> {
        let listing = self.0.as_ref()?;
        let wanted = fold_line(title);
        let mut matching = listing.iter().filter(|code| fold_line(&code.title) == wanted);
        let first = matching.next();
        let preferred = first
            .filter(|code| code.etat == Some(LegalStatus::Vigueur))
            .or_else(|| matching.find(|code| code.etat == Some(LegalStatus::Vigueur)));
        Ok(preferred.or(first))
    }
}

/// La résolution de cette citation a-t-elle besoin de la liste des codes ?
pub(crate) fn needs_codes(item: &Spanned<CitationRef>) -> bool {
    matches!(
        item.value,
        CitationRef::CodeArticle { code: CodeRef::Known(_) | CodeRef::Unknown(_), .. }
    ) && offline(item).is_none()
}

/// Fait relevé par un drapeau `Impossible`, en vocabulaire fermé.
const fn fact_of(flag: &Flag) -> &'static str {
    match flag {
        Flag::DateInvalide => "The date does not exist",
        Flag::AnneeFuture => "The year is in the future",
        Flag::ChambreInexistante(_) => "There is no such civil chamber at the Cour de cassation",
        Flag::ChambreCassInconnue(_) => "There is no such chamber at the Cour de cassation",
        Flag::EcliOrdinalNonConforme(_) => {
            "The ECLI ordinal does not follow the form of that court"
        }
        Flag::EcliAnneeAnterieureNumero => "The ECLI year is earlier than the year of the number",
        Flag::AnneePourvoiPosterieure => "The year of the appeal number is after the decision year",
        _ => "The citation is impossible",
    }
}

/// Famille hors périmètre, en vocabulaire fermé.
const fn out_of_scope(family: UnsupportedFamily) -> &'static str {
    match family {
        UnsupportedFamily::Ue => "EU law",
        UnsupportedFamily::Cjue => "CJEU case law",
        UnsupportedFamily::Cedh => "ECHR law and case law",
        UnsupportedFamily::Doctrine => "Legal scholarship",
        UnsupportedFamily::Recueil => "A law report",
        UnsupportedFamily::ForeignEcli => "A foreign ECLI",
    }
}

/// Numéro d'article d'une citation, pour les notes.
fn article_key(value: &CitationRef) -> String {
    match value {
        CitationRef::CodeArticle { article, .. } | CitationRef::TextArticle { article, .. } => {
            article.num.num_key()
        }
        _ => String::new(),
    }
}

/// Ce que le parseur permet de trancher sans appel au corpus (§7.6), ou `None` si la citation doit
/// être cherchée.
pub(crate) fn offline(item: &Spanned<CitationRef>) -> Option<Resolution> {
    match item.effective_resolvability() {
        Resolvability::Unresolvable(why) => return Some(unresolvable_why(item, why)),
        Resolvability::Resolvable => {}
    }
    let ambiguity_note = match (&item.ambiguity, &item.value) {
        (
            Some(Ambiguity::NumeroManquant),
            CitationRef::Decision(DecisionCite { court, date, .. }),
        ) => Some(Note::NoNumber { fond: fond_of(court.as_ref()), date: *date }),
        (Some(Ambiguity::JuridictionManquante | Ambiguity::JuridictionEtTypeManquants), _) => {
            Some(Note::NoCourt)
        }
        (Some(Ambiguity::ConventionInconnue | Ambiguity::ConventionNonIdentifiee), _) => {
            Some(Note::NoAgreement)
        }
        _ => None,
    };
    if let Some(note) = ambiguity_note {
        return Some(Resolution::ambiguous(note));
    }
    if item.ambiguity == Some(Ambiguity::Appellation) {
        return Some(Resolution::unresolvable(Note::UseSearch));
    }
    match &item.value {
        CitationRef::Jorf(_) => Some(not_supported("JORF")),
        CitationRef::Decision(DecisionCite { court: None, .. }) => {
            Some(Resolution::ambiguous(Note::NoCourt))
        }
        CitationRef::Decision(decision) if decision.numbers.is_empty() => {
            Some(Resolution::ambiguous(Note::NoNumber {
                fond: fond_of(decision.court.as_ref()),
                date: decision.date,
            }))
        }
        CitationRef::Convention(ConventionCite { idcc: None, .. }) => {
            Some(Resolution::ambiguous(Note::NoAgreement))
        }
        CitationRef::Convention(ConventionCite { avenant: Some(_), .. }) => {
            Some(not_supported("amendment"))
        }
        CitationRef::TextArticle { text: Some(TextCite { number: None, .. }), .. }
        | CitationRef::Text(TextCite { number: None, .. }) => {
            Some(Resolution::unresolvable(Note::NumberlessText))
        }
        CitationRef::CodeArticle { article, .. } | CitationRef::TextArticle { article, .. }
            if article.num.num_key().is_empty() =>
        {
            Some(not_supported("preamble paragraph"))
        }
        _ => None,
    }
}

fn not_supported(what: &'static str) -> Resolution {
    Resolution::unresolvable(Note::NotSupported { what })
}

/// Fond où chercher une décision de cette juridiction (celui des notes `NoNumber`).
const fn fond_of(court: Option<&Court>) -> Fond {
    match court {
        Some(Court::ConseilEtat { .. } | Court::Caa { .. } | Court::Ta { .. }) => Fond::Cetat,
        Some(Court::ConseilConstitutionnel) => Fond::Constit,
        _ => Fond::Juri,
    }
}

/// Issue hors ligne d'une citation que `effective_resolvability` refuse.
fn unresolvable_why(item: &Spanned<CitationRef>, why: UnresolvableWhy) -> Resolution {
    match why {
        UnresolvableWhy::Impossible(flag) => {
            Resolution::of(Outcome::Invalid { note: Note::Impossible { fact: fact_of(&flag) } })
        }
        UnresolvableWhy::HorsPerimetre(family) => {
            Resolution::unresolvable(Note::OutOfScope { family: out_of_scope(family) })
        }
        UnresolvableWhy::SigleSansContexte(sigle) => {
            Resolution::ambiguous(Note::AmbiguousSigle { sigle })
        }
        UnresolvableWhy::SansCode => {
            Resolution::ambiguous(Note::MissingTarget { num: article_key(&item.value) })
        }
        UnresolvableWhy::AnaphoreNonResolue => {
            Resolution::unresolvable(Note::MissingTarget { num: article_key(&item.value) })
        }
        UnresolvableWhy::PublicationSeule => not_supported("publication reference"),
    }
}

/// Source de doctrine coupée partagée par [`Resolver::new`].
#[cfg(test)]
#[cfg(test)]
const NO_DOCTRINE: NoDoctrine = NoDoctrine;
#[cfg(test)]
const NO_EU_LAW: NoEuropeanLaw = NoEuropeanLaw;

/// Moteur de résolution : un corpus, une source BOFiP, une source droit européen, le jour et la
/// liste des codes.
pub(crate) struct Resolver<
    'a,
    C: LegalCorpus,
    D: TaxDoctrine = NoDoctrine,
    E: EuropeanLaw = NoEuropeanLaw,
> {
    corpus: &'a C,
    doctrine: &'a D,
    eu_law: &'a E,
    today: VersionDate,
    codes: &'a CodeTable,
    /// Sommaires lus pendant cet appel (U10).
    acts: ActMemo,
}

/// Sommaires déjà lus par un [`Resolver`], par (texte, jour), erreurs comprises (y compris
/// `Timeout` et `RateLimited` : une relecture dans le même appel retomberait sur la même échéance
/// ou le même quota) : une citation d'article d'un texte non codifié ne relit pas le sommaire
/// qu'une autre vient de lire. Le verrou de la table n'est tenu que pour trouver ou créer la case
/// d'une clé ; la lecture réseau se fait sous le verrou de la case : deux citations qui attendent
/// le même sommaire ne le lisent qu'une fois, et la lecture d'un texte ne retarde pas celle d'un
/// autre. La table vit le temps d'un appel et compte au plus deux cases par citation.
type ActMemo = Mutex<HashMap<(LegiTextId, VersionDate), ActCell>>;

/// Case d'un sommaire du mémo : vide tant qu'il n'a pas été lu.
type ActCell = Arc<Mutex<Option<Result<Arc<Act>, CorpusError>>>>;

/// Où chercher l'article cité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Un code : `find_article` fait foi, le sommaire d'un code n'est jamais lu.
    Code,
    /// Un texte non codifié : après l'échec de `find_article`, le sommaire du texte tranche (U10).
    /// La date de signature lue sur son titre, quand il en porte une : à une date qui la précède,
    /// le texte n'existait pas et son sommaire (celui d'aujourd'hui, faute de version ce jour-là)
    /// ne prouve rien.
    Text(Option<CivilDate>),
}

/// Comment la version lue d'un article du sommaire se rapporte au jour voulu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// Elle est en vigueur ce jour-là.
    Covers,
    /// Ni état ni date : un article modificatif, qui n'a jamais de version en vigueur.
    Amending,
    /// Elle ne couvre pas le jour voulu (abrogée, pas encore en vigueur, remplacée).
    Elsewhere,
}

/// Ce que le sommaire d'un texte dit de l'article cité.
enum Listing {
    /// Au sommaire : la version lue et sa relation au jour voulu.
    Read(Box<ArticleText>, Reading),
    /// Pas au sommaire (complet), ou au sommaire sans version de ce jour : l'absence est prouvée.
    Absent,
    /// La lecture ne prouve rien (échec, sommaire incomplet) : l'issue à rendre, jamais `Absent`.
    Unproven(Box<Resolution>),
}

/// Nombre maximal de numéros de requête du Conseil d'État essayés comme formes (U11).
const CE_FORMS_MAX: usize = 3;

/// Filtre sur l'intitulé d'une décision (tribunal administratif, cour administrative d'appel…).
type TitleFilter = fn(&str) -> bool;

/// Recherche d'une décision par numéro.
struct Lookup {
    fond: Fond,
    kind: NumberKind,
    forms: Vec<String>,
    title_filter: Option<TitleFilter>,
    date: Option<CivilDate>,
    cc_type: Option<CcType>,
    chamber: Option<CassChamber>,
    seat: Option<SeatCheck>,
    /// Premier numéro cité d'une requête du Conseil d'État, cherché en plein texte quand les
    /// recherches exactes ne trouvent rien : les décisions jointes anciennes ne portent pas ce
    /// numéro seul dans `NUM_DEC` (U11). `None` hors Conseil d'État et pour un numéro de forme
    /// inconnue.
    joined_fallback: Option<String>,
    absent: Note,
}

/// Siège cité d'une cour administrative d'appel, avec le siège que porte le code de son numéro
/// (`25MA02308` : Marseille), seconde source quand la décision officielle ne nomme aucun siège.
#[derive(Clone, Copy)]
struct SeatCheck {
    cited: CaaSeat,
    number: Option<CaaSeat>,
}

#[cfg(test)]
impl<'a, C: LegalCorpus> Resolver<'a, C, NoDoctrine, NoEuropeanLaw> {
    /// Moteur sans source BOFiP ni droit européen (utilisé par les tests unitaires Légifrance).
    pub(crate) fn new(corpus: &'a C, today: VersionDate, codes: &'a CodeTable) -> Self {
        Self::with_sources(corpus, &NO_DOCTRINE, &NO_EU_LAW, today, codes)
    }
}

#[cfg(test)]
impl<'a, C: LegalCorpus, D: TaxDoctrine> Resolver<'a, C, D, NoEuropeanLaw> {
    /// Moteur avec BOFiP et sans droit européen (tests unitaires BOFiP).
    pub(crate) fn with_doctrine(
        corpus: &'a C,
        doctrine: &'a D,
        today: VersionDate,
        codes: &'a CodeTable,
    ) -> Self {
        Self::with_sources(corpus, doctrine, &NO_EU_LAW, today, codes)
    }
}

impl<'a, C: LegalCorpus, D: TaxDoctrine, E: EuropeanLaw> Resolver<'a, C, D, E> {
    /// Moteur complet : corpus Légifrance, source BOFiP, source droit européen, jour de Paris et
    /// table des codes.
    pub(crate) fn with_sources(
        corpus: &'a C,
        doctrine: &'a D,
        eu_law: &'a E,
        today: VersionDate,
        codes: &'a CodeTable,
    ) -> Self {
        Self { corpus, doctrine, eu_law, today, codes, acts: Mutex::default() }
    }

    /// Résout une citation. `at` est la date de version voulue par l'appelant (la date de
    /// `fr_resolve`), à défaut d'une date citée ; `None` : la version en vigueur aujourd'hui.
    pub(crate) async fn resolve_ref(
        &self,
        item: &Spanned<CitationRef>,
        at: Option<VersionDate>,
    ) -> Resolution {
        if let Some(done) = offline(item) {
            return done;
        }
        self.search(item, at).await
    }

    /// Cherche dans le corpus la citation que `offline` n'a pas tranchée. Les familles que
    /// `offline` tranche toujours (JORF, hors périmètre, article sans texte) rendent ici
    /// `NotSupported` : la garde reste sûre si `offline` change.
    async fn search(&self, item: &Spanned<CitationRef>, at: Option<VersionDate>) -> Resolution {
        match &item.value {
            CitationRef::CodeArticle { code, article, version, .. } => {
                let first = self.code_article(code, &article.num, version.as_ref(), at).await;
                let resolution = close_range(first, article.range_to.as_ref(), async |end| {
                    self.code_article(code, end, version.as_ref(), at).await
                })
                .await;
                with_subdivision(article, with_sigle_reading(item, code, resolution))
            }
            CitationRef::TextArticle { text: Some(text), article, at_date } => {
                let resolution = self.text_article(text, article, *at_date, at).await;
                with_subdivision(article, resolution)
            }
            CitationRef::Text(text) => self.text(text).await.into_resolution(),
            CitationRef::Decision(decision) => self.decision(decision).await,
            CitationRef::Ecli(ecli) => self.ecli(ecli).await,
            CitationRef::CnilDeliberation(cnil) => self.cnil(cnil).await,
            CitationRef::Convention(convention) => self.convention(convention).await,
            CitationRef::Nor(nor) => self.by_nor(nor).await,
            CitationRef::Eli(eli) => self.eli(eli).await,
            CitationRef::LegifranceId(id) => self.legifrance_id(id).await,
            CitationRef::Bofip(bofip) => self.bofip(bofip, at).await,
            CitationRef::Eu(eu) => self.eu(eu).await,
            CitationRef::TextArticle { text: None, .. }
            | CitationRef::Jorf(_)
            | CitationRef::Unsupported(_) => not_supported("this kind of citation"),
        }
    }

    /// Résout une citation BOFiP via `TaxDoctrine` (0 appel PISTE, ADR-0042).
    async fn bofip(&self, cite: &BofipCite, at: Option<VersionDate>) -> Resolution {
        let target = cite.version_date.or_else(|| at.map(VersionDate::as_civil));
        if let Some(date) = target {
            if date > self.today.as_civil() {
                return Resolution::of(Outcome::Invalid {
                    note: Note::Impossible { fact: "The date is in the future" },
                });
            }
            if is_before_bofip_epoch(date) {
                return Resolution::unresolvable(Note::BofipNotFound {
                    id: cite.id.as_str().to_owned(),
                    date: Some(date),
                });
            }
        }
        let docs = match self.doctrine.get(&cite.id).await {
            Ok(docs) if !docs.is_empty() => docs,
            Ok(_) => {
                return Resolution::unresolvable(Note::BofipNotFound {
                    id: cite.id.as_str().to_owned(),
                    date: target,
                });
            }
            Err(error) => return doctrine_err(&cite.id, target, &error),
        };
        // Défense en profondeur (identique à `fr_get_bofip`, ADR-0042) : plafond de publications
        // et identité stricte de chaque document rendu.
        if docs.len() > crate::usecase::get_bofip::PUBLICATIONS_MAX
            || !docs.iter().all(|doc| doc.id == cite.id)
        {
            return Resolution::unresolvable(Note::NotChecked {
                reason: NotCheckedReason::Upstream,
            });
        }
        let doc = match <[DoctrineDoc; 1]>::try_from(docs) {
            Ok([doc]) => doc,
            Err(docs) => {
                let n = docs.len();
                let items: Vec<Candidate> = docs
                    .iter()
                    .take(MAX_CANDIDATES)
                    .map(|doc| Candidate {
                        kind: CandidateKind::Bofip,
                        record: ResolvedRecord::of_doctrine(doc),
                        confidence: Confidence::Medium,
                    })
                    .collect();
                return Resolution::of(Outcome::Candidates { items, note: Note::Candidates { n } });
            }
        };
        let doc = if let Some(date) = target {
            match self.doctrine.get_version(&doc, date).await {
                Ok(version)
                    if version.id == cite.id && version.publication_id == doc.publication_id =>
                {
                    version
                }
                Ok(_) => {
                    return Resolution::unresolvable(Note::NotChecked {
                        reason: NotCheckedReason::Upstream,
                    });
                }
                Err(error) => return doctrine_err(&cite.id, Some(date), &error),
            }
        } else {
            doc
        };
        let note = cite.paragraph.map(|_| Note::BofipParagraphNotChecked);
        let official = (!doc.text.is_empty()).then(|| doc.text.as_str().to_owned());
        Resolution {
            outcome: Outcome::Verified {
                record: ResolvedRecord::of_doctrine(&doc),
                confidence: Confidence::High,
                note,
            },
            official,
        }
    }

    /// Résout une citation européenne via `EuropeanLaw` (CELLAR / EUR-Lex ou HUDOC, 0 appel PISTE).
    async fn eu(&self, cite: &EuCite) -> Resolution {
        let doc = match self.eu_law.get(&cite.id, EuLanguage::Fr).await {
            Ok(doc) => doc,
            Err(error) => return eu_err(&cite.id, &error),
        };
        let note = cite.article_mentioned.then_some(Note::EuActOnly);
        let official = (!doc.text.is_empty()).then(|| doc.text.as_str().to_owned());
        Resolution {
            outcome: Outcome::Verified {
                record: ResolvedRecord::of_eu(&doc),
                confidence: Confidence::High,
                note,
            },
            official,
        }
    }

    /// Date de version explicite d'une citation d'article (qualificatif, date citée, date de
    /// l'appelant), `None` pour la version en vigueur. L'erreur est le motif de non-prise en
    /// charge (`Note::NotSupported`).
    fn explicit_date(
        version: Option<&VersionQualifier>,
        cited: Option<CivilDate>,
        tool: Option<VersionDate>,
    ) -> Result<Option<VersionDate>, &'static str> {
        let from_qualifier = match version {
            Some(
                VersionQualifier::EnVigueurAu(date)
                | VersionQualifier::RedactionEnVigueur(Some(date)),
            ) => Some(*date),
            Some(
                VersionQualifier::Ancien
                | VersionQualifier::RedactionApplicableAuLitige
                | VersionQualifier::RedactionApplicableDateDesFaits
                | VersionQualifier::RedactionIssueDe(_)
                | VersionQualifier::RedactionAnterieureA(_),
            ) => return Err("version date unknown"),
            Some(VersionQualifier::Nouveau | VersionQualifier::RedactionEnVigueur(None)) | None => {
                None
            }
        };
        match from_qualifier.or(cited) {
            Some(date) => VersionDate::try_from(date).map(Some).map_err(|_| "date out of range"),
            None => Ok(tool),
        }
    }

    /// Article d'un code.
    async fn code_article(
        &self,
        code: &CodeRef,
        num: &ArticleNum,
        version: Option<&VersionQualifier>,
        tool: Option<VersionDate>,
    ) -> Resolution {
        let when = match Self::explicit_date(version, None, tool) {
            Ok(when) => when,
            Err(why) => return not_supported(why),
        };
        let (label, listing) = match code {
            CodeRef::Known(key) => (key.title().to_owned(), self.codes.find(key.title())),
            CodeRef::Unknown(title) => (title.clone(), self.codes.find(title)),
            CodeRef::Anaphora(_) | CodeRef::Missing => {
                return Resolution::ambiguous(Note::MissingTarget { num: num.num_key() });
            }
        };
        let listing = match listing {
            Ok(Some(listing)) => listing,
            Ok(None) => return Resolution::unresolvable(Note::CodeNotListed),
            Err(error) => return Resolution::failed(error.clone()),
        };
        let label =
            if matches!(code, CodeRef::Known(_)) { label } else { listing.id.as_str().to_owned() };
        self.article_in(&listing.id, &label, num, when, true, Scope::Code).await
    }

    /// Article de `text`, essayé sous chacune des variantes de sa clé. `label` nomme le texte dans
    /// les notes. Pour un texte non codifié (`Scope::Text`), l'échec de toutes les variantes ne
    /// prouve rien : `getArticleWithIdAndNum` ne rend que la version en vigueur, et un article
    /// modificatif n'en a jamais ; le sommaire du texte tranche (annexe B §7.2, U10).
    async fn article_in(
        &self,
        text: &LegiTextId,
        label: &str,
        num: &ArticleNum,
        when: Option<VersionDate>,
        absence_proven: bool,
        scope: Scope,
    ) -> Resolution {
        // D5 : une date explicite qui vaut le jour de Paris est la version en vigueur.
        let at = match when {
            Some(date) if date != self.today => ArticleAt::On(date),
            _ => ArticleAt::Today(self.today),
        };
        let variants = num.key_variants();
        for variant in &variants {
            match self.corpus.find_article(text, variant, at).await {
                Ok(article) => return article_found(&article, &variants, at),
                Err(CorpusError::NotFound { .. }) => {}
                Err(error) => return Resolution::failed(error),
            }
        }
        if let Scope::Text(born) = scope
            && born.is_none_or(|born| born <= at.date().as_civil())
        {
            match self.listing(text, &variants, at).await {
                Listing::Unproven(done) => return *done,
                Listing::Read(article, Reading::Covers) => {
                    return article_found(&article, &variants, at);
                }
                Listing::Read(article, _) => {
                    return amending_found(&article, &variants, at, label, num);
                }
                Listing::Absent => {}
            }
        }
        Self::absent_article(label, num, at, when.is_some(), absence_proven)
    }

    /// Issue d'un article que ni `find_article` ni le sommaire n'ont trouvé.
    fn absent_article(
        label: &str,
        num: &ArticleNum,
        at: ArticleAt,
        date_given: bool,
        absence_proven: bool,
    ) -> Resolution {
        let key = num.num_key();
        let prod = Note::NotInForce {
            code: label.to_owned(),
            num: key.clone(),
            date: at.date(),
            date_given,
        };
        let miss = Miss {
            family: "article",
            value: format!("{label}, art. {key}"),
            date: Some(at.date()),
            date_given,
        };
        let family = if absence_proven { Family::CodeArticle } else { Family::Text };
        Resolution::of(Self::when_absent(
            family,
            prod,
            miss,
            Note::CouldNotConfirm { index: "LODA" },
        ))
    }

    /// Ce que le sommaire du texte dit de l'article cité : l'entrée qui porte le numéro est lue
    /// (`get_article`, identifiant pris au sommaire) et sa version comparée au jour voulu. Une
    /// lecture qui échoue, ou un sommaire incomplet qui ne porte pas l'article, ne prouvent pas
    /// l'absence : `Unproven` rend l'issue (jamais `Absent`).
    async fn listing(&self, text: &LegiTextId, variants: &[String], at: ArticleAt) -> Listing {
        let act = match self.toc_of(text, at).await {
            Ok(act) => act,
            Err(error) => return Listing::Unproven(Box::new(listing_failure(error))),
        };
        let toc = &act.body.toc;
        let Some(entry) = listed(toc, variants) else {
            // Des articles écartés du sommaire (identifiant invalide, doublon) pourraient être
            // celui qu'on cherche : l'absence n'est prouvée que par un sommaire complet.
            return if toc.dropped() == 0 {
                Listing::Absent
            } else {
                Listing::Unproven(Box::new(Resolution::unresolvable(Note::CouldNotConfirm {
                    index: "LODA",
                })))
            };
        };
        // Le sommaire du jour dit déjà que cette version est remplacée : rien à lire.
        let replaced = entry.etat.as_ref().is_some_and(|etat| replaced_code(etat).is_some());
        if replaced && matches!(at, ArticleAt::Today(_)) {
            return Listing::Absent;
        }
        let id = entry.article_id.clone();
        let article = match self.corpus.get_article(&id).await {
            Ok(article) => article,
            Err(error) => return Listing::Unproven(Box::new(listing_failure(error))),
        };
        match reading_of(&article, at.date()) {
            Reading::Elsewhere => Listing::Absent,
            reading => Listing::Read(Box::new(article), reading),
        }
    }

    /// Sommaire de `text` au jour voulu ; à défaut de version du texte ce jour-là, celui
    /// d'aujourd'hui (le jour de la première version consolidée n'a pas de version antérieure).
    async fn toc_of(&self, text: &LegiTextId, at: ArticleAt) -> Result<Arc<Act>, CorpusError> {
        let day = at.date();
        match self.read_act(text, day).await {
            Err(CorpusError::NotFound { .. }) if day != self.today => {
                self.read_act(text, self.today).await
            }
            other => other,
        }
    }

    /// `get_act(text, day)`, lu une seule fois par appel (voir [`ActMemo`]).
    async fn read_act(&self, text: &LegiTextId, day: VersionDate) -> Result<Arc<Act>, CorpusError> {
        let cell = {
            let mut memo = self.acts.lock().await;
            Arc::clone(memo.entry((text.clone(), day)).or_default())
        };
        let mut slot = cell.lock().await;
        if let Some(done) = slot.as_ref() {
            return done.clone();
        }
        let read = self.corpus.get_act(text, day).await.map(Arc::new);
        *slot = Some(read.clone());
        read
    }

    /// Issue d'une absence selon la table de la politique (§7.2).
    fn when_absent(family: Family, prod: Note, miss: Miss, fallback: Note) -> Outcome {
        match policy::absence(family) {
            Absence::Allowed => Outcome::Absent { prod, miss },
            Absence::AfterVerification | Absence::Never => Outcome::Unresolvable { note: fallback },
        }
    }

    /// Article d'un texte non codifié (ou plage d'articles) : résout le texte une fois, puis
    /// l'article dans ce texte, et la dernière borne d'une plage.
    async fn text_article(
        &self,
        text: &TextCite,
        article: &ArticleRef,
        at_date: Option<CivilDate>,
        tool: Option<VersionDate>,
    ) -> Resolution {
        let when = match Self::explicit_date(None, at_date, tool) {
            Ok(when) => when,
            Err(why) => return not_supported(why),
        };
        match self.text(text).await {
            TextStep::Found { id, record, confidence, signed } => {
                let sure = confidence == Confidence::High;
                let title = record.citation.as_str();
                let first = self
                    .article_in(&id, title, &article.num, when, sure, Scope::Text(signed))
                    .await;
                close_range(first, article.range_to.as_ref(), async |end| {
                    self.article_in(&id, title, end, when, sure, Scope::Text(signed)).await
                })
                .await
            }
            TextStep::Done(done) => done,
        }
    }

    /// Texte numéroté (LODA) : `find_by_number`, puis comparaison de la nature et de la date.
    #[expect(
        clippy::indexing_slicing,
        reason = "les indices viennent des motifs de tranche ou de l'énumération des mêmes listes"
    )]
    async fn text(&self, cite: &TextCite) -> TextStep {
        let Some(number) = &cite.number else {
            return TextStep::Done(Resolution::unresolvable(Note::NumberlessText));
        };
        // Premier jeu de résultats LEGI parmi les formes du numéro (`89-462`, puis `1989-462`) :
        // la sandbox ne connaît que la forme à deux chiffres des textes d'avant 2000.
        let mut found: Vec<(LegiTextId, SearchHit)> = Vec::new();
        for key in text_keys(number) {
            let hits = match self.by_number(Fond::Loda, NumberKind::Text, &key).await {
                Ok(hits) => hits,
                Err(error) => return TextStep::Done(Resolution::failed(error)),
            };
            found = hits
                .into_iter()
                .filter_map(|hit| match &hit.id {
                    DocumentId::LegiText(id) => Some((id.clone(), hit)),
                    _ => None,
                })
                .collect();
            if !found.is_empty() {
                break;
            }
        }
        let (ids, hits): (Vec<LegiTextId>, Vec<SearchHit>) = found.into_iter().unzip();
        if hits.is_empty() {
            return TextStep::Done(Resolution::unresolvable(Note::CouldNotConfirm {
                index: "LODA",
            }));
        }
        // La date de signature se lit une fois par hit : l'ajustement et la confiance du hit
        // retenu partent de la même lecture.
        let signed: Vec<Option<CivilDate>> =
            hits.iter().map(|hit| signed_on(hit, number)).collect();
        let fits: Vec<TextFit> =
            hits.iter().zip(&signed).map(|(hit, &signed)| text_fit(cite, hit, signed)).collect();
        let exact: Vec<usize> = fits
            .iter()
            .enumerate()
            .filter(|(_, fit)| **fit == TextFit::Exact)
            .map(|(i, _)| i)
            .collect();
        match (exact.as_slice(), hits.as_slice()) {
            ([only], _) => {
                let hit = &hits[*only];
                // Sûr seulement si la date citée a été comparée à celle du titre, et égale.
                let compared = cite.date.is_some() && signed[*only] == cite.date;
                let confidence = if compared { Confidence::High } else { Confidence::Medium };
                let record = ResolvedRecord::of(hit.id.clone(), hit);
                TextStep::Found {
                    id: ids[*only].clone(),
                    record,
                    confidence,
                    signed: signed[*only],
                }
            }
            ([], [only]) => TextStep::Done(text_mismatch(cite, only, &fits[0])),
            _ => TextStep::Done(Resolution::of(candidates_of_hits(&hits))),
        }
    }

    /// Décision de justice.
    async fn decision(&self, cite: &DecisionCite) -> Resolution {
        let Some(court) = &cite.court else {
            return Resolution::ambiguous(Note::NoCourt);
        };
        let Some((fond, kind, forms)) = number_forms(court, &cite.numbers) else {
            return Resolution::ambiguous(Note::NoNumber {
                fond: fond_of(Some(court)),
                date: cite.date,
            });
        };
        let (title_filter, absent): (Option<TitleFilter>, Note) = match court {
            Court::CourDeCassation { .. } => (None, Note::CouldNotConfirm { index: "JURI" }),
            Court::CourAppel { .. } => (None, Note::OutOfCoverage { court: "Cour d'appel" }),
            Court::TribunalJudiciaire { .. } => {
                (None, Note::OutOfCoverage { court: "tribunal judiciaire" })
            }
            Court::AutreJudiciaire { .. } => (None, Note::OutOfCoverage { court: "lower court" }),
            Court::ConseilEtat { .. } => {
                (Some(is_conseil_etat), Note::CouldNotConfirm { index: "CETAT" })
            }
            Court::Caa { .. } => (Some(is_caa), Note::OutOfCoverage { court: "CAA" }),
            Court::Ta { .. } => (Some(is_ta), Note::OutOfCoverage { court: "TA" }),
            Court::ConseilConstitutionnel => (None, Note::CouldNotConfirm { index: "CONSTIT" }),
        };
        let cc_type = cite.numbers.iter().find_map(|number| match number {
            CaseNumber::Cc(cc) => Some(cc.kind),
            _ => None,
        });
        let chamber = match court {
            Court::CourDeCassation { chamber } => *chamber,
            _ => None,
        };
        let seat = match court {
            Court::Caa { seat: Some(cited), .. } => Some(SeatCheck {
                cited: *cited,
                number: cite.numbers.iter().find_map(|number| match number {
                    CaseNumber::Caa(caa) => Some(caa.court.seat()),
                    _ => None,
                }),
            }),
            _ => None,
        };
        let joined_fallback = match court {
            Court::ConseilEtat { .. }
                if matches!(
                    cite.numbers
                        .iter()
                        .find(|n| matches!(n, CaseNumber::CeRequete(_) | CaseNumber::Unknown(_))),
                    Some(CaseNumber::CeRequete(_))
                ) =>
            {
                forms.first().cloned()
            }
            _ => None,
        };
        self.lookup(Lookup {
            fond,
            kind,
            forms,
            title_filter,
            date: cite.date,
            cc_type,
            chamber,
            seat,
            joined_fallback,
            absent,
        })
        .await
    }

    /// Cherche une décision par numéro, la consulte et compare la date (et le type du Conseil
    /// constitutionnel).
    async fn lookup(&self, spec: Lookup) -> Resolution {
        let mut hits = Vec::new();
        let mut number = String::new();
        for form in &spec.forms {
            match self.by_number(spec.fond, spec.kind, form).await {
                Ok(mut found) => {
                    // Le filtre de titre s'applique à chaque forme : un numéro qui ne ramène que
                    // d'autres juridictions (même numéro à un TA ou une CAA) n'arrête pas la
                    // recherche, les numéros suivants sont essayés (U11, revue finale).
                    if let Some(filter) = spec.title_filter {
                        found.retain(|hit| hit.title.as_deref().is_none_or(filter));
                    }
                    if !found.is_empty() {
                        hits = found;
                        number.clone_from(form);
                        break;
                    }
                }
                Err(error) => return Resolution::failed(error),
            }
        }
        if hits.is_empty()
            && let Some(cited) = spec.joined_fallback.as_deref()
        {
            hits = self.joined_hits(cited).await;
            cited.clone_into(&mut number);
        }
        if hits.is_empty() {
            return Resolution::unresolvable(spec.absent);
        }
        if hits.len() > CONSULT_LIMIT {
            if let Some(cited) = spec.date
                && let Some(dates) = hits.iter().map(judged_on).collect::<Option<Vec<_>>>()
                && !dates.contains(&cited)
            {
                return no_record_at_date(&number, cited, dates);
            }
            return Resolution::of(candidates_of_hits(&hits));
        }
        let mut found: Vec<(DocumentId, Decision)> = Vec::new();
        for hit in &hits {
            let Ok(id) = DecisionId::parse(hit.id.as_str()) else { continue };
            match self.corpus.get_decision(&id).await {
                Ok(decision) => found.push((hit.id.clone(), decision)),
                Err(CorpusError::NotFound { .. }) => {}
                Err(error) => return Resolution::failed(error),
            }
        }
        if found.is_empty() {
            return Resolution::unresolvable(spec.absent);
        }
        if let Some(cited) = spec.date
            && none_on_the_day(&found, cited)
        {
            let dates = found.iter().filter_map(|(_, decision)| decision.date_texte).collect();
            return no_record_at_date(&number, cited, dates);
        }
        choose_decision(&found, spec.date, spec.cc_type, spec.chamber, spec.seat)
    }

    /// Repli des requêtes jointes du Conseil d'État (U11) : le `num` d'une décision jointe ancienne
    /// est la chaîne de ses numéros (« 194658 196116 »), qu'aucun d'eux ne trouve en `NUM_DEC`
    /// exacte. Une recherche plein texte exacte du numéro cité, dans CETAT, page de
    /// [`PageSize::DEFAULT`] (10, comme `fr_search`) et sans période (une date fausse doit rester un écart), ne retient
    /// que les décisions du Conseil d'État dont le titre porte ce numéro après sa date : le plein
    /// texte ramène aussi des décisions qui le citent. Au mieux : toute erreur, de requête ou de
    /// port, laisse la citation `unresolvable` comme en 1.1.0 et ne la fait jamais échouer.
    async fn joined_hits(&self, number: &str) -> Vec<SearchHit> {
        let Some(query) = QueryText::parse(number).ok().and_then(|text| {
            SearchQuery::new(
                Fond::Cetat,
                text,
                NonZeroU32::MIN,
                PageSize::DEFAULT,
                MatchMode::Exact,
                None,
                None,
            )
            .ok()
        }) else {
            return Vec::new();
        };
        let page = match self.corpus.search(&query).await {
            Ok(page) => page,
            Err(error) => {
                // Au mieux, mais pas muet : seul le nom de la variante est journalisé, ni requête,
                // ni texte de l'appelant, ni `detail`.
                let (variant, _) = crate::failure::variant_and_detail(&error);
                tracing::debug!(variant, "joined-number fallback search failed; left unresolvable");
                return Vec::new();
            }
        };
        let page_len = usize::try_from(PageSize::DEFAULT.get()).unwrap_or(usize::MAX);
        page.hits
            .into_iter()
            .take(page_len)
            .filter(|hit| {
                hit.title.as_deref().is_some_and(|title| {
                    is_conseil_etat(title) && title_numbers(title).iter().any(|n| n == number)
                })
            })
            .collect()
    }

    /// ECLI cité : numéro tiré de l'ordinal (CC, CE) ou facette ECLI (Cour de cassation), puis
    /// égalité stricte avec l'ECLI natif du document consulté.
    async fn ecli(&self, cited: &Ecli) -> Resolution {
        // Un ECLI validé a cinq éléments `ECLI:FR:<juridiction>:<année>:<ordinal>` ; la valeur par
        // défaut (vide) ne correspond à aucune juridiction prise en charge.
        let mut parts = cited.as_str().split(':');
        let court = parts.nth(2).unwrap_or_default();
        let ordinal = parts.nth(1).unwrap_or_default();
        let mut pieces = ordinal.split('.');
        let (first, second) = (pieces.next().unwrap_or_default(), pieces.next());
        let lookup = |fond, kind, form: String, filter, absent| Lookup {
            fond,
            kind,
            forms: vec![form],
            title_filter: filter,
            date: None,
            cc_type: None,
            chamber: None,
            seat: None,
            joined_fallback: None,
            absent,
        };
        let (resolution, index, strict) = match (court, second) {
            ("CC", Some(seq)) => {
                let spec = lookup(
                    Fond::Constit,
                    NumberKind::Decision,
                    format!("{first}-{seq}"),
                    None,
                    Note::CouldNotConfirm { index: "CONSTIT" },
                );
                (self.lookup(spec).await, "CONSTIT", false)
            }
            (court, _) if court.starts_with("CE") => {
                let spec = lookup(
                    Fond::Cetat,
                    NumberKind::Decision,
                    first.to_owned(),
                    Some(is_conseil_etat),
                    Note::CouldNotConfirm { index: "CETAT" },
                );
                (self.lookup(spec).await, "CETAT", false)
            }
            ("CCASS", _) => {
                let spec = lookup(
                    Fond::Juri,
                    NumberKind::Ecli,
                    cited.as_str().to_owned(),
                    None,
                    Note::CouldNotConfirm { index: "JURI" },
                );
                (self.lookup(spec).await, "JURI", true)
            }
            _ => return not_supported("ECLI of this court"),
        };
        check_ecli(resolution, cited, index, strict)
    }

    /// Délibération de la CNIL.
    async fn cnil(&self, cite: &CnilCite) -> Resolution {
        let number = CnilNumber { series: cite.series.clone(), year: cite.year, seq: cite.seq };
        let hits =
            match self.by_number(Fond::Cnil, NumberKind::Deliberation, &number.to_string()).await {
                Ok(hits) => hits,
                Err(error) => return Resolution::failed(error),
            };
        let absent = Note::CouldNotConfirm { index: "CNIL" };
        match hits.as_slice() {
            [] => Resolution::unresolvable(absent),
            [hit] => {
                let Ok(id) = CnilTextId::parse(hit.id.as_str()) else {
                    return Resolution::unresolvable(absent);
                };
                let deliberation = match self.corpus.get_deliberation(&id).await {
                    Ok(deliberation) => deliberation,
                    Err(CorpusError::NotFound { .. }) => return Resolution::unresolvable(absent),
                    Err(error) => return Resolution::failed(error),
                };
                let record = ResolvedRecord::of(hit.id.clone(), &deliberation);
                match (cite.date, deliberation.date_texte) {
                    (Some(cited), Some(actual)) if cited != actual => Resolution::mismatch(
                        record,
                        Field::Date,
                        cited.to_string(),
                        actual.to_string(),
                    ),
                    (Some(_), Some(_)) => verified(record, Confidence::High, None),
                    // Date citée, mais l'enregistrement n'en a pas de fiable (l'amont ne donne
                    // qu'une date de repli) : ni écart ni confiance haute, et la note le dit.
                    (Some(_), None) => {
                        verified(record, Confidence::Medium, Some(Note::DateNotChecked))
                    }
                    (None, _) => verified(record, Confidence::Medium, None),
                }
            }
            many => Resolution::of(candidates_of_hits(many)),
        }
    }

    /// Convention collective par son IDCC.
    async fn convention(&self, cite: &ConventionCite) -> Resolution {
        let Some(idcc) = cite.idcc else {
            return Resolution::ambiguous(Note::NoAgreement);
        };
        self.by_index(NumberKind::Idcc, &idcc.get().to_string(), "KALI").await
    }

    /// NOR.
    async fn by_nor(&self, nor: &Nor) -> Resolution {
        self.by_index(NumberKind::Nor, nor.as_str(), "LODA").await
    }

    /// Index d'un fond interrogé par une valeur exacte (NOR, ELI, IDCC) : un hit unique est
    /// l'enregistrement, aucun est `unresolvable` (index incomplet, §7.2), plusieurs sont ambigus.
    async fn by_index(&self, kind: NumberKind, value: &str, index: &'static str) -> Resolution {
        let fond = match kind {
            NumberKind::Idcc => Fond::Kali,
            _ => Fond::Loda,
        };
        let hits = match self.by_number(fond, kind, value).await {
            Ok(hits) => hits,
            Err(error) => return Resolution::failed(error),
        };
        match hits.as_slice() {
            [] => Resolution::unresolvable(Note::CouldNotConfirm { index }),
            [hit] => {
                let note = (hit.fond == Fond::Jorf).then_some(Note::JorfInitialText);
                verified(ResolvedRecord::of(hit.id.clone(), hit), Confidence::Medium, note)
            }
            many => Resolution::of(candidates_of_hits(many)),
        }
    }

    /// ELI cité : l'API reçoit le chemin `/eli/...` sans hôte (04 §7.2), jamais l'URL absolue.
    /// Un chemin plus long que `NUMBER_VALUE_MAX_CHARS` ne tient pas dans une requête par numéro.
    async fn eli(&self, eli: &Eli) -> Resolution {
        let absolute = eli.as_str();
        let path = absolute.strip_prefix(WEB_BASE).unwrap_or(absolute);
        if path.chars().count() > NUMBER_VALUE_MAX_CHARS {
            return not_supported("an ELI this long");
        }
        self.by_index(NumberKind::Eli, path, "ELI").await
    }

    /// Identifiant Légifrance : consultation exacte, selon le préfixe.
    async fn legifrance_id(&self, cited: &LegifranceIdRef) -> Resolution {
        let Some(id) = cited.to_document_id() else {
            return not_supported("this kind of identifier");
        };
        let label = id.as_str().to_owned();
        let read = self.consult(&id, cited).await;
        match read {
            Ok(resolution) => resolution,
            Err(CorpusError::NotFound { .. }) => {
                let prod =
                    Note::NoRecord { family: "identifier", value: label.clone(), date: None };
                let miss =
                    Miss { family: "identifier", value: label, date: None, date_given: false };
                Resolution::of(Self::when_absent(
                    Family::LegifranceId,
                    prod,
                    miss,
                    Note::CouldNotConfirm { index: "LEGI" },
                ))
            }
            Err(error) => Resolution::failed(error),
        }
    }

    /// Lit le document d'identifiant `id` avec la méthode de sa famille. L'identifiant porte déjà
    /// son type : aucune relecture de sa forme textuelle, donc aucun échec de validation possible.
    async fn consult(
        &self,
        id: &DocumentId,
        cited: &LegifranceIdRef,
    ) -> Result<Resolution, CorpusError> {
        Ok(match id {
            DocumentId::LegiArti(arti) => {
                let article = self.corpus.get_article(&ArticleId::Legi(arti.clone())).await?;
                found_article(id, &article)
            }
            DocumentId::KaliArti(arti) => {
                let article = self.corpus.get_article(&ArticleId::Kali(arti.clone())).await?;
                found_article(id, &article)
            }
            DocumentId::LegiText(text) => {
                let date = cited
                    .version_start
                    .and_then(|date| VersionDate::try_from(date).ok())
                    .unwrap_or(self.today);
                let act = self.corpus.get_act(text, date).await?;
                found_with_text(id, &act, "")
            }
            DocumentId::JuriText(text) => {
                let decision = self.corpus.get_decision(&DecisionId::Juri(text.clone())).await?;
                found_with_text(id, &decision, decision.text.as_str())
            }
            DocumentId::ConsText(text) => {
                let decision = self.corpus.get_decision(&DecisionId::Constit(text.clone())).await?;
                found_with_text(id, &decision, decision.text.as_str())
            }
            DocumentId::CetaText(text) => {
                let decision = self.corpus.get_decision(&DecisionId::Cetat(text.clone())).await?;
                found_with_text(id, &decision, decision.text.as_str())
            }
            DocumentId::CnilText(text) => {
                let deliberation = self.corpus.get_deliberation(text).await?;
                found_with_text(id, &deliberation, "")
            }
            DocumentId::KaliText(text) => {
                let convention = self.corpus.get_convention(text).await?;
                found_with_text(id, &convention, "")
            }
            DocumentId::AccoText(text) => {
                let agreement = self.corpus.get_company_agreement(text).await?;
                found_with_text(id, &agreement, "")
            }
            DocumentId::JorfText(text) => {
                let jorf = self.corpus.get_jorf(text).await?;
                let official = if jorf.inap || jorf.dereferenced {
                    String::new()
                } else {
                    jorf.articles
                        .iter()
                        .map(|article| article.text.as_str())
                        .filter(|content| !content.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                };
                Resolution {
                    official: official_text(&official),
                    ..verified(
                        ResolvedRecord::of(id.clone(), &jorf),
                        Confidence::High,
                        Some(Note::JorfInitialText),
                    )
                }
            }
        })
    }

    /// `find_by_number` pour la valeur `value`, à la date du jour.
    async fn by_number(
        &self,
        fond: Fond,
        kind: NumberKind,
        value: &str,
    ) -> Result<Vec<SearchHit>, CorpusError> {
        let unusable =
            |detail: &str| CorpusError::InvalidRequest { status: None, detail: detail.to_owned() };
        let value = NumberValue::parse(value).map_err(|_| unusable("number value"))?;
        let query = NumberQuery::new(fond, kind, value, self.today)
            .map_err(|_| unusable("number query"))?;
        self.corpus.find_by_number(&query).await
    }
}

/// Étape de résolution d'un texte.
enum TextStep {
    /// Un texte, sûr ou non (`confidence`), avec sa date de signature quand son titre en porte une.
    Found {
        id: LegiTextId,
        record: ResolvedRecord,
        confidence: Confidence,
        signed: Option<CivilDate>,
    },
    /// Résolution terminée sans texte (écart, plusieurs candidats, introuvable).
    Done(Resolution),
}

impl TextStep {
    fn into_resolution(self) -> Resolution {
        match self {
            Self::Found { record, confidence, .. } => verified(record, confidence, None),
            Self::Done(done) => done,
        }
    }
}

/// Accord d'un hit LODA avec le texte cité.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TextFit {
    Exact,
    Date(CivilDate),
    Nature(String),
}

/// Nature de l'API correspondant aux natures citées dont le nom est sans ambiguïté.
const fn plain_nature(nature: TextNature) -> Option<&'static str> {
    match nature {
        TextNature::Loi => Some("LOI"),
        TextNature::Ordonnance => Some("ORDONNANCE"),
        TextNature::Decret => Some("DECRET"),
        TextNature::Arrete => Some("ARRETE"),
        _ => None,
    }
}

/// Formes du numéro à chercher dans l'index NUM, dans l'ordre : `AA-N` puis `AAAA-N` avant 2000
/// (le `AA` est celui que la sandbox indexe), `AAAA-N` après, `N` sans année.
fn text_keys(number: &TextNumber) -> Vec<String> {
    match number.year {
        None => vec![number.seq.to_string()],
        Some(year @ 1900..=1999) => {
            vec![format!("{:02}-{}", year % 100, number.seq), format!("{year}-{}", number.seq)]
        }
        Some(year) => vec![format!("{year}-{}", number.seq)],
    }
}

/// Date de signature d'un texte, lue dans le titre du hit (« Loi n° 2016-1321 du 7 octobre
/// 2016 … ») : le titre cite d'autres textes, seule la citation du même numéro compte. `hit.date`
/// n'est jamais lue (entrée en vigueur ou publication selon le fond). `None` si le titre manque
/// ou ne se lit pas.
fn signed_on(hit: &SearchHit, number: &TextNumber) -> Option<CivilDate> {
    let title = hit.title.as_deref()?;
    parse(title).into_iter().find_map(|item| match item.value {
        CitationRef::Text(text)
            if text
                .number
                .as_ref()
                .is_some_and(|read| read.year == number.year && read.seq == number.seq) =>
        {
            text.date
        }
        _ => None,
    })
}

/// Ajustement du hit à la citation, `signed` étant la date de signature lue dans son titre
/// (`signed_on`).
fn text_fit(cite: &TextCite, hit: &SearchHit, signed: Option<CivilDate>) -> TextFit {
    if let (Some(wanted), Some(actual)) = (plain_nature(cite.nature), hit.nature.as_deref())
        && fold_line(actual) != fold_line(wanted)
    {
        return TextFit::Nature(fold_line(actual).to_uppercase());
    }
    match (cite.date, signed) {
        (Some(cited), Some(actual)) if cited != actual => TextFit::Date(actual),
        _ => TextFit::Exact,
    }
}

fn text_mismatch(cite: &TextCite, hit: &SearchHit, fit: &TextFit) -> Resolution {
    let record = ResolvedRecord::of(hit.id.clone(), hit);
    match fit {
        TextFit::Date(actual) => Resolution::mismatch(
            record,
            Field::Date,
            cite.date.map(|date| date.to_string()).unwrap_or_default(),
            actual.to_string(),
        ),
        TextFit::Nature(actual) => Resolution::mismatch(
            record,
            Field::Nature,
            plain_nature(cite.nature).unwrap_or_default().to_owned(),
            actual.clone(),
        ),
        TextFit::Exact => verified(record, Confidence::Medium, None),
    }
}

fn verified(record: ResolvedRecord, confidence: Confidence, note: Option<Note>) -> Resolution {
    Resolution::of(Outcome::Verified { record, confidence, note })
}

/// Traduit un échec du port `TaxDoctrine` en issue `Unresolvable` (0 dégradation des citations
/// Légifrance voisines, ADR-0042).
fn doctrine_err(id: &BoiId, date: Option<CivilDate>, error: &DoctrineError) -> Resolution {
    let note = match error {
        DoctrineError::NotFound => Note::BofipNotFound { id: id.as_str().to_owned(), date },
        DoctrineError::Disabled => Note::BofipDisabled,
        _ => Note::NotChecked { reason: NotCheckedReason::Upstream },
    };
    Resolution::unresolvable(note)
}

/// Traduit un échec du port `EuropeanLaw` en issue `Unresolvable` (0 dégradation des citations
/// Légifrance ou BOFiP voisines).
fn eu_err(id: &EuDocId, error: &EuLawError) -> Resolution {
    let note = match error {
        EuLawError::NotFound => Note::EuNotFound { id: id.canonical() },
        EuLawError::Disabled => Note::EuDisabled,
        _ => Note::NotChecked { reason: NotCheckedReason::Upstream },
    };
    Resolution::unresolvable(note)
}

/// Plage d'articles (« articles 1240 à 1244 », L2-07) : la dernière borne `end` est lue par le même
/// chemin que la première, mais seulement quand la première est vérifiée (sinon son issue est
/// rendue, sans second appel). Les deux bornes vérifiées donnent `verified` de confiance moyenne,
/// avec la note qui dit que le milieu n'est pas lu, sans comparaison d'extrait. Une dernière borne
/// absente (preuve d'absence, ou « existence non confirmée » d'un texte sans date comparée) donne
/// `ambiguous`, jamais `invalid` ni `not_found` : la plage peut être juste pour une autre date.
/// Toute autre issue de la dernière borne est rendue telle quelle. Sans `end`, la première
/// résolution est rendue inchangée.
async fn close_range(
    first: Resolution,
    end: Option<&ArticleNum>,
    resolve_end: impl AsyncFnOnce(&ArticleNum) -> Resolution,
) -> Resolution {
    let (Some(end), Outcome::Verified { record, note, .. }) = (end, &first.outcome) else {
        return first;
    };
    let record = record.clone();
    // L'avertissement de version de la première borne reste en tête de la mention de plage.
    let range = note
        .as_ref()
        .and_then(Note::version_warning)
        .map_or(Note::RangeEndpointsOnly, |warning| warning.clone().then(Note::RangeEndpointsOnly));
    let outcome = match resolve_end(end).await.outcome {
        Outcome::Verified { .. } => {
            Outcome::Verified { record, confidence: Confidence::Medium, note: Some(range) }
        }
        Outcome::Absent { .. } | Outcome::Unresolvable { note: Note::CouldNotConfirm { .. } } => {
            Outcome::Candidates {
                items: Vec::new(),
                note: Note::RangeEndNotFound { num: end.num_key() },
            }
        }
        other => other,
    };
    Resolution::of(outcome)
}

/// Une citation d'article avec une subdivision (alinéa, point, phrase…) n'est contrôlée que sur
/// l'article : la note le dit, après les autres (L2-17). Seule une issue `verified` est annotée ;
/// ailleurs, l'article lui-même manque et la subdivision n'a rien à ajouter.
fn with_subdivision(article: &ArticleRef, resolution: Resolution) -> Resolution {
    if article.sub.is_empty() {
        return resolution;
    }
    let Resolution { outcome, official } = resolution;
    let outcome = match outcome {
        Outcome::Verified { record, confidence, note } => Outcome::Verified {
            record,
            confidence,
            note: Some(match note {
                Some(note) => note.then(Note::SubdivisionNotChecked),
                None => Note::SubdivisionNotChecked,
            }),
        },
        other => other,
    };
    Resolution { outcome, official }
}

/// Issue d'un article trouvé : cohérence du numéro, texte officiel, début de la version courante.
fn article_found(
    article: &lf_domain::entity::ArticleText,
    variants: &[String],
    at: ArticleAt,
) -> Resolution {
    let id = match &article.article_id {
        ArticleId::Legi(id) => DocumentId::LegiArti(id.clone()),
        ArticleId::Kali(id) => DocumentId::KaliArti(id.clone()),
    };
    let record =
        ResolvedRecord { validity: Validity::of(article), ..ResolvedRecord::of(id, article) };
    let official = Some(article.text.as_str().to_owned());
    if let Some(actual) = article.num.as_deref() {
        // Les tirets comptent : « 242 » n'est pas « 24-2 » (mêmes lettres et chiffres, autres
        // suites). Même équivalence « 1er » / « 1 » que l'appariement du sommaire : un article lu
        // sous ce numéro grâce au sommaire n'est pas un écart.
        let cited: Vec<(String, Vec<String>)> = variants.iter().map(|v| number_shape(v)).collect();
        if !same_number(actual, &cited) {
            let cited = variants.first().cloned().unwrap_or_default();
            return Resolution {
                official,
                ..Resolution::mismatch(record, Field::ArticleNum, cited, actual.to_owned())
            };
        }
    }
    let note = match at {
        ArticleAt::Today(_) => article.date_debut.map(Note::VersionSince),
        ArticleAt::On(date) => not_current_version(article, date),
    };
    Resolution { official, ..verified(record, Confidence::High, note) }
}

/// Issue d'une lecture du sommaire ou de l'article qu'il liste qui échoue : une absence
/// (`NotFound`) ou une réponse trop grosse ou illisible ne prouvent pas l'inexistence ; toute autre
/// erreur est celle du corpus (jamais `not_found`).
fn listing_failure(error: CorpusError) -> Resolution {
    match error {
        CorpusError::NotFound { .. }
        | CorpusError::TooLarge { .. }
        | CorpusError::Decode { .. } => {
            Resolution::unresolvable(Note::CouldNotConfirm { index: "LODA" })
        }
        other => Resolution::failed(other),
    }
}

/// Chiffres d'un numéro, par suites maximales (`102-1` : `102`, `1`) : deux numéros dont les
/// lettres et chiffres repliés sont égaux mais que les tirets découpent autrement (`10-2` et
/// `102`) ne sont pas le même article.
fn digit_runs(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Forme de comparaison d'un numéro : lettres et chiffres repliés, et suites de chiffres.
fn number_shape(text: &str) -> (String, Vec<String>) {
    (squash(text), digit_runs(text))
}

/// Le numéro `toc_num` du sommaire est-il l'une des formes `cited` (formes de comparaison des
/// variantes de la clé citée) ? « 1er » vaut « 1 » ; « 1 bis », « 102-1 » et « 102 » sont trois
/// articles.
fn same_number(toc_num: &str, cited: &[(String, Vec<String>)]) -> bool {
    let trimmed = toc_num.trim();
    let bare = trimmed
        .strip_suffix("er")
        .or_else(|| trimmed.strip_suffix("ER"))
        .filter(|rest| rest.ends_with(|c: char| c.is_ascii_digit()));
    std::iter::once(trimmed).chain(bare).any(|num| cited.contains(&number_shape(num)))
}

/// Article du sommaire qui porte l'un des numéros `variants`, en préordre. À numéro égal, celui
/// dont l'état n'est pas remplacé, à défaut le premier. Le parcours est borné par la taille du
/// sommaire (au plus [`lf_domain::entity::TOC_MAX_DEPTH`] niveaux).
fn listed<'a>(toc: &'a Toc, variants: &[String]) -> Option<&'a TocArticle> {
    let cited: Vec<(String, Vec<String>)> = variants.iter().map(|v| number_shape(v)).collect();
    let mut matching: Vec<&TocArticle> = Vec::new();
    let mut stack: Vec<&TocNode> = toc.roots().iter().rev().collect();
    while let Some(node) = stack.pop() {
        match node {
            TocNode::Section(section) => stack.extend(section.children.iter().rev()),
            TocNode::Article(article) => {
                if article.num.as_deref().is_some_and(|num| same_number(num, &cited)) {
                    matching.push(article);
                }
            }
        }
    }
    matching
        .iter()
        .copied()
        .find(|article| article.etat.as_ref().is_none_or(|etat| replaced_code(etat).is_none()))
        .or_else(|| matching.first().copied())
}

/// Relation de la version lue `article` au jour `day`. La fenêtre est `debut <= jour < fin`
/// (début compris, fin exclue, comme celle du DILA), avec un début présent ; `VIGUEUR_DIFF` ne
/// couvre jamais. Sans début : ni état ni `SANS_ETAT` ni `INITIALE` est un article modificatif ;
/// un état en vigueur sans date de fin couvre ; le reste (abrogé, remplacé) ne couvre pas.
fn reading_of(article: &ArticleText, day: VersionDate) -> Reading {
    let day = day.as_civil();
    match (article.date_debut, article.etat.as_ref()) {
        (Some(start), etat) => {
            let started = start <= day && article.date_fin.is_none_or(|end| day < end);
            if started && etat != Some(&LegalStatus::VigueurDifferee) {
                Reading::Covers
            } else {
                Reading::Elsewhere
            }
        }
        (None, None | Some(LegalStatus::SansEtat | LegalStatus::Initiale)) => Reading::Amending,
        (
            None,
            Some(
                LegalStatus::Vigueur
                | LegalStatus::VigueurEtendue
                | LegalStatus::VigueurNonEtendue
                | LegalStatus::AbrogeDiff,
            ),
        ) if article.date_fin.is_none() => Reading::Covers,
        (None, Some(_)) => Reading::Elsewhere,
    }
}

/// Article modificatif listé au sommaire : il existe et a été lu, mais n'a aucune version en
/// vigueur. `verified` de confiance moyenne, avec la note qui le dit ; le texte lu sert à comparer
/// un extrait. Un numéro lu qui diffère du numéro cité reste l'écart d'`article_found`.
fn amending_found(
    article: &ArticleText,
    variants: &[String],
    at: ArticleAt,
    title: &str,
    num: &ArticleNum,
) -> Resolution {
    let Resolution { outcome, official } = article_found(article, variants, at);
    let outcome = match outcome {
        Outcome::Verified { record, .. } => Outcome::Verified {
            record,
            confidence: Confidence::Medium,
            note: Some(Note::ArticleWithoutVersion {
                title: title.to_owned(),
                num: num.num_key(),
                date: at.date(),
            }),
        },
        other => other,
    };
    Resolution { outcome, official }
}

/// Code d'état d'une version qui n'est plus en vigueur, en vocabulaire fermé. `None` : version en
/// vigueur (`VIGUEUR`, étendue ou non étendue, `ABROGE_DIFF`), version pas encore en vigueur
/// (`VIGUEUR_DIFF` : une entrée différée n'est pas une version remplacée), ou état sans signal
/// (`INITIALE`, `SANS_ETAT` et code inconnu : rien n'autorise à dire que la version est
/// remplacée). `DENONCE` est rendu : le texte est dénoncé, même si une convention peut encore
/// s'appliquer pendant le préavis (le glossaire de `etat` le dit). La décision est celle de [`LegalStatus::is_superseded`], règle commune avec `fr_get_text` ; le test
/// `the_replaced_code_follows_the_one_superseded_rule` garde l'accord des deux.
const fn replaced_code(status: &LegalStatus) -> Option<&'static str> {
    match status {
        LegalStatus::Abroge => Some("ABROGE"),
        LegalStatus::Modifie => Some("MODIFIE"),
        LegalStatus::ModifieMortNe => Some("MODIFIE_MORT_NE"),
        LegalStatus::Perime => Some("PERIME"),
        LegalStatus::Annule => Some("ANNULE"),
        LegalStatus::Disjoint => Some("DISJOINT"),
        LegalStatus::Transfere => Some("TRANSFERE"),
        LegalStatus::Remplace => Some("REMPLACE"),
        LegalStatus::Denonce => Some("DENONCE"),
        LegalStatus::Substitue => Some("SUBSTITUE"),
        LegalStatus::Vigueur
        | LegalStatus::VigueurEtendue
        | LegalStatus::VigueurNonEtendue
        | LegalStatus::VigueurDifferee
        | LegalStatus::AbrogeDiff
        | LegalStatus::Initiale
        | LegalStatus::SansEtat
        | LegalStatus::Other(_) => None,
    }
}

/// Note d'un article lu à une date (`on`) quand la version lue n'est plus en vigueur (L2-12) : le
/// texte d'aujourd'hui peut différer.
fn not_current_version(article: &lf_domain::entity::ArticleText, on: VersionDate) -> Option<Note> {
    let etat = article.etat.as_ref().and_then(replaced_code)?;
    Some(Note::NotCurrentVersion { on, etat, ended: article.date_fin })
}

/// Document consulté par son identifiant : trouvé, de confiance haute.
fn found_with_text<T: Citable>(id: &DocumentId, entity: &T, text: &str) -> Resolution {
    Resolution {
        official: official_text(text),
        ..verified(ResolvedRecord::of(id.clone(), entity), Confidence::High, None)
    }
}

/// Article consulté par son identifiant : trouvé, avec la période de validité de la version lue
/// (D-03), comme l'article trouvé par son numéro.
fn found_article(id: &DocumentId, article: &lf_domain::entity::ArticleText) -> Resolution {
    let record = ResolvedRecord {
        validity: Validity::of(article),
        ..ResolvedRecord::of(id.clone(), article)
    };
    Resolution {
        official: official_text(article.text.as_str()),
        ..verified(record, Confidence::High, None)
    }
}

/// Texte officiel lu, absent quand le document n'en porte pas. Hors de `found_with_text`, pour
/// que ses deux branches ne se dédoublent pas en une instance par type d'entité.
fn official_text(text: &str) -> Option<String> {
    if text.is_empty() { None } else { Some(text.to_owned()) }
}

/// Forme compacte d'un numéro : lettres et chiffres repliés, rien d'autre.
fn squash(text: &str) -> String {
    fold_words(text).concat()
}

/// Candidats d'une liste de hits : les cinq premiers, de confiance basse.
fn candidates_of_hits(hits: &[SearchHit]) -> Outcome {
    let items = hits
        .iter()
        .take(MAX_CANDIDATES)
        .map(|hit| Candidate {
            record: ResolvedRecord::of(hit.id.clone(), hit),
            kind: CandidateKind::of(&hit.id),
            confidence: Confidence::Low,
        })
        .collect();
    Outcome::Candidates { items, note: Note::Candidates { n: hits.len() } }
}

/// Date de la décision, lue dans le titre du hit. Les hits JURI, CETAT et CONSTIT n'ont aucune
/// date propre : `date`, `datePublication` et `dateSignature` valent null. Formes relevées en
/// bac à sable : « Cour de Cassation, Chambre sociale, du 18 octobre 1989, 00-00.000, Inédit »,
/// « Cour de cassation, civile, Chambre sociale, 21 mai 2025, 23-11.110, Publié au bulletin »,
/// « Tribunal des Conflits, du 1 décembre 2003, … », « Conseil d'État, …, 30/01/2020, 419837 »,
/// « Décision 2018-769 DC - 04 septembre 2018 - Loi … ». Le titre se découpe en segments (aux
/// virgules et aux « - ») ; le premier segment qui est exactement une date, précédée ou non de
/// « du », est celle de la décision (celui du Conseil constitutionnel cite ensuite des lois, dans
/// un segment plus long). `None` si le titre manque ou ne se lit pas : il n'écarte alors rien.
fn judged_on(hit: &SearchHit) -> Option<CivilDate> {
    let title = hit.title.as_deref()?;
    title.split(',').flat_map(|part| part.split(" - ")).find_map(|segment| {
        let segment = segment.trim();
        let date = segment.strip_prefix("du ").unwrap_or(segment);
        CivilDate::from_french(date)
    })
}

/// Numéros de requête que le titre d'une décision du Conseil d'État porte après sa date (U11) :
/// « Conseil d'Etat, Assemblée, du 5 mars 1999, 194658 196116, publié au recueil Lebon » donne
/// `194658` et `196116`. Le titre se découpe comme dans [`judged_on`] ; le premier segment qui se
/// lit comme une date ferme la zone des formations et de l'année, et chaque segment suivant donne
/// ses jetons (séparés par tout caractère non alphanumérique : espace, « et », barre, tiret) faits
/// de 4 à 6 chiffres seuls. Un titre sans date ne donne rien : le repli ne valide jamais par défaut.
fn title_numbers(title: &str) -> Vec<String> {
    let mut dated = false;
    let mut numbers = Vec::new();
    for segment in title.split(',').flat_map(|part| part.split(" - ")) {
        if dated {
            numbers.extend(
                segment
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .filter(|token| {
                        (4..=6).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_digit())
                    })
                    .map(str::to_owned),
            );
        } else {
            let segment = segment.trim();
            dated =
                CivilDate::from_french(segment.strip_prefix("du ").unwrap_or(segment)).is_some();
        }
    }
    numbers
}

/// Plusieurs décisions portent ce numéro et toutes sont datées d'un autre jour que `cited`. Une
/// décision sans date ne peut rien écarter : elle laisse la question ouverte.
fn none_on_the_day(found: &[(DocumentId, Decision)], cited: CivilDate) -> bool {
    found.len() > 1
        && found.iter().all(|(_, decision)| decision.date_texte.is_some_and(|date| date != cited))
}

/// Des enregistrements portent ce numéro, aucun la date citée : `unresolvable`, et non « rien
/// trouvé » (`absent`), puisque des enregistrements existent. `dates` est la date de chacun
/// (un enregistrement par élément) : la note donne leur nombre et leurs dates distinctes
/// (croissantes, bornées), pour que l'appelant ne conclue pas que le numéro n'existe pas.
fn no_record_at_date(number: &str, cited: CivilDate, mut dates: Vec<CivilDate>) -> Resolution {
    let n = dates.len();
    dates.sort_unstable();
    dates.dedup();
    let more = dates.len().saturating_sub(FOUND_DATES_MAX);
    dates.truncate(FOUND_DATES_MAX);
    Resolution::unresolvable(Note::NoRecordAtDate {
        n,
        number: number.to_owned(),
        date: cited,
        found: dates,
        more,
    })
}

/// Formes essayées pour le numéro d'une décision de cette juridiction, et le fond à interroger.
fn number_forms(court: &Court, numbers: &[CaseNumber]) -> Option<(Fond, NumberKind, Vec<String>)> {
    let case = |extract: fn(&CaseNumber) -> Option<Vec<String>>| numbers.iter().find_map(extract);
    match court {
        Court::CourDeCassation { .. } => case(|number| match number {
            CaseNumber::Pourvoi(p) => {
                Some(vec![p.to_string(), format!("{:02}-{:02}{:03}", p.yy, p.mid, p.seq)])
            }
            CaseNumber::Unknown(raw) => Some(vec![raw.clone()]),
            _ => None,
        })
        .map(|forms| (Fond::Juri, NumberKind::Case, forms)),
        Court::CourAppel { .. }
        | Court::TribunalJudiciaire { .. }
        | Court::AutreJudiciaire { .. } => case(|number| match number {
            // La forme écrite, puis l'autre largeur (`10/01944`, `10/1944`) : U05.
            CaseNumber::Rg(rg) => Some(rg.forms()),
            CaseNumber::Portalis(raw) | CaseNumber::Unknown(raw) => Some(vec![raw.clone()]),
            _ => None,
        })
        .map(|forms| (Fond::Juri, NumberKind::Case, forms)),
        Court::ConseilEtat { .. } => {
            ce_forms(numbers).map(|forms| (Fond::Cetat, NumberKind::Decision, forms))
        }
        Court::Caa { .. } => case(|number| match number {
            CaseNumber::Caa(n) => Some(vec![n.to_string()]),
            _ => None,
        })
        .map(|forms| (Fond::Cetat, NumberKind::Decision, forms)),
        Court::Ta { .. } => case(|number| match number {
            CaseNumber::Ta(n) => Some(vec![n.to_string()]),
            _ => None,
        })
        .map(|forms| (Fond::Cetat, NumberKind::Decision, forms)),
        Court::ConseilConstitutionnel => case(|number| match number {
            CaseNumber::Cc(cc) => {
                let mut forms = vec![cc.to_string()];
                // `71-44`, jamais `1971-44` : `NUM_DEC` n'écrit que l'année à deux chiffres.
                let first = cc.first_form();
                if !forms.contains(&first) {
                    forms.push(first);
                }
                Some(forms)
            }
            _ => None,
        })
        .map(|forms| (Fond::Constit, NumberKind::Decision, forms)),
    }
}

/// Numéros de requête du Conseil d'État essayés un à un par `lookup`, du premier au troisième
/// (U11) : une décision jointe n'est parfois retrouvée que par l'un de ses numéros. Un nombre de
/// 1500 à 2099 à côté d'un autre numéro est une année et n'est jamais cherché. Un premier numéro
/// de forme inconnue est cherché tel quel, seul, comme en 1.1.0.
fn ce_forms(numbers: &[CaseNumber]) -> Option<Vec<String>> {
    let first =
        numbers.iter().find(|n| matches!(n, CaseNumber::CeRequete(_) | CaseNumber::Unknown(_)))?;
    if let CaseNumber::Unknown(raw) = first {
        return Some(vec![raw.clone()]);
    }
    let mut requests: Vec<u32> = Vec::new();
    for number in numbers {
        if let CaseNumber::CeRequete(n) = number
            && !requests.contains(n)
        {
            requests.push(*n);
        }
    }
    let numbers_only: Vec<u32> =
        requests.iter().copied().filter(|n| !(1500..=2099).contains(n)).collect();
    let kept = if numbers_only.is_empty() { requests } else { numbers_only };
    Some(kept.iter().take(CE_FORMS_MAX).map(ToString::to_string).collect())
}

fn is_conseil_etat(title: &str) -> bool {
    fold_line(title).starts_with("conseil d etat")
}

/// Les trois familles de titres amont : « CAA de X, … » (vers 2014 à ce jour), « COUR
/// ADMINISTRATIVE D'APPEL DE X, … » (2010-2014) et « Cour administrative d'appel de X, … ».
fn is_caa(title: &str) -> bool {
    let folded = fold_line(title);
    folded.split(' ').next() == Some("caa") || folded.contains("cour administrative d appel")
}

fn is_ta(title: &str) -> bool {
    fold_line(title).contains("tribunal administratif")
}

/// Chambres que la formation du corpus désigne sans ambiguïté (annexe B §4.5) : seules elles se
/// comparent. Les chambres historiques (`Reunies`, `CivUnique`, `Requetes`) n'ont pas de valeur
/// de facette établie ou changent de sens selon l'époque.
const fn is_modern(chamber: CassChamber) -> bool {
    matches!(
        chamber,
        CassChamber::Civ1
            | CassChamber::Civ2
            | CassChamber::Civ3
            | CassChamber::Com
            | CassChamber::Soc
            | CassChamber::Crim
            | CassChamber::AssPlen
            | CassChamber::Mixte
            | CassChamber::PremierPresident
    )
}

/// Ce que la comparaison de la chambre citée avec la formation officielle a établi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChamberCheck {
    /// Rien à comparer, ou chambres identiques.
    Fine,
    /// Les deux côtés sont des chambres modernes et diffèrent : (citée, officielle).
    Differs(CassChamber, CassChamber),
    /// Chambre moderne citée, mais la formation officielle n'en est pas une.
    NotComparable,
}

/// Compare la chambre citée (Cour de cassation) à la `formation` de la décision consultée. Jamais
/// d'écart si un côté est absent ou n'est pas une chambre moderne (Q7) : une formation inattendue
/// (juridiction du fond, code inconnu) ne donne qu'une note.
fn check_chamber(cited: Option<CassChamber>, formation: Option<&str>) -> ChamberCheck {
    let Some(cited) = cited.filter(|chamber| is_modern(*chamber)) else {
        return ChamberCheck::Fine;
    };
    let Some(formation) = formation.map(str::trim).filter(|value| !value.is_empty()) else {
        return ChamberCheck::Fine;
    };
    match CassChamber::from_facet(formation).filter(|chamber| is_modern(*chamber)) {
        Some(actual) if actual == cited => ChamberCheck::Fine,
        Some(actual) => ChamberCheck::Differs(cited, actual),
        None => ChamberCheck::NotComparable,
    }
}

/// Choisit parmi les décisions consultées celle que la citation désigne (date citée, type du
/// Conseil constitutionnel, chambre de la Cour de cassation). Tous les champs durs en écart sont
/// rendus ensemble.
#[expect(
    clippy::indexing_slicing,
    reason = "les indices viennent des motifs de tranche ou de l'énumération des mêmes listes"
)]
fn choose_decision(
    found: &[(DocumentId, Decision)],
    date: Option<CivilDate>,
    cc_type: Option<CcType>,
    chamber: Option<CassChamber>,
    seat: Option<SeatCheck>,
) -> Resolution {
    let candidates = |found: &[(DocumentId, Decision)]| {
        let items = found
            .iter()
            .take(MAX_CANDIDATES)
            .map(|(id, decision)| Candidate {
                record: ResolvedRecord::of(id.clone(), decision),
                kind: CandidateKind::of(id),
                confidence: Confidence::Low,
            })
            .collect();
        Resolution::of(Outcome::Candidates { items, note: Note::Candidates { n: found.len() } })
    };
    let same_day: Vec<usize> = match date {
        Some(cited) => found
            .iter()
            .enumerate()
            .filter(|(_, (_, decision))| decision.date_texte == Some(cited))
            .map(|(index, _)| index)
            .collect(),
        None => Vec::new(),
    };
    let (index, confidence) = match (date, same_day.as_slice(), found.len()) {
        (Some(_), [only], _) => (*only, Confidence::High),
        (Some(_), [], 1) | (None, _, 1) => (0, Confidence::Medium),
        _ => return candidates(found),
    };
    let (id, decision) = &found[index];
    let record = ResolvedRecord::of(id.clone(), decision);
    let official = Some(decision.text.as_str().to_owned());
    let mut gaps: Vec<(Field, String, String)> = Vec::new();
    if let (Some(cited), Some(actual)) = (date, decision.date_texte)
        && cited != actual
    {
        gaps.push((Field::Date, cited.to_string(), actual.to_string()));
    }
    let chamber_check = check_chamber(chamber, decision.formation.as_deref());
    if let ChamberCheck::Differs(cited, actual) = chamber_check {
        gaps.push((Field::Chamber, cited.code().to_owned(), actual.code().to_owned()));
    }
    gaps.extend(seat_gap(seat, decision));
    if let (Some(kind), Some(actual)) = (cc_type, decision.nature.as_deref())
        && fold_line(actual) != fold_line(kind.as_str())
    {
        gaps.push((Field::CcType, kind.as_str().to_owned(), fold_line(actual).to_uppercase()));
    }
    let note = match gaps.len() {
        0 => None,
        1 => gaps.pop().map(|(field, cited, actual)| Note::Mismatch { field, cited, actual }),
        _ => Some(Note::Mismatches(gaps)),
    };
    if let Some(note) = note {
        return Resolution { official, ..Resolution::of(Outcome::Mismatch { record, note }) };
    }
    let note = (chamber_check == ChamberCheck::NotComparable).then_some(Note::ChamberNotCompared);
    Resolution { official, ..verified(record, confidence, note) }
}

/// Écart de siège d'une cour administrative d'appel entre la citation et la décision consultée.
/// Jamais d'écart sans siège cité ni siège connu de la décision.
fn seat_gap(seat: Option<SeatCheck>, decision: &Decision) -> Option<(Field, String, String)> {
    let check = seat?;
    let official = official_seat(decision, check.number)?;
    (official != check.cited)
        .then(|| (Field::Seat, check.cited.as_str().to_owned(), official.as_str().to_owned()))
}

/// Siège que nomme la décision officielle : la juridiction, à défaut le début du titre (avant la
/// première virgule), à défaut le siège du code du numéro cité. Une source qui nomme plusieurs
/// sièges ne tranche pas : aucune comparaison.
fn official_seat(decision: &Decision, number: Option<CaaSeat>) -> Option<CaaSeat> {
    let head = decision
        .title
        .as_deref()
        .map(|title| title.split_once(',').map_or(title, |(head, _)| head));
    for text in [decision.juridiction.as_deref(), head].into_iter().flatten() {
        let mut named: Vec<CaaSeat> = Vec::new();
        for word in fold_words(text) {
            if let Some(found) = CaaSeat::parse_folded(&word)
                && !named.contains(&found)
            {
                named.push(found);
            }
        }
        match named.as_slice() {
            [] => {}
            [only] => return Some(*only),
            _ => return None,
        }
    }
    number
}

/// Égalité de l'ECLI natif du document avec l'ECLI cité (§7.3). `strict` : un ECLI différent ou
/// absent laisse la citation `unresolvable` (Cour de cassation, dont le numéro n'est pas dérivé) ;
/// sinon un ECLI différent donne `invalid` avec l'enregistrement réel (N14).
fn check_ecli(
    resolution: Resolution,
    cited: &Ecli,
    index: &'static str,
    strict: bool,
) -> Resolution {
    let Resolution { outcome, official } = resolution;
    let outcome = match outcome {
        Outcome::Verified { record, .. } => match record.ecli.clone() {
            Some(native) if native == *cited => Outcome::Verified {
                record,
                confidence: Confidence::High,
                note: Some(Note::NativeEcli(native)),
            },
            Some(native) if !strict => Outcome::Mismatch { record, note: Note::NativeEcli(native) },
            _ => Outcome::Unresolvable { note: Note::CouldNotConfirm { index } },
        },
        other => other,
    };
    Resolution { outcome, official }
}

/// Note `ReadAs` d'une citation lue avec le code par défaut d'un sigle ambigu (N05), composée avec
/// la mention de plage quand les deux bornes sont lues ; si le document n'est pas trouvé, la
/// lecture reste ambiguë.
fn with_sigle_reading(
    item: &Spanned<CitationRef>,
    code: &CodeRef,
    resolution: Resolution,
) -> Resolution {
    let (Some(Ambiguity::SigleAmbigu(sigle)), CodeRef::Known(key)) = (&item.ambiguity, code) else {
        return resolution;
    };
    let Resolution { outcome, official } = resolution;
    let outcome = match outcome {
        Outcome::Verified { record, confidence, note } => {
            let read_as = Note::ReadAs { sigle: *sigle, code: key.title() };
            // Une plage dont les deux bornes existent garde sa mention : le milieu n'est pas lu.
            let read = if note.as_ref().is_some_and(Note::ends_with_range) {
                Note::WithRange(Box::new(read_as))
            } else {
                read_as
            };
            // Une version remplacée garde son avertissement, en tête (L2-12).
            let note = note
                .as_ref()
                .and_then(Note::version_warning)
                .map_or(read.clone(), |warning| warning.clone().then(read));
            Outcome::Verified {
                record,
                confidence: confidence.min(Confidence::Medium),
                note: Some(note),
            }
        }
        Outcome::Absent { .. } | Outcome::Mismatch { .. } | Outcome::Unresolvable { .. } => {
            Outcome::Candidates { items: Vec::new(), note: Note::AmbiguousSigle { sigle: *sigle } }
        }
        other => other,
    };
    Resolution { outcome, official }
}

#[expect(
    clippy::arithmetic_side_effects,
    reason = "tests : valeurs bornées par les données du test"
)]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeCorpus, PortRequest};
    use lf_domain::{
        citation::{
            Anaphora, ArticleRef, EcliFamily, IdPrefix, Sigle, Span, SpecialNum, UnsupportedCite,
        },
        contract::{Idcc, Nor},
        entity::{
            Act, ArticleDraft, ArticleText, CompanyAgreement, Convention, Deliberation, SearchPage,
            SectionDraft, TextBody, Toc, TocDraft,
        },
        fond::PaginationMode,
        id::{AccoTextId, ArticleId, CnilTextId, KaliTextId},
        text::LongText,
    };
    use pretty_assertions::assert_eq;

    const CIVIL: &str = "LEGITEXT000006070721";
    const PENAL: &str = "LEGITEXT000006070719";

    fn today() -> VersionDate {
        VersionDate::parse("2026-10-29").unwrap()
    }

    fn civil(y: u16, m: u8, d: u8) -> CivilDate {
        CivilDate::new(y, m, d).unwrap()
    }

    fn listing(id: &str, title: &str, etat: LegalStatus) -> CodeListing {
        CodeListing {
            id: LegiTextId::parse(id).unwrap(),
            title: title.to_owned(),
            etat: Some(etat),
        }
    }

    fn codes() -> CodeTable {
        CodeTable::from_result(Ok(vec![
            listing(CIVIL, "Code civil", LegalStatus::Vigueur),
            listing(PENAL, "Code pénal", LegalStatus::Vigueur),
        ]))
    }

    fn not_found() -> CorpusError {
        CorpusError::NotFound { what: "/consult".to_owned() }
    }

    fn upstream() -> CorpusError {
        CorpusError::Upstream { status: Some(503), retryable: true, detail: "down".to_owned() }
    }

    fn article(num: Option<&str>) -> ArticleText {
        ArticleText {
            article_id: ArticleId::parse("LEGIARTI000006419288").unwrap(),
            num: num.map(str::to_owned),
            etat: Some(LegalStatus::Vigueur),
            code_title: Some("Code civil".to_owned()),
            parent: None,
            path: vec![],
            full_sections_titre: None,
            date_debut: Some(civil(2016, 10, 1)),
            date_fin: None,
            text: LongText::from_plain("Texte officiel.").unwrap(),
            nota: None,
        }
    }

    fn hit(fond: Fond, id: &str) -> SearchHit {
        SearchHit::new(fond, DocumentId::parse(id).unwrap(), None).unwrap()
    }

    fn decision(id: &str, date: CivilDate, nature: Option<&str>) -> Decision {
        Decision {
            decision_id: DecisionId::parse(id).unwrap(),
            ecli: None,
            num: None,
            juridiction: None,
            formation: None,
            solution: None,
            numero_affaire: vec![],
            date_texte: Some(date),
            nature: nature.map(str::to_owned),
            title: None,
            text: LongText::from_plain("Texte de la décision.").unwrap(),
            official_summary: lf_domain::entity::OfficialSummary::default(),
            cited_case_law: None,
            applied_texts: vec![],
        }
    }

    fn first(text: &str) -> Spanned<CitationRef> {
        let mut items = parse(text);
        assert!(!items.is_empty(), "aucune citation dans {text:?}");
        items.remove(0)
    }

    async fn resolve_with(
        corpus: &FakeCorpus,
        codes: &CodeTable,
        item: &Spanned<CitationRef>,
        at: Option<VersionDate>,
    ) -> Resolution {
        Resolver::new(corpus, today(), codes).resolve_ref(item, at).await
    }

    async fn resolve(corpus: &FakeCorpus, text: &str) -> Resolution {
        resolve_with(corpus, &codes(), &first(text), None).await
    }

    fn status(resolution: &Resolution) -> CheckStatus {
        resolution.outcome.status(Proof::Production)
    }

    fn note(resolution: &Resolution) -> String {
        resolution.outcome.note(Proof::Production).map(|n| n.text()).unwrap_or_default()
    }

    fn candidates_of(outcome: Outcome) -> Option<(Vec<Candidate>, Note)> {
        match outcome {
            Outcome::Candidates { items, note } => Some((items, note)),
            _ => None,
        }
    }

    fn standalone(value: CitationRef) -> Spanned<CitationRef> {
        Spanned::new(value, Span { start: 0, end: 1 })
    }

    #[tokio::test]
    async fn today_date_uses_article_at_today() {
        let corpus = FakeCorpus::new();
        for _ in 0..3 {
            corpus.push_find_article(Err(not_found()));
        }
        let item = first("article 9 du code civil");
        let on = VersionDate::parse("2018-01-01").unwrap();
        resolve_with(&corpus, &codes(), &item, None).await;
        resolve_with(&corpus, &codes(), &item, Some(on)).await;
        // D5 : une date explicite égale au jour de Paris est la version en vigueur.
        resolve_with(&corpus, &codes(), &item, Some(today())).await;
        let civil_code = LegiTextId::parse(CIVIL).unwrap();
        assert_eq!(
            corpus.seen_requests(),
            vec![
                PortRequest::FindArticle(civil_code.clone(), "9".into(), ArticleAt::Today(today())),
                PortRequest::FindArticle(civil_code.clone(), "9".into(), ArticleAt::On(on)),
                PortRequest::FindArticle(civil_code, "9".into(), ArticleAt::Today(today())),
            ]
        );
    }

    #[tokio::test]
    async fn qualifier_date_equal_to_today_uses_article_at_today() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(not_found()));
        let item = first("article 9 du code civil en vigueur au 29 octobre 2026");
        resolve_with(&corpus, &codes(), &item, None).await;
        let civil_code = LegiTextId::parse(CIVIL).unwrap();
        assert_eq!(
            corpus.seen_requests(),
            vec![PortRequest::FindArticle(civil_code, "9".into(), ArticleAt::Today(today()))]
        );
    }

    #[tokio::test]
    async fn eli_is_sent_as_a_path_without_host() {
        const PATH: &str = "/eli/loi/2016/10/7/ECFI1524250L/jo/texte";
        let eli = standalone(CitationRef::Eli(Eli::parse(PATH).unwrap()));
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Loda, "LEGITEXT000033202746")]));
        let resolution = resolve_with(&corpus, &codes(), &eli, None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        let requests = corpus.seen_requests();
        assert!(
            matches!(
                requests.as_slice(),
                [PortRequest::FindByNumber(query)]
                    if query.fond == Fond::Loda
                        && query.kind == NumberKind::Eli
                        && query.value.as_str() == PATH
            ),
            "{requests:?}"
        );
    }

    #[tokio::test]
    async fn eli_longer_than_a_number_value_is_not_sent() {
        let path = format!("/eli/jo/{}", "a".repeat(NUMBER_VALUE_MAX_CHARS));
        let eli = Eli::parse(&path).expect("an ELI of 134 characters is valid");
        let corpus = FakeCorpus::new();
        let resolution =
            resolve_with(&corpus, &codes(), &standalone(CitationRef::Eli(eli)), None).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(note(&resolution), "Not checkable in this version (an ELI this long).");
        assert_eq!(corpus.seen_requests(), vec![]);
    }

    #[tokio::test]
    async fn key_variants_are_tried_in_order_until_one_answers() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(not_found()));
        corpus.push_find_article(Ok(article(Some("1"))));
        let resolution = resolve(&corpus, "article 1er du code civil").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        let civil_code = LegiTextId::parse(CIVIL).unwrap();
        let at = ArticleAt::Today(today());
        assert_eq!(
            corpus.seen_requests(),
            vec![
                PortRequest::FindArticle(civil_code.clone(), "1er".into(), at),
                PortRequest::FindArticle(civil_code, "1".into(), at),
            ]
        );
    }

    #[tokio::test]
    async fn an_article_with_another_number_is_a_mismatch_carrying_the_real_record() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(article(Some("10"))));
        let resolution = resolve(&corpus, "article 9 du code civil").await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited article number 9 differs from the official record (10)."
        );
        assert_eq!(resolution.outcome.record().unwrap().id.as_str(), "LEGIARTI000006419288");
        assert_eq!(resolution.official.as_deref(), Some("Texte officiel."));
    }

    /// Les tirets comptent : le numéro lu qui a les mêmes lettres et chiffres que le numéro cité
    /// mais d'autres suites de chiffres est un autre article (écart, jamais `verified`).
    #[tokio::test]
    async fn an_article_whose_number_differs_only_by_hyphens_is_a_mismatch() {
        for (cited, actual) in [("242", "24-2"), ("101", "10-1"), ("31", "3-1"), ("10-21", "102-1")]
        {
            let corpus = FakeCorpus::new();
            corpus.push_find_article(Ok(article(Some(actual))));
            let resolution = resolve(&corpus, &format!("article {cited} du code civil")).await;
            assert_eq!(status(&resolution), CheckStatus::Invalid, "{cited} contre {actual}");
        }
    }

    #[tokio::test]
    async fn a_default_sigle_reading_is_verified_with_a_note_or_stays_ambiguous() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(article(Some("121-3"))));
        let resolution = resolve(&corpus, "article 121-3 CP").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(note(&resolution), "Read 'CP' as Code pénal.");
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(not_found()));
        let resolution = resolve(&corpus, "article 121-3 CP").await;
        assert_eq!(status(&resolution), CheckStatus::Ambiguous);
        assert!(note(&resolution).starts_with("'CP' is ambiguous"));
    }

    #[tokio::test]
    async fn a_code_missing_from_the_list_or_a_failing_list_is_not_checked() {
        let corpus = FakeCorpus::new();
        let item = first("article 9 du code civil");
        let empty = CodeTable::from_result(Ok(vec![]));
        let resolution = resolve_with(&corpus, &empty, &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(note(&resolution), "Code not found in the list of codes.");
        let failing = CodeTable::from_result(Err(upstream()));
        let resolution = resolve_with(&corpus, &failing, &item, None).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
        assert_eq!(corpus.calls(), 0);
    }

    #[test]
    fn the_code_table_prefers_the_code_in_force_among_equal_titles() {
        let table = CodeTable::from_result(Ok(vec![
            listing("LEGITEXT000000000001", "Code civil", LegalStatus::Abroge),
            listing(CIVIL, "CODE  civil", LegalStatus::Vigueur),
        ]));
        assert_eq!(table.find("Code civil").unwrap().unwrap().id.as_str(), CIVIL);
        assert!(table.find("Code inconnu").unwrap().is_none());
        assert!(CodeTable::from_result(Err(upstream())).find("Code civil").is_err());
        assert!(CodeTable::empty().find("Code civil").unwrap().is_none());
    }

    #[tokio::test]
    async fn a_version_without_a_date_is_not_supported_and_makes_no_call() {
        let corpus = FakeCorpus::new();
        let resolution = resolve(&corpus, "l'article 2270-1 ancien du code civil").await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(note(&resolution), "Not checkable in this version (version date unknown).");
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn a_cassation_appeal_number_is_searched_with_and_without_the_dot() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, "JURITEXT000051743650")]));
        corpus.push_get_decision(Ok(decision("JURITEXT000051743650", civil(2025, 6, 4), None)));
        let text = "Cour de cassation, civile, Chambre civile 1, 4 juin 2025, 24-13.470, Publié au bulletin";
        let resolution = resolve(&corpus, text).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        let values: Vec<String> = corpus
            .seen_requests()
            .into_iter()
            .filter_map(|request| match request {
                PortRequest::FindByNumber(query) => Some(query.value.as_str().to_owned()),
                _ => None,
            })
            .collect();
        assert_eq!(values, ["24-13.470", "24-13470"]);
    }

    #[tokio::test]
    async fn a_cassation_decision_not_found_is_not_confirmed_and_a_wrong_date_is_a_mismatch() {
        let text = "Cour de cassation, civile, Chambre civile 1, 4 juin 2025, 24-13.470, Publié au bulletin";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve(&corpus, text).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(
            note(&resolution),
            "Could not confirm existence: nothing was found in JURI, which does not prove that it does not exist."
        );

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, "JURITEXT000051743650")]));
        corpus.push_get_decision(Ok(decision("JURITEXT000051743650", civil(2025, 6, 5), None)));
        let resolution = resolve(&corpus, text).await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited date 2025-06-04 differs from the official record (2025-06-05)."
        );
    }

    /// Pourvoi relevé (capture C4) : texte cité, identifiant, date officielle, formation lue.
    struct Recorded {
        text: &'static str,
        id: &'static str,
        date: (u16, u8, u8),
        formation: &'static str,
    }

    /// Les huit arrêts réels dont la chambre citée est la bonne (relevés C4).
    const FAITHFUL: [Recorded; 8] = [
        Recorded {
            text: "Cass. civ. 1re, 13 mars 2019, n° 18-12.605",
            id: "JURITEXT000038322046",
            date: (2019, 3, 13),
            formation: "CHAMBRE_CIVILE_1",
        },
        Recorded {
            text: "Cass. civ. 2e, 24 septembre 2009, n° 08-17.523",
            id: "JURITEXT000021080678",
            date: (2009, 9, 24),
            formation: "CHAMBRE_CIVILE_2",
        },
        Recorded {
            text: "Cass. civ. 3e, 11 février 2016, n° 14-26.866",
            id: "JURITEXT000032056669",
            date: (2016, 2, 11),
            formation: "CHAMBRE_CIVILE_3",
        },
        Recorded {
            text: "Cass. com., 3 juin 2026, n° 24-14.748",
            id: "JURITEXT000054218381",
            date: (2026, 6, 3),
            formation: "CHAMBRE_COMMERCIALE",
        },
        Recorded {
            text: "Cass. crim., 26 janvier 2010, n° 08-88.134",
            id: "JURITEXT000021854686",
            date: (2010, 1, 26),
            formation: "CHAMBRE_CRIMINELLE",
        },
        Recorded {
            text: "Cass. soc., 9 septembre 2026, n° 25-14.356",
            id: "JURITEXT000054929168",
            date: (2026, 9, 9),
            formation: "CHAMBRE_SOCIALE",
        },
        Recorded {
            text: "Cass. soc., 25 novembre 2015, n° 14-24.444",
            id: "JURITEXT000031539712",
            date: (2015, 11, 25),
            formation: "CHAMBRE_SOCIALE",
        },
        Recorded {
            text: "Cass. ch. mixte, 21 décembre 2007, n° 06-12.769",
            id: "JURITEXT000017739957",
            date: (2007, 12, 21),
            formation: "CHAMBRE_MIXTE",
        },
    ];

    /// Résout `text` contre une décision de la Cour de cassation dont la formation est `formation`.
    async fn resolve_cassation(
        text: &str,
        id: &str,
        date: (u16, u8, u8),
        formation: Option<&str>,
    ) -> Resolution {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, id)]));
        let mut official = decision(id, civil(date.0, date.1, date.2), None);
        official.formation = formation.map(str::to_owned);
        corpus.push_get_decision(Ok(official));
        resolve(&corpus, text).await
    }

    #[tokio::test]
    async fn a_wrong_cassation_chamber_is_a_mismatch() {
        // Les quatre pourvois de l'E2E (verify_citations-2), cités avec une autre chambre.
        for (text, id, date, formation, expected) in [
            (
                "Cass. civ. 1re, 25 novembre 2015, n° 14-24.444",
                "JURITEXT000031539712",
                (2015, 11, 25),
                "CHAMBRE_SOCIALE",
                "Cited chamber CIV1 differs from the official record (SOC).",
            ),
            (
                "Cass. crim., 6 octobre 2006, n° 05-13.255",
                "JURITEXT000007052928",
                (2006, 10, 6),
                "ASSEMBLEE_PLENIERE",
                "Cited chamber CRIM differs from the official record (AP).",
            ),
            (
                "Cass. com., 29 mars 1991, n° 89-15.231",
                "JURITEXT000007026394",
                (1991, 3, 29),
                "ASSEMBLEE_PLENIERE",
                "Cited chamber COM differs from the official record (AP).",
            ),
            (
                "Cass. soc., 21 décembre 2007, n° 06-12.769",
                "JURITEXT000017739957",
                (2007, 12, 21),
                "CHAMBRE_MIXTE",
                "Cited chamber SOC differs from the official record (MIXTE).",
            ),
        ] {
            let resolution = resolve_cassation(text, id, date, Some(formation)).await;
            assert_eq!(status(&resolution), CheckStatus::Invalid, "{text}");
            assert_eq!(note(&resolution), expected, "{text}");
            assert_eq!(record_id(&resolution).as_deref(), Some(id));
        }
    }

    #[tokio::test]
    async fn the_right_cassation_chamber_stays_verified_on_the_recorded_decisions() {
        for case in &FAITHFUL {
            let resolution =
                resolve_cassation(case.text, case.id, case.date, Some(case.formation)).await;
            assert_eq!(status(&resolution), CheckStatus::Verified, "{}", case.text);
            assert_eq!(resolution.outcome.note(Proof::Production), None, "{}", case.text);
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High), "{}", case.text);
        }
    }

    #[tokio::test]
    async fn a_wrong_date_and_a_wrong_chamber_are_both_reported() {
        let resolution = resolve_cassation(
            "Cass. soc., 5 mai 2021, n° 99-12.345",
            "JURITEXT000000000001",
            (2000, 12, 20),
            Some("CHAMBRE_CIVILE_1"),
        )
        .await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited date 2021-05-05 differs from the official record (2000-12-20); chamber SOC \
             differs (CIV1)."
        );
    }

    #[tokio::test]
    async fn a_formation_that_cannot_be_compared_gives_a_note_never_a_mismatch() {
        let expected = "The cited chamber could not be compared: the official record gives a \
                        formation that is not a modern Cour de cassation chamber.";
        // Valeurs réelles des relevés C4 (décisions de juridictions du fond), puis une chambre
        // historique et la chambre unique : jamais `invalid`.
        for formation in ["CT0196", "I7", "CHAMBRES_REUNIES", "CHAMBRE_CIVILE"] {
            let resolution = resolve_cassation(
                "Cass. soc., 25 novembre 2015, n° 14-24.444",
                "JURITEXT000031539712",
                (2015, 11, 25),
                Some(formation),
            )
            .await;
            assert_eq!(status(&resolution), CheckStatus::Verified, "{formation}");
            assert_eq!(note(&resolution), expected, "{formation}");
        }
    }

    #[tokio::test]
    async fn a_missing_or_blank_formation_is_not_compared_and_not_noted() {
        for formation in [None, Some(""), Some("  ")] {
            let resolution = resolve_cassation(
                "Cass. soc., 25 novembre 2015, n° 14-24.444",
                "JURITEXT000031539712",
                (2015, 11, 25),
                formation,
            )
            .await;
            assert_eq!(status(&resolution), CheckStatus::Verified, "{formation:?}");
            assert_eq!(resolution.outcome.note(Proof::Production), None, "{formation:?}");
        }
    }

    #[tokio::test]
    async fn a_cited_chamber_that_is_absent_or_historical_is_not_compared() {
        // Chambre non citée.
        let resolution = resolve_cassation(
            "Cour de cassation, 25 novembre 2015, 14-24.444",
            "JURITEXT000031539712",
            (2015, 11, 25),
            Some("CHAMBRE_SOCIALE"),
        )
        .await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(resolution.outcome.note(Proof::Production), None);
        // Chambre civile sans numéro (citée, historique) contre une chambre moderne.
        let resolution = resolve_cassation(
            "Cass. civ., 25 novembre 1925, n° 14-24.444",
            "JURITEXT000031539712",
            (1925, 11, 25),
            Some("CHAMBRE_SOCIALE"),
        )
        .await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(resolution.outcome.note(Proof::Production), None);
    }

    #[tokio::test]
    async fn the_chamber_of_a_non_cassation_decision_is_never_compared() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, "JURITEXT000046652043")]));
        let mut official = decision("JURITEXT000046652043", civil(2022, 7, 5), None);
        official.formation = Some("CHAMBRE_SOCIALE".to_owned());
        corpus.push_get_decision(Ok(official));
        let text = "Cour d'appel de Paris, Pôle 1 - Chambre 12, 5 juillet 2022, n°14/10026";
        let resolution = resolve(&corpus, text).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(resolution.outcome.note(Proof::Production), None);
    }

    /// Arrêt de la cour d'appel de Versailles du 30 mars 2011, RG `10/01944` : l'index ne le
    /// trouve que sous cette forme, zéro de tête compris (relevé en production le 2026-11-17).
    const VERSAILLES_RG: &str = "JURITEXT000023812516";

    #[tokio::test]
    async fn a_leading_zero_rg_is_searched_as_written() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, VERSAILLES_RG)]));
        corpus.push_get_decision(Ok(decision(VERSAILLES_RG, civil(2011, 3, 30), None)));
        let resolution =
            resolve(&corpus, "Cour d'appel de Versailles, 30 mars 2011, 10/01944").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Juri, NumberKind::Case, "10/01944"),
                PortRequest::GetDecision(DecisionId::parse(VERSAILLES_RG).unwrap()),
            ]
        );
    }

    #[tokio::test]
    async fn the_other_rg_width_is_tried_only_after_an_empty_answer() {
        // Écrit sans le zéro, le numéro est cherché une seconde fois avec lui.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, VERSAILLES_RG)]));
        corpus.push_get_decision(Ok(decision(VERSAILLES_RG, civil(2011, 3, 30), None)));
        let resolution =
            resolve(&corpus, "Cour d'appel de Versailles, 30 mars 2011, 10/1944").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Juri, NumberKind::Case, "10/1944"),
                find_request(Fond::Juri, NumberKind::Case, "10/01944"),
                PortRequest::GetDecision(DecisionId::parse(VERSAILLES_RG).unwrap()),
            ]
        );

        // Deux réponses vides : deux recherches, puis la note de la cour d'appel.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_find_by_number(Ok(vec![]));
        let resolution =
            resolve(&corpus, "Cour d'appel de Versailles, 30 mars 2011, 10/01944").await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::OutOfCoverage { court: "Cour d'appel" })
        );
        assert_eq!(corpus.calls_of("find_by_number"), 2);

        // Un numéro sur cinq chiffres significatifs n'a qu'une forme : une seule recherche.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve(&corpus, "Cour d'appel de Paris, 23 juin 2025, n° 24/15215").await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(corpus.calls_of("find_by_number"), 1);
    }

    #[tokio::test]
    async fn more_than_five_hits_are_ambiguous_with_five_candidates() {
        let corpus = FakeCorpus::new();
        let hits =
            (1..=6).map(|n| hit(Fond::Juri, &format!("JURITEXT{n:012}"))).collect::<Vec<_>>();
        corpus.push_find_by_number(Ok(hits));
        let resolution = resolve(
            &corpus,
            "Cour d'appel de Paris, Pôle 1 - Chambre 12, 23 juin 2025, n°24/15215",
        )
        .await;
        let (items, note) =
            candidates_of(resolution.outcome).expect("des candidats étaient attendus");
        assert_eq!(items.len(), 5);
        assert!(
            items.iter().all(|c| c.kind == CandidateKind::Juri && c.confidence == Confidence::Low)
        );
        assert_eq!(note.text(), "6 records match; call fr_resolve to list them.");
        assert_eq!(corpus.calls_of("get_decision"), 0);
    }

    const SOC_CITED: &str = "Cass. soc., 17 mars 2021, n° 00-00.000";

    fn juri_ids(count: usize) -> Vec<String> {
        (1..=count).map(|n| format!("JURITEXT{n:012}")).collect()
    }

    /// errors-6 : plusieurs enregistrements portent le numéro, aucun à la date citée.
    #[tokio::test]
    async fn records_of_the_number_none_dated_the_cited_day_are_unresolvable() {
        let ids = juri_ids(3);
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(ids.iter().map(|id| hit(Fond::Juri, id)).collect()));
        for (id, year) in ids.iter().zip([1989, 2003, 2004]) {
            corpus.push_get_decision(Ok(decision(id, civil(year, 3, 17), None)));
        }
        let resolution = resolve(&corpus, SOC_CITED).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(
            note(&resolution),
            "3 records share number 00-00.000, none dated 2021-03-17; dates found: 1989-03-17, \
             2003-03-17, 2004-03-17."
        );
        assert_eq!(corpus.calls_of("get_decision"), 3);
    }

    /// Jumeaux « vrai positif conservé » : un enregistrement du jour cité reste le choix sûr ; une
    /// décision sans date ne peut rien écarter ; sans date citée, rien n'est écarté.
    #[tokio::test]
    async fn a_record_of_the_cited_day_or_an_undated_one_keeps_the_choice() {
        let ids = juri_ids(2);
        let run = |dates: [Option<CivilDate>; 2], text: &'static str| {
            let ids = ids.clone();
            async move {
                let corpus = FakeCorpus::new();
                corpus.push_find_by_number(Ok(ids.iter().map(|id| hit(Fond::Juri, id)).collect()));
                for (id, date) in ids.iter().zip(dates) {
                    let mut record = decision(id, civil(2000, 1, 1), None);
                    record.date_texte = date;
                    corpus.push_get_decision(Ok(record));
                }
                resolve(&corpus, text).await
            }
        };
        let day = Some(civil(2021, 3, 17));
        let other = Some(civil(2003, 3, 17));
        let chosen = run([other, day], SOC_CITED).await;
        assert_eq!(status(&chosen), CheckStatus::Verified);
        assert_eq!(confidence_of(&chosen.outcome), Some(Confidence::High));
        assert_eq!(record_id(&chosen).as_deref(), Some("JURITEXT000000000002"));
        let undated = run([other, None], SOC_CITED).await;
        assert_eq!(status(&undated), CheckStatus::Ambiguous);
        let no_date = run([other, other], "Cass. soc., n° 00-00.000").await;
        assert_eq!(status(&no_date), CheckStatus::Ambiguous);
    }

    /// errors-6, au-delà de cinq hits : les hits JURI n'ont pas de date, c'est le titre qui la dit
    /// (comme en bac à sable).
    #[tokio::test]
    async fn more_than_five_hits_titled_with_other_days_are_unresolvable_without_a_consultation() {
        let ids = juri_ids(8);
        let titles = [
            "Cour de cassation, civile, Chambre sociale, 9 décembre 1989, 00-00.000, Publié au bulletin",
            "Cour de cassation, Chambre sociale, du 12 mars 2003, 00-00.000",
            "Cour de cassation, civile, Chambre sociale, 4 mai 2004, 00-00.000",
            "Cour de cassation, civile, Chambre sociale, 1 mai 2004, 00-00.000",
            "Cour de cassation, civile, Chambre sociale, 2 mai 2004, 00-00.000",
            "Cour de cassation, civile, Chambre sociale, 3 mai 2004, 00-00.000",
            "Cour de cassation, civile, Chambre sociale, 5 mai 2004, 00-00.000",
            "Cour de cassation, civile, Chambre sociale, 6 mai 2004, 00-00.000",
        ];
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(ids
            .iter()
            .zip(titles)
            .map(|(id, title)| titled(Fond::Juri, id, title))
            .collect()));
        let resolution = resolve(&corpus, SOC_CITED).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(
            note(&resolution),
            "8 records share number 00-00.000, none dated 2021-03-17; dates found: 1989-12-09, \
             2003-03-12, 2004-05-01, 2004-05-02, 2004-05-03 and 3 more."
        );
        assert_eq!(corpus.calls_of("get_decision"), 0);
    }

    /// errors-6 rejoué sur les titres réels de la sandbox (« …, du 19 janvier 2004, 00-00.000,
    /// Publié au bulletin ») : huit enregistrements, aucun le 17 mars 2021.
    #[tokio::test]
    async fn sandbox_titles_of_eight_records_none_on_the_cited_day_are_unresolvable() {
        let ids = juri_ids(8);
        let titles = [
            "Cour de Cassation, Chambre civile 2, du 25 janvier 1989, 00-00.000, Inédit",
            "Cour de Cassation, Chambre civile 3, du 20 juillet 1989, 00-00.000, Inédit",
            "Cour de Cassation, Chambre sociale, du 18 octobre 1989, 00-00.000, Inédit",
            "Cour de Cassation, Cour de cassation saisie pour avis, du 1 décembre 2003, 00-00.000, Publié au bulletin",
            "Tribunal des Conflits, du 19 janvier 2004, 00-00.000, Publié au bulletin",
            "Tribunal des Conflits, du 19 janvier 2004, 00-00.000, Publié au bulletin",
            "Tribunal des Conflits, du 19 janvier 2004, 00-00.000, Publié au bulletin",
            "Tribunal des Conflits, du 19 janvier 2004, 00-00.000, Publié au bulletin",
        ];
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(ids
            .iter()
            .zip(titles)
            .map(|(id, title)| titled(Fond::Juri, id, title))
            .collect()));
        let resolution = resolve(&corpus, SOC_CITED).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(
            note(&resolution),
            "8 records share number 00-00.000, none dated 2021-03-17; dates found: 1989-01-25, \
             1989-07-20, 1989-10-18, 2003-12-01, 2004-01-19."
        );
        assert_eq!(corpus.calls_of("get_decision"), 0);
    }

    /// Jumeaux : un titre à la date citée garde les candidats ; un titre illisible n'écarte rien ;
    /// sans date citée, rien n'est filtré.
    #[tokio::test]
    async fn more_than_five_hits_keep_their_candidates_when_a_title_fits_or_cannot_be_read() {
        let other = "Cour de cassation, civile, Chambre sociale, 4 mai 2004, 00-00.000";
        let day = "Cour de cassation, civile, Chambre sociale, 17 mars 2021, 00-00.000";
        let ids = juri_ids(7);
        let run = |odd: Option<&'static str>, text: &'static str| {
            let ids = ids.clone();
            async move {
                let mut hits: Vec<SearchHit> =
                    ids.iter().map(|id| titled(Fond::Juri, id, other)).collect();
                hits[3].title = odd.map(str::to_owned);
                let corpus = FakeCorpus::new();
                corpus.push_find_by_number(Ok(hits));
                resolve(&corpus, text).await
            }
        };
        for (odd, text) in [
            (Some(day), SOC_CITED),
            (Some("Chambre sociale"), SOC_CITED),
            (None, SOC_CITED),
            (Some(other), "Cass. soc., n° 00-00.000"),
        ] {
            let resolution = run(odd, text).await;
            let (items, note) = candidates_of(resolution.outcome).expect("des candidats");
            assert_eq!(items.len(), MAX_CANDIDATES, "{odd:?} {text}");
            assert_eq!(note, Note::Candidates { n: 7 }, "{odd:?} {text}");
        }
    }

    #[test]
    fn a_decision_title_gives_its_own_date_and_never_a_cited_text() {
        let dated = |title: &str| judged_on(&titled(Fond::Juri, "JURITEXT000000000001", title));
        assert_eq!(
            dated("Cour de cassation, civile, Chambre sociale, 21 mai 2025, 22-11.901"),
            Some(civil(2025, 5, 21))
        );
        assert_eq!(
            dated("Conseil d'État, 10ème - 9ème chambres réunies, 30/01/2020, 419837"),
            Some(civil(2020, 1, 30))
        );
        assert_eq!(
            dated(
                "Décision 2000-433 DC - 27 juillet 2000 - Loi modifiant la loi n° 86-1067 du 30 septembre 1986"
            ),
            Some(civil(2000, 7, 27))
        );
        // Titres réels de la sandbox (errors-6) : « du », jour « 1 » sans « er », juridictions
        // sans chambre, majuscules.
        assert_eq!(
            dated("Tribunal des Conflits, du 19 janvier 2004, 00-00.000, Publié au bulletin"),
            Some(civil(2004, 1, 19))
        );
        assert_eq!(
            dated("Cour de Cassation, Chambre sociale, du 18 octobre 1989, 00-00.000, Inédit"),
            Some(civil(1989, 10, 18))
        );
        assert_eq!(
            dated(
                "Cour de Cassation, Cour de cassation saisie pour avis, du 1 décembre 2003, 00-00.000, Publié au bulletin"
            ),
            Some(civil(2003, 12, 1))
        );
        assert_eq!(
            dated(
                "Cour de cassation, civile, Chambre sociale, 21 mai 2025, 23-11.110, Publié au bulletin"
            ),
            Some(civil(2025, 5, 21))
        );
        // Autres formes relevées : cour d'appel (sans numéro de pourvoi), CAA, CONSTIT à jour
        // zéro-rempli, « 1er ».
        assert_eq!(
            dated("Cour d'appel de Reims, soc, du 29 janvier 2003, 99/02184"),
            Some(civil(2003, 1, 29))
        );
        assert_eq!(
            dated(
                "CAA de MARSEILLE, 1ère chambre - formation à 3, 07/06/2018, 16MA02959, Inédit au recueil Lebon"
            ),
            Some(civil(2018, 6, 7))
        );
        assert_eq!(
            dated(
                "Décision 2018-769 DC - 04 septembre 2018 - Loi pour la <mark>liberté</mark> de choisir"
            ),
            Some(civil(2018, 9, 4))
        );
        assert_eq!(
            dated("Cour de Cassation, Chambre civile 1, du 1er juillet 1981, 79-14.757, Inédit"),
            Some(civil(1981, 7, 1))
        );
        // Un titre sans date, sans décision (un texte seul) ou absent ne se lit pas ; un jour
        // impossible non plus.
        assert_eq!(dated("Cour de Cassation, Chambre sociale, 77-41.406, Inédit"), None);
        assert_eq!(
            dated("Cour de Cassation, Chambre sociale, du 31 février 2003, 77-41.406"),
            None
        );
        assert_eq!(dated("Cour de cassation, Chambre sociale, 22-11.901"), None);
        assert_eq!(dated("Loi n° 2016-1321 du 7 octobre 2016"), None);
        assert_eq!(judged_on(&hit(Fond::Juri, "JURITEXT000000000001")), None);
    }

    #[test]
    fn no_decision_is_on_the_day_only_when_several_are_all_dated_another_day() {
        let day = civil(2025, 6, 4);
        let other = [civil(2025, 6, 5), civil(2025, 6, 6)];
        assert!(none_on_the_day(&found_of(&other, None), day));
        // Une seule décision : c'est un écart de date, pas une absence.
        assert!(!none_on_the_day(&found_of(&other[..1], None), day));
        assert!(!none_on_the_day(&found_of(&[other[0], day], None), day));
        let mut undated = found_of(&other, None);
        undated[1].1.date_texte = None;
        assert!(!none_on_the_day(&undated, day));
    }

    #[test]
    fn the_no_record_at_date_note_counts_records_and_lists_distinct_sorted_dates() {
        let day = civil(1400, 1, 1);
        let dates = vec![civil(2004, 1, 2), civil(1989, 1, 1), civil(2004, 1, 2)];
        let resolution = no_record_at_date("00-00.000", day, dates);
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(
            note(&resolution),
            "3 records share number 00-00.000, none dated 1400-01-01; dates found: 1989-01-01, \
             2004-01-02."
        );
        let many = (1..=7).map(|d| civil(2000, 1, d)).collect();
        assert_eq!(
            note(&no_record_at_date("1", day, many)),
            "7 records share number 1, none dated 1400-01-01; dates found: 2000-01-01, \
             2000-01-02, 2000-01-03, 2000-01-04, 2000-01-05 and 2 more."
        );
    }

    /// Reports de W3 (possibles depuis L1-08) : « loi 89-462 » et « loi 78-17 », sans « n° » ni
    /// date, cherchent la forme courte et rendent le candidat en confiance moyenne (L2-02).
    #[tokio::test]
    async fn a_pre_2000_law_cited_without_n_degree_is_searched_by_its_short_number() {
        for (cited, number, id, title) in [
            (
                "loi 89-462",
                "89-462",
                "LEGITEXT000006069108",
                "Loi n° 89-462 du 6 juillet 1989 tendant à améliorer les rapports locatifs",
            ),
            (
                "loi 78-17",
                "78-17",
                "LEGITEXT000006068624",
                "Loi n° 78-17 du 6 janvier 1978 relative à l'informatique, aux fichiers et aux libertés",
            ),
        ] {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![loda_hit(id, "LOI", title, None)]));
            let resolution = resolve(&corpus, cited).await;
            assert_eq!(record_id(&resolution).as_deref(), Some(id), "{cited}");
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium), "{cited}");
            assert_eq!(
                corpus.seen_requests(),
                vec![find_request(Fond::Loda, NumberKind::Text, number)],
                "{cited}"
            );
        }
    }

    /// L2-16 (decisions-11) : « 71-44 DC » est cherchée sous `71-44` (relevé C2), une seule fois.
    #[tokio::test]
    async fn a_constitutional_decision_of_1971_is_searched_as_71_44() {
        let id = "CONSTEXT000017665605";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Constit, id)]));
        corpus.push_get_decision(Ok(decision(id, civil(1971, 7, 16), Some("DC"))));
        let text = "Cons. const., décision n° 71-44 DC du 16 juillet 1971";
        let resolution = resolve(&corpus, text).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(record_id(&resolution).as_deref(), Some(id));
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Constit, NumberKind::Decision, "71-44"),
                PortRequest::GetDecision(DecisionId::parse(id).unwrap()),
            ]
        );

        // Introuvable : une seule recherche, sans la forme à quatre chiffres qui n'existe pas.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve(&corpus, text).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "CONSTIT" })
        );
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Constit, NumberKind::Decision, "71-44")]
        );
    }

    #[tokio::test]
    async fn a_constitutional_decision_of_another_type_is_a_mismatch() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Constit, "CONSTEXT000052555275")]));
        corpus.push_get_decision(Ok(decision(
            "CONSTEXT000052555275",
            civil(2025, 11, 7),
            Some("DC"),
        )));
        let text = "Cons. const., decision n° 2025-1173 QPC du 7 novembre 2025";
        let resolution = resolve(&corpus, text).await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited decision type QPC differs from the official record (DC)."
        );

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Constit, "CONSTEXT000052555275")]));
        corpus.push_get_decision(Ok(decision(
            "CONSTEXT000052555275",
            civil(2025, 11, 7),
            Some("QPC"),
        )));
        assert_eq!(status(&resolve(&corpus, text).await), CheckStatus::Verified);
        assert!(matches!(
            &corpus.seen_requests()[0],
            PortRequest::FindByNumber(query)
                if query.fond == Fond::Constit && query.value.as_str() == "2025-1173"
        ));
    }

    fn deliberation(date: CivilDate) -> Deliberation {
        Deliberation {
            deliberation_id: CnilTextId::parse("CNILTEXT000053352643").unwrap(),
            num: Some("SAN-2026-002".to_owned()),
            nature: None,
            nature_delib: None,
            etat: None,
            date_texte: Some(date),
            date_publication: None,
            title: None,
            title_long: None,
            text: LongText::default(),
        }
    }

    #[tokio::test]
    async fn a_cnil_deliberation_is_checked_on_its_date() {
        let text = "Délibération SAN-2026-002 du 8 janvier 2026";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, "CNILTEXT000053352643")]));
        corpus.push_get_deliberation(Ok(deliberation(civil(2026, 1, 8))));
        let resolution = resolve(&corpus, text).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert!(matches!(
            &corpus.seen_requests()[0],
            PortRequest::FindByNumber(query)
                if query.fond == Fond::Cnil && query.value.as_str() == "SAN-2026-002"
        ));

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, "CNILTEXT000053352643")]));
        corpus.push_get_deliberation(Ok(deliberation(civil(2026, 1, 9))));
        assert_eq!(status(&resolve(&corpus, text).await), CheckStatus::Invalid);

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve(&corpus, text).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(
            note(&resolution),
            "Could not confirm existence: nothing was found in CNIL, which does not prove that it does not exist."
        );
    }

    #[tokio::test]
    async fn an_idcc_nor_or_eli_is_searched_in_its_index() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Kali, "KALITEXT000005635096")]));
        let resolution = resolve(&corpus, "CCN Syntec (IDCC 1486, brochure n° 3018)").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert!(matches!(
            &corpus.seen_requests()[0],
            PortRequest::FindByNumber(query)
                if query.fond == Fond::Kali && query.value.as_str() == "1486"
        ));

        let nor = standalone(CitationRef::Nor(Nor::parse("ECFI1524250L").unwrap()));
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve_with(&corpus, &codes(), &nor, None).await;
        assert_eq!(
            note(&resolution),
            "Could not confirm existence: nothing was found in LODA, which does not prove that it does not exist."
        );
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Loda, "LEGITEXT000033202746")]));
        assert_eq!(
            status(&resolve_with(&corpus, &codes(), &nor, None).await),
            CheckStatus::Verified
        );
    }

    fn id_citation(
        prefix: IdPrefix,
        digits: u64,
        version_start: Option<CivilDate>,
    ) -> Spanned<CitationRef> {
        standalone(CitationRef::LegifranceId(LegifranceIdRef {
            prefix,
            digits,
            version_start,
            url_kind: None,
        }))
    }

    #[tokio::test]
    async fn a_cited_identifier_is_consulted_by_its_family() {
        let corpus = FakeCorpus::new();
        corpus.push_get_decision(Ok(decision("JURITEXT000051743650", civil(2025, 6, 4), None)));
        let item = id_citation(IdPrefix::JuriText, 51_743_650, None);
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(resolution.official.as_deref(), Some("Texte de la décision."));

        let corpus = FakeCorpus::new();
        corpus.push_get_act(Ok(Act {
            text_id: LegiTextId::parse("LEGITEXT000033205014").unwrap(),
            body: TextBody::default(),
        }));
        let item = id_citation(IdPrefix::LegiText, 33_205_014, Some(civil(2023, 9, 8)));
        assert_eq!(
            status(&resolve_with(&corpus, &codes(), &item, None).await),
            CheckStatus::Verified
        );
        assert_eq!(
            corpus.seen_requests(),
            vec![PortRequest::GetAct(
                LegiTextId::parse("LEGITEXT000033205014").unwrap(),
                VersionDate::parse("2023-09-08").unwrap()
            )]
        );

        // Sans version citée : le jour de Paris.
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Err(not_found()));
        let item = id_citation(IdPrefix::LegiText, 33_205_014, None);
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        // Seule une absence prouvée en production est `not_found`.
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert!(
            matches!(&corpus.seen_requests()[0], PortRequest::GetAct(_, date) if *date == today())
        );
    }

    #[tokio::test]
    async fn identifiers_without_a_consultation_endpoint_are_not_supported() {
        let corpus = FakeCorpus::new();
        for item in [
            id_citation(IdPrefix::LegiScta, 6_070_721, None),
            id_citation(IdPrefix::KaliCont, 5_635_096, None),
        ] {
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(status(&resolution), CheckStatus::Unresolvable);
            assert!(note(&resolution).starts_with("Not checkable in this version"));
        }
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn jorf_identifier_and_jorf_nor_resolve_with_initial_text_note() {
        use lf_domain::entity::{JorfAct, JorfArticle, TextBody};
        use lf_domain::id::JorfTextId;
        use lf_domain::text::LongText;

        let corpus = FakeCorpus::new();
        let jorf = JorfAct {
            text_id: JorfTextId::parse("JORFTEXT000054341315").unwrap(),
            body: TextBody {
                title: Some("Arrêté du 26 juin 2026".to_owned()),
                ..TextBody::default()
            },
            eli: None,
            has_consolidated_version: Some(true),
            inap: false,
            dereferenced: false,
            articles: vec![
                JorfArticle {
                    num: None,
                    section_path: vec![],
                    text: LongText::from_plain("").unwrap(),
                },
                JorfArticle {
                    num: Some("1".to_owned()),
                    section_path: vec![],
                    text: LongText::from_plain("Le taux est fixé à 2,62 %.").unwrap(),
                },
            ],
        };
        corpus.push_get_jorf(Ok(jorf.clone()));
        let item = id_citation(IdPrefix::JorfText, 54_341_315, None);
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            resolution.outcome.record().unwrap().source_url,
            "https://www.legifrance.gouv.fr/jorf/id/JORFTEXT000054341315"
        );
        assert_eq!(resolution.official.as_deref(), Some("Le taux est fixé à 2,62 %."));
        assert_eq!(note(&resolution), Note::JorfInitialText.text());

        // Texte protégé (inap ou dereferenced) : corps omis de `official`, statut verified conservé.
        for (inap, dereferenced) in [(true, false), (false, true)] {
            let corpus = FakeCorpus::new();
            corpus.push_get_jorf(Ok(JorfAct { inap, dereferenced, ..jorf.clone() }));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            assert_eq!(resolution.official, None);
        }

        // JORFTEXT introuvable : `NotFound` remonte en `not_found`.
        let corpus = FakeCorpus::new();
        corpus.push_get_jorf(Err(CorpusError::NotFound { what: "/consult/jorf".to_owned() }));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);

        // NOR sans LODA (hit de fond JORF) : résolu avec la note JORF initiale.
        let corpus = FakeCorpus::new();
        let mut jorf_hit =
            SearchHit::new(Fond::Jorf, DocumentId::parse("JORFTEXT000055064545").unwrap(), None)
                .unwrap();
        jorf_hit.title = Some("Avis relatif aux nouvelles catégories du seuil de l'usure".into());
        corpus.push_find_by_number(Ok(vec![jorf_hit]));
        let parsed = lf_domain::citation::parse("NOR ECOT2628305V");
        let resolution = resolve_with(&corpus, &codes(), &parsed[0], None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            resolution.outcome.record().unwrap().source_url,
            "https://www.legifrance.gouv.fr/jorf/id/JORFTEXT000055064545"
        );
        assert_eq!(note(&resolution), Note::JorfInitialText.text());
    }

    const LAW: &str = "article 6 de la loi n° 2016-1321 du 7 octobre 2016";

    fn law_hit() -> SearchHit {
        let mut law = hit(Fond::Loda, "LEGITEXT000033202746");
        law.nature = Some("LOI".to_owned());
        // Comme en bac à sable : `date` est la date d'entrée en vigueur, pas la signature.
        law.date = Some(civil(2016, 10, 9));
        law.title =
            Some("LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique (1)".into());
        law
    }

    /// Un texte LODA tel que la recherche par numéro le rend : nature, titre et `date` (celle de
    /// l'entrée en vigueur, qui n'est jamais la signature).
    fn loda_hit(id: &str, nature: &str, title: &str, date: Option<CivilDate>) -> SearchHit {
        let mut found = titled(Fond::Loda, id, title);
        found.nature = Some(nature.to_owned());
        found.date = date;
        found
    }

    #[tokio::test]
    async fn an_article_of_a_resolved_text_is_searched_in_that_text() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Ok(article(Some("6"))));
        let resolution = resolve(&corpus, LAW).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            corpus.seen_requests()[1],
            PortRequest::FindArticle(
                LegiTextId::parse("LEGITEXT000033202746").unwrap(),
                "6".to_owned(),
                ArticleAt::Today(today())
            )
        );
    }

    #[tokio::test]
    async fn absence_in_a_text_needs_a_sure_text() {
        // Texte sûr (date citée et concordante) : l'absence est une preuve.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Err(not_found()));
        // U10 : l'absence se prouve par le sommaire (sans l'article 6), et la note nomme la loi.
        corpus.push_get_act(Ok(toc_act(&[toc_entry(1, "1", None)])));
        let resolution = resolve(&corpus, LAW).await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert_eq!(
            note(&resolution),
            "LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique (1) has no article 6 in force on 2026-10-29. The article may exist in an earlier or later version; retry with a date."
        );
        // Texte sans date citée : confiance moyenne, l'absence ne prouve rien.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Ok(toc_act(&[toc_entry(1, "1", None)])));
        let resolution = resolve(&corpus, "article 6 de la loi n° 2016-1321").await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
    }

    #[tokio::test]
    async fn a_text_of_another_nature_or_several_texts_are_not_confirmed() {
        let corpus = FakeCorpus::new();
        let mut decree = law_hit();
        decree.nature = Some("DECRET".to_owned());
        corpus.push_find_by_number(Ok(vec![decree]));
        let resolution = resolve(&corpus, "loi n° 2016-1321 du 7 octobre 2016").await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited nature LOI differs from the official record (DECRET)."
        );

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit(), law_hit()]));
        let resolution = resolve(&corpus, "loi n° 2016-1321 du 7 octobre 2016").await;
        assert_eq!(status(&resolution), CheckStatus::Ambiguous);

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve(&corpus, "loi n° 2016-1321 du 7 octobre 2016").await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
    }

    #[test]
    fn the_parser_verdicts_are_decided_offline() {
        let cases = [
            (
                "Cass. civ. 4e, 3 mars 2020, n° 18-12.345",
                CheckStatus::Invalid,
                "There is no such civil chamber at the Cour de cassation.",
            ),
            ("CE, 31 février 2020, n° 123456", CheckStatus::Invalid, "The date does not exist."),
            (
                "art. L. 52-8 CE",
                CheckStatus::Ambiguous,
                "'CE' is ambiguous (Conseil d'État, Code électoral); name the code in full.",
            ),
            (
                "conformément à l'article 12",
                CheckStatus::Ambiguous,
                "No recognised code or text for article 12 (an unknown or unattached abbreviation counts as missing); \
                 name the code next to the article, in full.",
            ),
            (
                "Décision 2025-1173",
                CheckStatus::Ambiguous,
                "No court given: name it, or call fr_resolve to list the matching decisions.",
            ),
            (
                "Crim., 28 mars 2018",
                CheckStatus::Ambiguous,
                "No case number: use fr_search (fond=JURI, date_from=2018-03-28, date_to=2018-03-28).",
            ),
            (
                "l'avenant n° 18",
                CheckStatus::Ambiguous,
                "No collective agreement identified; give its IDCC (e.g. 'IDCC 1486').",
            ),
            (
                "Bull. civ. I, n° 270",
                CheckStatus::Unresolvable,
                "Not checkable in this version (publication reference).",
            ),
            (
                "note sous D. 2016, p. 1234",
                CheckStatus::Unresolvable,
                "Legal scholarship is not on Légifrance (see EUR-Lex / HUDOC).",
            ),
            (
                "la loi Macron",
                CheckStatus::Unresolvable,
                "A popular name is not a citation; find the text with fr_search.",
            ),
        ];
        for (text, expected, expected_note) in cases {
            let item = first(text);
            let done = offline(&item);
            assert!(done.is_some(), "{text:?} devait être tranchée hors ligne");
            let done = done.unwrap();
            assert_eq!(status(&done), expected, "{text}");
            assert_eq!(note(&done), expected_note, "{text}");
        }
        // Une citation cherchable n'est pas tranchée hors ligne.
        assert!(offline(&first("article 9 du code civil")).is_none());
        assert!(!needs_codes(&first("la loi Macron")));
        assert!(needs_codes(&first("article 9 du code civil")));
        assert!(!needs_codes(&first("Crim., 28 mars 2018")));
    }

    #[test]
    fn jorf_and_preamble_paragraphs_are_not_supported_offline() {
        use lf_domain::citation::JorfCite;
        let jorf = standalone(CitationRef::Jorf(JorfCite {
            number: Some(263),
            date: None,
            texte: Some(152),
            page: None,
        }));
        assert_eq!(note(&offline(&jorf).unwrap()), "Not checkable in this version (JORF).");
    }

    #[test]
    fn statuses_follow_the_source_for_an_absence() {
        let absent = Outcome::Absent {
            prod: Note::NoRecord { family: "text", value: "1".to_owned(), date: None },
            miss: Miss { family: "text", value: "1".to_owned(), date: None, date_given: false },
        };
        // Seule la production prouve l'absence ; le bac à sable et l'instantané local ne prouvent rien.
        assert_eq!(absent.status(Proof::Production), CheckStatus::NotFound);
        assert_eq!(absent.status(Proof::Sandbox), CheckStatus::Unresolvable);
        assert_eq!(absent.status(Proof::Snapshot), CheckStatus::Unresolvable);
        assert_eq!(absent.note(Proof::Production).unwrap().text(), "No text record matches 1.");
        assert_eq!(
            absent.note(Proof::Sandbox).unwrap().text(),
            "No text record matches 1 in the PISTE sandbox; sandbox data differ from production."
        );
        assert_eq!(
            absent.note(Proof::Snapshot).unwrap().text(),
            "No text record matches 1 in the local DILA snapshot, which may be out of date."
        );
        let failed = Outcome::Failed(upstream());
        assert_eq!(failed.status(Proof::Production), CheckStatus::Unresolvable);
        assert_eq!(failed.note(Proof::Production).unwrap().text(), "Not checked: upstream error.");
        assert!(failed.record().is_none());
    }

    /// Le drapeau d'instantané local l'emporte sur l'environnement : l'index local se déclare
    /// `production` dans l'audit, et c'est précisément pour cela que le drapeau existe.
    #[test]
    fn the_local_snapshot_flag_overrides_the_declared_environment() {
        assert_eq!(Proof::of(PisteEnvironment::Production, false), Proof::Production);
        assert_eq!(Proof::of(PisteEnvironment::Sandbox, false), Proof::Sandbox);
        assert_eq!(Proof::of(PisteEnvironment::Production, true), Proof::Snapshot);
        assert_eq!(Proof::of(PisteEnvironment::Sandbox, true), Proof::Snapshot);
    }

    // ----------------------------------------------------------------------------------------
    // Constructeurs des tests de couverture et de mutation
    // ----------------------------------------------------------------------------------------

    fn art(text: &str) -> ArticleRef {
        ArticleRef { num: text.parse().unwrap(), sub: vec![], range_to: None }
    }

    /// Alinéa du Préambule : un article sans numéro, de clé vide.
    fn preamble_article() -> ArticleRef {
        let num = ArticleNum {
            prefix: None,
            special: Some(SpecialNum::SansNumero),
            base: vec![],
            latin: None,
            latin_sub: None,
            letters: None,
            latin_after: None,
        };
        ArticleRef { num, sub: vec![], range_to: None }
    }

    fn cassation() -> Court {
        Court::CourDeCassation { chamber: None }
    }

    fn conseil_etat() -> Court {
        Court::ConseilEtat { formation: None, chambers: vec![] }
    }

    fn pourvoi() -> CaseNumber {
        CaseNumber::Pourvoi("24-13.470".parse().unwrap())
    }

    fn decision_cite(
        court: Option<Court>,
        numbers: Vec<CaseNumber>,
        date: Option<CivilDate>,
    ) -> DecisionCite {
        DecisionCite {
            court,
            court_via: None,
            date,
            numbers,
            kind: None,
            publication: None,
            solution: None,
            parties: None,
            subject: None,
            arret_num: None,
            formation_code: None,
            publication_codes: vec![],
        }
    }

    fn decision_item(
        court: Option<Court>,
        numbers: Vec<CaseNumber>,
        date: Option<CivilDate>,
    ) -> Spanned<CitationRef> {
        standalone(CitationRef::Decision(decision_cite(court, numbers, date)))
    }

    fn with_ambiguity(
        mut item: Spanned<CitationRef>,
        ambiguity: Ambiguity,
    ) -> Spanned<CitationRef> {
        item.ambiguity = Some(ambiguity);
        item
    }

    fn convention_cite(idcc: Option<u16>, avenant: Option<u32>) -> ConventionCite {
        ConventionCite {
            kind: None,
            idcc: idcc.and_then(|n| Idcc::parse(&n.to_string())),
            brochure: None,
            avenant,
            title_hint: None,
            date: None,
        }
    }

    fn convention_item(idcc: Option<u16>, avenant: Option<u32>) -> Spanned<CitationRef> {
        standalone(CitationRef::Convention(convention_cite(idcc, avenant)))
    }

    fn text_cite(
        nature: TextNature,
        number: Option<(u16, u32)>,
        date: Option<CivilDate>,
    ) -> TextCite {
        TextCite {
            nature,
            number: number.map(|(year, seq)| TextNumber {
                year: Some(year),
                seq,
                extra: None,
                raw: format!("{year}-{seq}"),
            }),
            date,
            date_raw: None,
            title_hint: None,
            anaphora: None,
            appellation: None,
            emitter: None,
        }
    }

    fn nor_item() -> Spanned<CitationRef> {
        standalone(CitationRef::Nor(Nor::parse("ECFI1524250L").unwrap()))
    }

    fn code_item(code: CodeRef, article: ArticleRef) -> Spanned<CitationRef> {
        standalone(CitationRef::CodeArticle { code, article, version: None, code_via: None })
    }

    fn ambiguous_outcome(note: Note) -> Outcome {
        Outcome::Candidates { items: Vec::new(), note }
    }

    fn unresolvable_outcome(note: Note) -> Outcome {
        Outcome::Unresolvable { note }
    }

    fn confidence_of(outcome: &Outcome) -> Option<Confidence> {
        if let Outcome::Verified { confidence, .. } = outcome { Some(*confidence) } else { None }
    }

    fn find_request(fond: Fond, kind: NumberKind, value: &str) -> PortRequest {
        let value = NumberValue::parse(value).unwrap();
        PortRequest::FindByNumber(NumberQuery::new(fond, kind, value, today()).unwrap())
    }

    fn resolver<'a>(corpus: &'a FakeCorpus, codes: &'a CodeTable) -> Resolver<'a, FakeCorpus> {
        Resolver::new(corpus, today(), codes)
    }

    fn titled(fond: Fond, id: &str, title: &str) -> SearchHit {
        let mut record = hit(fond, id);
        record.title = Some(title.to_owned());
        record
    }

    fn with_ecli(mut found: Decision, ecli: Option<&str>) -> Decision {
        found.ecli = ecli.map(|ecli| Ecli::parse(ecli).unwrap());
        found
    }

    // ----------------------------------------------------------------------------------------
    // Issues hors ligne
    // ----------------------------------------------------------------------------------------

    #[test]
    fn every_impossible_flag_states_its_own_fact() {
        let cases = [
            (Flag::DateInvalide, "The date does not exist"),
            (Flag::AnneeFuture, "The year is in the future"),
            (
                Flag::ChambreInexistante("civ4".to_owned()),
                "There is no such civil chamber at the Cour de cassation",
            ),
            (
                Flag::ChambreCassInconnue("XX".to_owned()),
                "There is no such chamber at the Cour de cassation",
            ),
            (
                Flag::EcliOrdinalNonConforme(EcliFamily::Cc),
                "The ECLI ordinal does not follow the form of that court",
            ),
            (
                Flag::EcliAnneeAnterieureNumero,
                "The ECLI year is earlier than the year of the number",
            ),
            (
                Flag::AnneePourvoiPosterieure,
                "The year of the appeal number is after the decision year",
            ),
            (Flag::EcliCodeCeSeul, "The citation is impossible"),
        ];
        for (flag, fact) in cases {
            assert_eq!(fact_of(&flag), fact, "{flag:?}");
        }
    }

    #[test]
    fn every_unsupported_family_has_its_own_name() {
        let cases = [
            (UnsupportedFamily::Ue, "EU law"),
            (UnsupportedFamily::Cjue, "CJEU case law"),
            (UnsupportedFamily::Cedh, "ECHR law and case law"),
            (UnsupportedFamily::Doctrine, "Legal scholarship"),
            (UnsupportedFamily::Recueil, "A law report"),
            (UnsupportedFamily::ForeignEcli, "A foreign ECLI"),
        ];
        for (family, name) in cases {
            assert_eq!(out_of_scope(family), name, "{family:?}");
        }
    }

    #[test]
    fn each_reason_of_the_parser_gives_its_own_offline_outcome() {
        let code = code_item(CodeRef::Missing, art("12"));
        let cases = [
            (
                UnresolvableWhy::Impossible(Flag::AnneeFuture),
                Outcome::Invalid { note: Note::Impossible { fact: "The year is in the future" } },
            ),
            (
                UnresolvableWhy::HorsPerimetre(UnsupportedFamily::Cedh),
                unresolvable_outcome(Note::OutOfScope { family: "ECHR law and case law" }),
            ),
            (
                UnresolvableWhy::SigleSansContexte(Sigle::Ce),
                ambiguous_outcome(Note::AmbiguousSigle { sigle: Sigle::Ce }),
            ),
            (
                UnresolvableWhy::SansCode,
                ambiguous_outcome(Note::MissingTarget { num: "12".into() }),
            ),
            (
                UnresolvableWhy::AnaphoreNonResolue,
                unresolvable_outcome(Note::MissingTarget { num: "12".into() }),
            ),
            (
                UnresolvableWhy::PublicationSeule,
                unresolvable_outcome(Note::NotSupported { what: "publication reference" }),
            ),
        ];
        for (why, expected) in cases {
            let label = format!("{why:?}");
            assert_eq!(unresolvable_why(&code, why).outcome, expected, "{label}");
        }
        // Le numéro d'article se lit aussi dans un texte, et reste vide ailleurs.
        let text_article = standalone(CitationRef::TextArticle {
            text: None,
            article: art("L. 761-1"),
            at_date: None,
        });
        assert_eq!(article_key(&text_article.value), "L761-1");
        assert_eq!(article_key(&nor_item().value), "");
        assert_eq!(
            unresolvable_why(&nor_item(), UnresolvableWhy::SansCode).outcome,
            ambiguous_outcome(Note::MissingTarget { num: String::new() })
        );
    }

    #[test]
    fn the_fond_of_a_decision_follows_its_court() {
        let caa = Court::Caa { seat: None, chamber: None };
        let ta = Court::Ta { seat: None, chamber: None };
        assert_eq!(fond_of(Some(&conseil_etat())), Fond::Cetat);
        assert_eq!(fond_of(Some(&caa)), Fond::Cetat);
        assert_eq!(fond_of(Some(&ta)), Fond::Cetat);
        assert_eq!(fond_of(Some(&Court::ConseilConstitutionnel)), Fond::Constit);
        assert_eq!(fond_of(Some(&cassation())), Fond::Juri);
        assert_eq!(fond_of(Some(&Court::CourAppel { seat: None, chamber: None })), Fond::Juri);
        assert_eq!(fond_of(Some(&Court::TribunalJudiciaire { seat: None })), Fond::Juri);
        assert_eq!(fond_of(Some(&Court::AutreJudiciaire { label: "CPH".to_owned() })), Fond::Juri);
        assert_eq!(fond_of(None), Fond::Juri);
    }

    #[test]
    fn a_missing_case_number_names_the_fond_of_the_court() {
        let date = Some(civil(2018, 3, 28));
        // L'ambiguïté `numero_manquant` l'emporte sur l'absence de juridiction : la note porte la
        // date et le fond, pas « no court ».
        let item = with_ambiguity(decision_item(None, vec![], date), Ambiguity::NumeroManquant);
        assert_eq!(
            offline(&item).unwrap().outcome,
            ambiguous_outcome(Note::NoNumber { fond: Fond::Juri, date })
        );
        // ... et même si un numéro est écrit.
        let item = with_ambiguity(
            decision_item(Some(conseil_etat()), vec![CaseNumber::CeRequete(1)], date),
            Ambiguity::NumeroManquant,
        );
        assert_eq!(
            offline(&item).unwrap().outcome,
            ambiguous_outcome(Note::NoNumber { fond: Fond::Cetat, date })
        );
        // Sans l'ambiguïté, une décision sans numéro est tranchée de même, avec le fond de sa cour.
        for (court, fond) in [
            (cassation(), Fond::Juri),
            (conseil_etat(), Fond::Cetat),
            (Court::ConseilConstitutionnel, Fond::Constit),
        ] {
            let item = decision_item(Some(court), vec![], date);
            assert_eq!(
                offline(&item).unwrap().outcome,
                ambiguous_outcome(Note::NoNumber { fond, date })
            );
        }
        // Avec un numéro, elle se cherche.
        assert!(offline(&decision_item(Some(cassation()), vec![pourvoi()], date)).is_none());
    }

    #[test]
    fn a_missing_court_or_agreement_is_decided_offline_for_any_family() {
        let no_court = ambiguous_outcome(Note::NoCourt);
        for ambiguity in [Ambiguity::JuridictionManquante, Ambiguity::JuridictionEtTypeManquants] {
            let item = with_ambiguity(
                decision_item(Some(cassation()), vec![pourvoi()], None),
                ambiguity.clone(),
            );
            assert_eq!(offline(&item).unwrap().outcome, no_court, "{ambiguity:?}");
        }
        // Sans ambiguïté, c'est l'absence de juridiction elle-même qui tranche.
        let item = decision_item(None, vec![pourvoi()], None);
        assert_eq!(offline(&item).unwrap().outcome, no_court);
        let item = decision_item(None, vec![], Some(civil(2018, 3, 28)));
        assert_eq!(offline(&item).unwrap().outcome, no_court);

        let no_agreement = ambiguous_outcome(Note::NoAgreement);
        for ambiguity in [Ambiguity::ConventionInconnue, Ambiguity::ConventionNonIdentifiee] {
            let item = with_ambiguity(convention_item(Some(1486), None), ambiguity.clone());
            assert_eq!(offline(&item).unwrap().outcome, no_agreement, "{ambiguity:?}");
        }
        assert_eq!(offline(&convention_item(None, None)).unwrap().outcome, no_agreement);
        assert_eq!(offline(&convention_item(None, Some(3))).unwrap().outcome, no_agreement);
    }

    #[test]
    fn amendments_and_numberless_texts_are_not_supported_offline() {
        let amendment = offline(&convention_item(Some(1486), Some(3))).unwrap();
        assert_eq!(
            amendment.outcome,
            unresolvable_outcome(Note::NotSupported { what: "amendment" })
        );
        assert!(offline(&convention_item(Some(1486), None)).is_none());

        let numberless = unresolvable_outcome(Note::NumberlessText);
        let loi = text_cite(TextNature::Loi, None, None);
        assert_eq!(
            offline(&standalone(CitationRef::Text(loi.clone()))).unwrap().outcome,
            numberless
        );
        let article = standalone(CitationRef::TextArticle {
            text: Some(loi),
            article: art("6"),
            at_date: None,
        });
        assert_eq!(offline(&article).unwrap().outcome, numberless);
        let numbered = text_cite(TextNature::Loi, Some((2016, 1321)), None);
        assert!(offline(&standalone(CitationRef::Text(numbered))).is_none());
    }

    #[test]
    fn a_preamble_paragraph_is_not_supported_offline_but_a_numbered_article_is_searched() {
        let preamble = unresolvable_outcome(Note::NotSupported { what: "preamble paragraph" });
        let item = code_item(CodeRef::Unknown("Code civil".to_owned()), preamble_article());
        assert_eq!(offline(&item).unwrap().outcome, preamble);
        let item = standalone(CitationRef::TextArticle {
            text: Some(text_cite(TextNature::Loi, Some((2016, 1321)), None)),
            article: preamble_article(),
            at_date: None,
        });
        assert_eq!(offline(&item).unwrap().outcome, preamble);
        let item = code_item(CodeRef::Unknown("Code civil".to_owned()), art("9"));
        assert!(offline(&item).is_none());
    }

    #[tokio::test]
    async fn what_offline_always_decides_is_not_supported_by_the_search() {
        let corpus = FakeCorpus::new();
        let codes = codes();
        let resolver = resolver(&corpus, &codes);
        let not_supported_here =
            unresolvable_outcome(Note::NotSupported { what: "this kind of citation" });
        let jorf = standalone(CitationRef::Jorf(lf_domain::citation::JorfCite {
            number: None,
            date: None,
            texte: None,
            page: None,
        }));
        let eu = standalone(CitationRef::Unsupported(UnsupportedCite {
            family: UnsupportedFamily::Ue,
            key: None,
        }));
        let no_text =
            standalone(CitationRef::TextArticle { text: None, article: art("6"), at_date: None });
        for item in [jorf, eu, no_text] {
            assert_eq!(resolver.search(&item, None).await.outcome, not_supported_here);
        }
        assert_eq!(corpus.calls(), 0);
    }

    // ----------------------------------------------------------------------------------------
    // Notes et statuts des issues
    // ----------------------------------------------------------------------------------------

    #[test]
    fn every_outcome_exposes_its_record_status_and_note() {
        let record = |id: &str| ResolvedRecord::of(DocumentId::parse(id).unwrap(), &article(None));
        let verified_since = Outcome::Verified {
            record: record("LEGIARTI000006419288"),
            confidence: Confidence::High,
            note: Some(Note::VersionSince(civil(2016, 10, 1))),
        };
        let verified_plain = Outcome::Verified {
            record: record("LEGIARTI000006419288"),
            confidence: Confidence::Low,
            note: None,
        };
        let mismatch = Outcome::Mismatch {
            record: record("LEGIARTI000006419288"),
            note: Note::Mismatch { field: Field::Date, cited: "a".into(), actual: "b".into() },
        };
        let invalid = Outcome::Invalid { note: Note::NoCourt };
        let candidates = ambiguous_outcome(Note::NoAgreement);
        let unresolvable = unresolvable_outcome(Note::CodeNotListed);
        let cases = [
            (&verified_since, CheckStatus::Verified, Some(Note::VersionSince(civil(2016, 10, 1)))),
            (&verified_plain, CheckStatus::Verified, None),
            (&mismatch, CheckStatus::Invalid, mismatch.note(Proof::Sandbox)),
            (&invalid, CheckStatus::Invalid, Some(Note::NoCourt)),
            (&candidates, CheckStatus::Ambiguous, Some(Note::NoAgreement)),
            (&unresolvable, CheckStatus::Unresolvable, Some(Note::CodeNotListed)),
        ];
        for (outcome, status, note) in cases {
            for proof in [Proof::Production, Proof::Sandbox, Proof::Snapshot] {
                assert_eq!(outcome.status(proof), status, "{outcome:?}");
                assert_eq!(outcome.note(proof), note, "{outcome:?}");
            }
        }
        assert_eq!(
            mismatch.note(Proof::Production),
            Some(Note::Mismatch { field: Field::Date, cited: "a".into(), actual: "b".into() })
        );
        assert!(verified_plain.record().is_some());
        assert!(mismatch.record().is_some());
        assert!(invalid.record().is_none());
        assert!(candidates.record().is_none());
        assert!(unresolvable.record().is_none());
        assert_eq!(candidates_of(candidates).unwrap().1, Note::NoAgreement);
        assert!(candidates_of(invalid).is_none());
    }

    #[test]
    fn an_exhausted_time_budget_is_unresolvable_with_its_reason() {
        let late = Resolution::out_of_time();
        assert_eq!(
            late.outcome,
            unresolvable_outcome(Note::NotChecked { reason: NotCheckedReason::TimeBudget })
        );
        assert_eq!(late.official, None);
    }

    // ----------------------------------------------------------------------------------------
    // Formes du numéro et prédicats de titre
    // ----------------------------------------------------------------------------------------

    /// Ce que `number_forms` rend pour ces formes ; `None` quand il n'y en a aucune.
    fn forms(
        fond: Fond,
        kind: NumberKind,
        forms: &[&str],
    ) -> Option<(Fond, NumberKind, Vec<String>)> {
        let owned: Vec<String> = forms.iter().map(|form| (*form).to_owned()).collect();
        (!owned.is_empty()).then_some((fond, kind, owned))
    }

    #[test]
    fn case_numbers_are_tried_in_the_forms_of_their_court() {
        let unknown = CaseNumber::Unknown("X 1".to_owned());
        let portalis = CaseNumber::Portalis("P-1".to_owned());
        let rg = CaseNumber::Rg("24/15215".parse().unwrap());
        let ce = CaseNumber::CeRequete(506_507);
        let caa = CaseNumber::Caa("24MA02429".parse().unwrap());
        let ta = CaseNumber::Ta("2005064".parse().unwrap());

        // Cour de cassation : le pourvoi avec et sans le point, ou le numéro de forme inconnue.
        assert_eq!(
            number_forms(&cassation(), &[pourvoi()]),
            forms(Fond::Juri, NumberKind::Case, &["24-13.470", "24-13470"])
        );
        assert_eq!(
            number_forms(&cassation(), std::slice::from_ref(&unknown)),
            forms(Fond::Juri, NumberKind::Case, &["X 1"])
        );
        assert_eq!(number_forms(&cassation(), &[ce.clone(), rg.clone()]), None);
        // Juridictions du fond : RG, Portalis ou numéro de forme inconnue.
        let lower = [
            Court::CourAppel { seat: None, chamber: None },
            Court::TribunalJudiciaire { seat: None },
            Court::AutreJudiciaire { label: "CPH".to_owned() },
        ];
        let leading_zero = CaseNumber::Rg("10/01944".parse().unwrap());
        for court in &lower {
            assert_eq!(
                number_forms(court, std::slice::from_ref(&rg)),
                forms(Fond::Juri, NumberKind::Case, &["24/15215"]),
                "{court:?}"
            );
            assert_eq!(
                number_forms(court, std::slice::from_ref(&leading_zero)),
                forms(Fond::Juri, NumberKind::Case, &["10/01944", "10/1944"]),
                "{court:?}"
            );
            assert_eq!(
                number_forms(court, std::slice::from_ref(&portalis)),
                forms(Fond::Juri, NumberKind::Case, &["P-1"]),
                "{court:?}"
            );
            assert_eq!(
                number_forms(court, std::slice::from_ref(&unknown)),
                forms(Fond::Juri, NumberKind::Case, &["X 1"]),
                "{court:?}"
            );
            assert_eq!(number_forms(court, &[pourvoi(), ce.clone()]), None, "{court:?}");
        }
        // Conseil d'État, CAA et TA interrogent le fond CETAT par numéro de décision.
        assert_eq!(
            number_forms(&conseil_etat(), std::slice::from_ref(&ce)),
            forms(Fond::Cetat, NumberKind::Decision, &["506507"])
        );
        assert_eq!(
            number_forms(&conseil_etat(), std::slice::from_ref(&unknown)),
            forms(Fond::Cetat, NumberKind::Decision, &["X 1"])
        );
        assert_eq!(number_forms(&conseil_etat(), &[pourvoi(), rg.clone()]), None);
        let caa_court = Court::Caa { seat: None, chamber: None };
        assert_eq!(
            number_forms(&caa_court, std::slice::from_ref(&caa)),
            forms(Fond::Cetat, NumberKind::Decision, &["24MA02429"])
        );
        assert_eq!(number_forms(&caa_court, &[unknown.clone(), ce.clone()]), None);
        let ta_court = Court::Ta { seat: None, chamber: None };
        assert_eq!(
            number_forms(&ta_court, std::slice::from_ref(&ta)),
            forms(Fond::Cetat, NumberKind::Decision, &["2005064"])
        );
        assert_eq!(number_forms(&ta_court, &[unknown, caa]), None);
        // Sans numéro, aucune juridiction n'a de forme à chercher.
        for court in lower.iter().chain([&cassation(), &conseil_etat(), &caa_court, &ta_court]) {
            assert_eq!(number_forms(court, &[]), None, "{court:?}");
        }
    }

    #[test]
    fn a_constitutional_number_adds_the_form_without_the_joined_numbers_only_when_different() {
        let cc = |text: &str| CaseNumber::Cc(text.parse().unwrap());
        let court = Court::ConseilConstitutionnel;
        // Numéro simple : une seule forme (une forme en double serait cherchée deux fois).
        assert_eq!(
            number_forms(&court, &[cc("2025-1173 QPC")]),
            forms(Fond::Constit, NumberKind::Decision, &["2025-1173"])
        );
        // Numéros joints ou rectification : la forme complète, puis l'année et le premier numéro.
        assert_eq!(
            number_forms(&court, &[cc("2010-14/22 QPC")]),
            forms(Fond::Constit, NumberKind::Decision, &["2010-14/22", "2010-14"])
        );
        assert_eq!(
            number_forms(&court, &[cc("2015-491R DC")]),
            forms(Fond::Constit, NumberKind::Decision, &["2015-491R", "2015-491"])
        );
        assert_eq!(number_forms(&court, &[pourvoi()]), None);
        assert_eq!(number_forms(&court, &[]), None);
    }

    /// L2-16 (decisions-11) : de 1959 à 1999, `NUM_DEC` s'écrit `71-44` ; la forme `1971-44`
    /// n'existe pas chez Légifrance (relevé C2) et n'est plus cherchée.
    #[test]
    fn a_constitutional_number_of_1959_1999_has_only_the_two_digit_forms() {
        let cc = |text: &str| CaseNumber::Cc(text.parse().unwrap());
        let court = Court::ConseilConstitutionnel;
        for (cited, expected) in [
            ("71-44 DC", &["71-44"][..]),
            ("1971-44 DC", &["71-44"]),
            ("94-343/344 DC", &["94-343/344", "94-343"]),
            // Jumeaux : hors de 1959-1999, la forme à quatre chiffres reste la seule écrite.
            ("2000-427 DC", &["2000-427"]),
        ] {
            assert_eq!(
                number_forms(&court, &[cc(cited)]),
                forms(Fond::Constit, NumberKind::Decision, expected),
                "{cited}"
            );
        }
    }

    #[test]
    fn titles_are_told_apart_by_the_court_they_name() {
        let conseil = "Conseil d'État, 5ème - 6ème chambres réunies";
        let appeal = "Cour administrative d'appel de Marseille";
        let tribunal = "Tribunal administratif de Nîmes";
        assert!(is_conseil_etat(conseil));
        assert!(!is_conseil_etat(appeal));
        assert!(!is_conseil_etat(tribunal));
        assert!(!is_conseil_etat("Avis du Conseil d'État"));
        assert!(is_caa(appeal));
        assert!(!is_caa(conseil));
        assert!(!is_caa(tribunal));
        assert!(is_ta(tribunal));
        assert!(!is_ta(conseil));
        assert!(!is_ta(appeal));
        // Les titres amont réels des trois familles (U04) : « CAA de X », forme longue en capitales,
        // forme longue en casse de phrase.
        for real in [
            "CAA de MARSEILLE, 5ème chambre, 02/10/2026, 25MA02308, Inédit au recueil Lebon",
            "CAA de LYON, 2ème chambre, 18/12/2025, 24LY00227, Inédit au recueil Lebon",
            "CAA de MARSEILLE, 1ère chambre - formation à 3, 07/06/2018, 16MA02962, Inédit au recueil Lebon",
            "COUR ADMINISTRATIVE D'APPEL DE LYON, Formation plenière, 16/06/2010, 08LY00247",
            "Cour administrative d'appel de Paris, 3e chambre, du 4 juin 1996, 94PA01899, publié au recueil Lebon",
        ] {
            assert!(is_caa(real), "{real}");
            assert!(!is_conseil_etat(real), "{real}");
            assert!(!is_ta(real), "{real}");
        }
        for other in [
            "Conseil d'État, 2ème - 7ème chambres réunies, 29/05/2026, 506507",
            "Conseil d'Etat, Assemblée, du 20 octobre 1989, 108243",
            "Tribunal administratif de Lyon, du 25 octobre 1989, 12345",
            "CAAX de Lyon",
            "",
        ] {
            assert!(!is_caa(other), "{other}");
        }
    }

    // ----------------------------------------------------------------------------------------
    // Cours administratives d'appel (U04)
    // ----------------------------------------------------------------------------------------

    /// Les neuf sièges et le code de leurs numéros de requête.
    const CAA_SEATS: [(&str, &str); 9] = [
        ("Paris", "PA"),
        ("Versailles", "VE"),
        ("Marseille", "MA"),
        ("Lyon", "LY"),
        ("Bordeaux", "BX"),
        ("Nantes", "NT"),
        ("Nancy", "NC"),
        ("Douai", "DA"),
        ("Toulouse", "TL"),
    ];

    const MARSEILLE_ID: &str = "CETATEXT000054955709";

    /// Les trois familles de titres amont d'une CAA : « CAA de X, … » (vers 2014 à ce jour),
    /// « COURS ADMINISTRATIVE D'APPEL DE X, … » (2010-2014) et « Cour administrative d'appel de X,
    /// … » (jusqu'à 2009). Titres faits à la main d'après les relevés de production.
    fn caa_titles(seat: &str, code: &str) -> [String; 3] {
        [
            format!(
                "CAA de {}, 5ème chambre, 02/10/2026, 25{code}02308, Inédit au recueil Lebon",
                seat.to_uppercase()
            ),
            format!(
                "COUR ADMINISTRATIVE D'APPEL DE {}, Formation plenière, 16/06/2010, 08{code}00247",
                seat.to_uppercase()
            ),
            format!(
                "Cour administrative d'appel de {seat}, 3e chambre, du 4 juin 1996, 94{code}01899, publié au recueil Lebon"
            ),
        ]
    }

    /// Décision consultée d'une CAA : `juridiction` comme l'amont la donne (`CAA de MARSEILLE`).
    fn caa_decision(id: &str, date: CivilDate, juridiction: Option<&str>) -> Decision {
        Decision { juridiction: juridiction.map(str::to_owned), ..decision(id, date, None) }
    }

    /// Une CAA trouvée sous `title`, consultée à `date` ; la citation `text` est résolue.
    async fn resolve_caa(
        text: &str,
        title: &str,
        date: CivilDate,
        juridiction: Option<&str>,
    ) -> (Resolution, FakeCorpus) {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![titled(Fond::Cetat, MARSEILLE_ID, title)]));
        corpus.push_get_decision(Ok(caa_decision(MARSEILLE_ID, date, juridiction)));
        let resolution = resolve(&corpus, text).await;
        (resolution, corpus)
    }

    #[test]
    fn every_caa_seat_and_title_family_passes_the_court_filter() {
        for (seat, code) in CAA_SEATS {
            for title in caa_titles(seat, code) {
                assert!(is_caa(&title), "{title}");
                assert!(!is_conseil_etat(&title), "{title}");
                assert!(!is_ta(&title), "{title}");
            }
        }
    }

    /// Les 35 titres de CAA du relevé `search-CETAT-100.json` (sandbox, 2026-10-28), recopiés à la
    /// main : une seule famille (`CAA de X, …`) y figure.
    const RECORDED_CAA_TITLES: [&str; 6] = [
        "CAA de MARSEILLE, 4ème chambre, 09/06/2026, 24MA02429",
        "CAA de NANCY, 3ème chambre, 22/05/2025, 22NC02259",
        "CAA de NANCY, 3ème chambre, 05/02/2026, 24NC00220",
        "CAA de PARIS, 7ème chambre, 16/06/2025, 23PA01023",
        "CAA de LYON, 2ème chambre, 18/12/2025, 24LY00227, Inédit au recueil Lebon",
        "CAA de MARSEILLE, 1ère chambre - formation à 3, 07/06/2018, 16MA02962, Inédit au recueil Lebon",
    ];

    #[test]
    fn every_real_caa_title_of_the_recorded_search_passes_the_court_filter() {
        for title in RECORDED_CAA_TITLES {
            assert!(is_caa(title), "{title}");
            assert!(!is_conseil_etat(title) && !is_ta(title), "{title}");
        }
    }

    #[tokio::test]
    async fn a_caa_cited_with_a_modern_title_is_resolved_and_verified() {
        let title =
            "CAA de MARSEILLE, 5ème chambre, 02/10/2026, 25MA02308, Inédit au recueil Lebon";
        let (resolution, corpus) = resolve_caa(
            "CAA Marseille, 2 octobre 2026, n° 25MA02308",
            title,
            civil(2026, 10, 2),
            Some("CAA de MARSEILLE"),
        )
        .await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(note(&resolution), "");
        let seen = corpus.seen_requests();
        assert_eq!(
            seen.iter().map(PortRequest::method).collect::<Vec<_>>(),
            ["find_by_number", "get_decision"]
        );
        assert_eq!(seen[0], find_request(Fond::Cetat, NumberKind::Decision, "25MA02308"));
    }

    #[tokio::test]
    async fn a_caa_cited_with_a_wrong_date_is_a_date_mismatch_not_an_absence() {
        let title =
            "CAA de MARSEILLE, 5ème chambre, 02/10/2026, 25MA02308, Inédit au recueil Lebon";
        let (resolution, _) = resolve_caa(
            "CAA Marseille, 3 octobre 2026, n° 25MA02308",
            title,
            civil(2026, 10, 2),
            Some("CAA de MARSEILLE"),
        )
        .await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited date 2026-10-03 differs from the official record (2026-10-02)."
        );
    }

    #[tokio::test]
    async fn a_caa_citation_resolves_in_each_form_against_each_title_family() {
        for (seat, code) in CAA_SEATS {
            for title in caa_titles(seat, code) {
                for text in [
                    format!("CAA {seat}, 2 octobre 2026, n° 25{code}02308"),
                    format!("CAA de {seat}, 2 octobre 2026, n° 25{code}02308"),
                    format!(
                        "Cour administrative d'appel de {seat}, 2 octobre 2026, n° 25{code}02308"
                    ),
                ] {
                    let (resolution, corpus) = resolve_caa(
                        &text,
                        &title,
                        civil(2026, 10, 2),
                        Some(&format!("CAA de {}", seat.to_uppercase())),
                    )
                    .await;
                    assert_eq!(status(&resolution), CheckStatus::Verified, "{text} / {title}");
                    assert_eq!(corpus.calls_of("get_decision"), 1, "{text} / {title}");
                }
            }
        }
    }

    #[tokio::test]
    async fn a_modern_caa_hit_the_corpus_cannot_consult_keeps_the_selection_note() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![titled(
            Fond::Cetat,
            MARSEILLE_ID,
            "CAA de MARSEILLE, 5ème chambre, 02/10/2026, 25MA02308, Inédit au recueil Lebon",
        )]));
        corpus.push_get_decision(Err(CorpusError::NotFound { what: "décision".to_owned() }));
        let resolution = resolve(&corpus, "CAA Marseille, 2 octobre 2026, n° 25MA02308").await;
        assert_eq!(resolution.outcome, unresolvable_outcome(Note::OutOfCoverage { court: "CAA" }));
        assert_eq!(corpus.calls_of("get_decision"), 1);
    }

    #[tokio::test]
    async fn a_caa_cited_with_another_seat_is_a_seat_mismatch() {
        let title =
            "CAA de MARSEILLE, 5ème chambre, 02/10/2026, 25MA02308, Inédit au recueil Lebon";
        let (resolution, _) = resolve_caa(
            "CAA Lyon, 2 octobre 2026, n° 25MA02308",
            title,
            civil(2026, 10, 2),
            Some("CAA de MARSEILLE"),
        )
        .await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited seat Lyon differs from the official record (Marseille)."
        );
        // Date et siège faux : les deux écarts, ensemble.
        let (resolution, _) = resolve_caa(
            "CAA Lyon, 3 octobre 2026, n° 25MA02308",
            title,
            civil(2026, 10, 2),
            Some("CAA de MARSEILLE"),
        )
        .await;
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::Mismatches(vec![
                (Field::Date, "2026-10-03".to_owned(), "2026-10-02".to_owned()),
                (Field::Seat, "Lyon".to_owned(), "Marseille".to_owned()),
            ]))
        );
        // Ancien titre : « CAA Lyon … 94PA01899 » était `high` sur la décision de Paris en 1.1.0.
        let old = "Cour administrative d'appel de Paris, 3e chambre, du 4 juin 1996, 94PA01899, publié au recueil Lebon";
        let (resolution, _) =
            resolve_caa("CAA Lyon, 4 juin 1996, n° 94PA01899", old, civil(1996, 6, 4), None).await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(note(&resolution), "Cited seat Lyon differs from the official record (Paris).");
    }

    #[tokio::test]
    async fn a_caa_seat_is_compared_in_every_official_court_spelling() {
        // Le siège officiel se lit dans `juridiction`, à défaut dans le début du titre.
        for juridiction in [
            Some("CAA de MARSEILLE"),
            Some("Cour administrative d'appel de Marseille"),
            Some("COUR ADMINISTRATIVE D'APPEL DE MARSEILLE"),
            Some("cour administrative d'appel de marseille, 5ème chambre"),
            // Aucun siège dans la juridiction : le début du titre le nomme.
            Some("Cour administrative d'appel, 5ème chambre"),
            None,
        ] {
            // Titre d'ancienne famille : le défaut de siège est seul en cause dans ce test.
            let title = "Cour administrative d'appel de Marseille, 5ème chambre, du 2 octobre 2026, 25MA02308";
            let (resolution, _) = resolve_caa(
                "CAA Lyon, 2 octobre 2026, n° 25MA02308",
                title,
                civil(2026, 10, 2),
                juridiction,
            )
            .await;
            assert_eq!(status(&resolution), CheckStatus::Invalid, "{juridiction:?}");
            assert_eq!(
                note(&resolution),
                "Cited seat Lyon differs from the official record (Marseille).",
                "{juridiction:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_caa_seat_is_read_from_the_title_of_the_consulted_record() {
        // Le numéro cité (`25PA` : Paris) et la juridiction (absente) ne disent rien du siège
        // officiel : seul le titre de la fiche consultée nomme Marseille, avec ou sans virgule.
        let hit_title = "Cour administrative d'appel, 5ème chambre, du 2 octobre 2026, 25PA02308";
        for title in ["Cour administrative d'appel de Marseille, 5ème chambre", "CAA de Marseille"]
        {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![titled(Fond::Cetat, MARSEILLE_ID, hit_title)]));
            corpus.push_get_decision(Ok(Decision {
                title: Some(title.to_owned()),
                ..caa_decision(MARSEILLE_ID, civil(2026, 10, 2), None)
            }));
            let resolution = resolve(&corpus, "CAA Lyon, 2 octobre 2026, n° 25PA02308").await;
            assert_eq!(status(&resolution), CheckStatus::Invalid);
            assert_eq!(
                note(&resolution),
                "Cited seat Lyon differs from the official record (Marseille)."
            );
        }
    }

    #[tokio::test]
    async fn the_seat_of_the_cited_number_is_the_one_of_its_first_caa_number() {
        // Un numéro étranger à une CAA devant le numéro de CAA (état construit : l'analyseur ne
        // le produit pas) ne change ni la recherche ni le siège lu dans le numéro.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![titled(
            Fond::Cetat,
            MARSEILLE_ID,
            "Cour administrative d'appel, 5ème chambre, du 2 octobre 2026, 25PA02308",
        )]));
        corpus.push_get_decision(Ok(caa_decision(MARSEILLE_ID, civil(2026, 10, 2), None)));
        let item = decision_item(
            Some(Court::Caa { seat: CaaSeat::parse_folded("lyon"), chamber: None }),
            vec![CaseNumber::CeRequete(123_456), CaseNumber::Caa("25PA02308".parse().unwrap())],
            Some(civil(2026, 10, 2)),
        );
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(note(&resolution), "Cited seat Lyon differs from the official record (Paris).");
    }

    #[tokio::test]
    async fn a_caa_cited_with_a_seatless_official_title_stays_high() {
        // Ni la juridiction ni le titre ne nomment de siège : le code du numéro (`94PA` : Paris)
        // est la seule source, et il s'accorde avec le siège cité.
        let seatless = "Cour administrative d'appel, 5ème chambre, du 4 juin 1996, 94PA01899";
        let (resolution, _) =
            resolve_caa("CAA Paris, 4 juin 1996, n° 94PA01899", seatless, civil(1996, 6, 4), None)
                .await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(note(&resolution), "");
    }

    #[tokio::test]
    async fn a_cited_seat_that_the_record_names_or_does_not_name_never_raises_a_seat_gap() {
        // Neuf sièges, six formes de juridiction : le siège cité est celui du numéro, donc jamais
        // d'écart, qu'il soit nommé, absent ou nommé en forme longue.
        for (seat, code) in CAA_SEATS {
            let upper = seat.to_uppercase();
            let named = [
                Some(format!("CAA de {upper}")),
                Some(format!("Cour administrative d'appel de {seat}")),
                Some(format!("COUR ADMINISTRATIVE D'APPEL DE {upper}")),
                Some("Cour administrative d'appel".to_owned()),
                Some(String::new()),
                None,
            ];
            for juridiction in named {
                let text = format!("CAA {seat}, 2 octobre 2026, n° 25{code}02308");
                // Titre d'ancienne famille : reconnu par la 1.1.0, donc le garde est vert avant.
                let title = format!(
                    "Cour administrative d'appel de {seat}, 5ème chambre, du 2 octobre 2026, 25{code}02308"
                );
                let (resolution, _) =
                    resolve_caa(&text, &title, civil(2026, 10, 2), juridiction.as_deref()).await;
                assert_eq!(status(&resolution), CheckStatus::Verified, "{text} / {juridiction:?}");
                assert_eq!(note(&resolution), "", "{text} / {juridiction:?}");
            }
        }
    }

    #[tokio::test]
    async fn a_caa_seat_falls_back_to_the_code_of_the_cited_number() {
        // Ni la juridiction ni le titre ne nomment de siège : seul le code du numéro (`94PA` :
        // Paris) peut le dire, et un siège cité différent est un écart.
        let seatless = "Cour administrative d'appel, 5ème chambre, du 4 juin 1996, 94PA01899";
        let (resolution, _) =
            resolve_caa("CAA Lyon, 4 juin 1996, n° 94PA01899", seatless, civil(1996, 6, 4), None)
                .await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(note(&resolution), "Cited seat Lyon differs from the official record (Paris).");
    }

    #[tokio::test]
    async fn a_record_that_names_two_seats_never_raises_a_seat_gap() {
        // Une source qui nomme plusieurs sièges ne tranche pas : aucune comparaison.
        let old = "Cour administrative d'appel de Paris, 3e chambre, du 4 juin 1996, 94PA01899";
        for juridiction in
            ["CAA de PARIS et de LYON", "Cour administrative d'appel de Lyon ou de Paris"]
        {
            let (resolution, _) = resolve_caa(
                "CAA Lyon, 4 juin 1996, n° 94PA01899",
                old,
                civil(1996, 6, 4),
                Some(juridiction),
            )
            .await;
            assert_eq!(status(&resolution), CheckStatus::Verified, "{juridiction}");
            assert_eq!(note(&resolution), "", "{juridiction}");
        }
    }

    #[tokio::test]
    async fn old_title_witnesses_keep_their_confidence() {
        let old = "Cour administrative d'appel de Paris, 3e chambre, du 4 juin 1996, 94PA01899, publié au recueil Lebon";
        let (resolution, _) =
            resolve_caa("CAA Paris, 4 juin 1996, n° 94PA01899", old, civil(1996, 6, 4), None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        let (resolution, _) =
            resolve_caa("CAA Paris, 5 juin 1996, n° 94PA01899", old, civil(1996, 6, 4), None).await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited date 1996-06-05 differs from the official record (1996-06-04)."
        );
    }

    #[tokio::test]
    async fn a_conseil_d_etat_hit_that_cites_a_caa_number_is_never_consulted() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![
            titled(
                Fond::Cetat,
                "CETATEXT000051655317",
                "Conseil d'État, 2ème - 7ème chambres réunies, 29/05/2026, 506507",
            ),
            titled(
                Fond::Cetat,
                "CETATEXT000051655318",
                "Tribunal administratif de Lyon, du 25 octobre 1989, 22NC02259",
            ),
            titled(Fond::Cetat, "CETATEXT000051655319", "CAAX de Lyon, 22NC02259"),
        ]));
        let resolution = resolve(&corpus, "CAA Nancy, 22 mai 2025, n° 22NC02259").await;
        assert_eq!(resolution.outcome, unresolvable_outcome(Note::OutOfCoverage { court: "CAA" }));
        assert_eq!(corpus.calls_of("get_decision"), 0);
    }

    #[tokio::test]
    async fn a_caa_hit_the_corpus_cannot_consult_keeps_the_selection_note() {
        let old = "Cour administrative d'appel de Paris, 3e chambre, du 4 juin 1996, 94PA01899, publié au recueil Lebon";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![titled(Fond::Cetat, MARSEILLE_ID, old)]));
        corpus.push_get_decision(Err(CorpusError::NotFound { what: "décision".to_owned() }));
        let resolution = resolve(&corpus, "CAA Paris, 4 juin 1996, n° 94PA01899").await;
        assert_eq!(resolution.outcome, unresolvable_outcome(Note::OutOfCoverage { court: "CAA" }));
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![titled(Fond::Cetat, MARSEILLE_ID, old)]));
        corpus.push_get_decision(Err(CorpusError::Timeout));
        let resolution = resolve(&corpus, "CAA Paris, 4 juin 1996, n° 94PA01899").await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(resolution.outcome, Outcome::Failed(CorpusError::Timeout));
    }

    #[tokio::test]
    async fn a_joint_numbers_caa_is_a_known_limit_not_a_false_selection_claim() {
        // Garantie 14, n° 3 : `NUM_DEC` exacte ne porte que le premier numéro d'une décision
        // jointe d'avant 2020 ; cité seul, le second numéro ne trouve rien. Limite 1.1.0 figée :
        // la note dit que l'absence ne prouve rien, elle ne prétend pas que la décision n'existe pas.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve(&corpus, "CAA Paris, 4 juin 2019, n° 12PA03901").await;
        assert_eq!(resolution.outcome, unresolvable_outcome(Note::OutOfCoverage { court: "CAA" }));
        let text = note(&resolution);
        assert!(text.contains("absence is not proof"), "{text}");
        assert!(!text.contains("not found") && !text.contains("not published"), "{text}");
        assert_eq!(corpus.calls_of("get_decision"), 0);
    }

    // ----------------------------------------------------------------------------------------
    // Recherche d'une décision
    // ----------------------------------------------------------------------------------------

    #[tokio::test]
    async fn each_court_searches_its_fond_and_names_what_could_not_be_confirmed() {
        let caa = Court::Caa { seat: None, chamber: None };
        let ta = Court::Ta { seat: None, chamber: None };
        let rg = || CaseNumber::Rg("24/15215".parse().unwrap());
        let cases = [
            (
                cassation(),
                pourvoi(),
                Note::CouldNotConfirm { index: "JURI" },
                find_request(Fond::Juri, NumberKind::Case, "24-13.470"),
            ),
            (
                Court::CourAppel { seat: None, chamber: None },
                rg(),
                Note::OutOfCoverage { court: "Cour d'appel" },
                find_request(Fond::Juri, NumberKind::Case, "24/15215"),
            ),
            (
                Court::TribunalJudiciaire { seat: None },
                rg(),
                Note::OutOfCoverage { court: "tribunal judiciaire" },
                find_request(Fond::Juri, NumberKind::Case, "24/15215"),
            ),
            (
                Court::AutreJudiciaire { label: "CPH".to_owned() },
                rg(),
                Note::OutOfCoverage { court: "lower court" },
                find_request(Fond::Juri, NumberKind::Case, "24/15215"),
            ),
            (
                conseil_etat(),
                CaseNumber::CeRequete(506_507),
                Note::CouldNotConfirm { index: "CETAT" },
                find_request(Fond::Cetat, NumberKind::Decision, "506507"),
            ),
            (
                caa,
                CaseNumber::Caa("24MA02429".parse().unwrap()),
                Note::OutOfCoverage { court: "CAA" },
                find_request(Fond::Cetat, NumberKind::Decision, "24MA02429"),
            ),
            (
                ta,
                CaseNumber::Ta("2005064".parse().unwrap()),
                Note::OutOfCoverage { court: "TA" },
                find_request(Fond::Cetat, NumberKind::Decision, "2005064"),
            ),
            (
                Court::ConseilConstitutionnel,
                CaseNumber::Cc("2025-1173 QPC".parse().unwrap()),
                Note::CouldNotConfirm { index: "CONSTIT" },
                find_request(Fond::Constit, NumberKind::Decision, "2025-1173"),
            ),
        ];
        for (court, number, absent, first_request) in cases {
            let label = format!("{court:?}");
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            corpus.push_find_by_number(Ok(vec![]));
            // Le Conseil d'État tente en plus une recherche plein texte (U11) : page vide.
            corpus.push_search(Ok(SearchPage::new(
                Fond::Cetat,
                "506507",
                None,
                None,
                vec![],
                0,
                PaginationMode::Defaut,
            )));
            let item = decision_item(Some(court), vec![number], None);
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(resolution.outcome, unresolvable_outcome(absent), "{label}");
            assert_eq!(corpus.seen_requests()[0], first_request, "{label}");
        }
    }

    #[tokio::test]
    async fn a_number_of_another_family_than_the_court_is_a_missing_number() {
        let corpus = FakeCorpus::new();
        let date = Some(civil(2025, 6, 4));
        let item = decision_item(Some(conseil_etat()), vec![pourvoi()], date);
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(
            resolution.outcome,
            ambiguous_outcome(Note::NoNumber { fond: Fond::Cetat, date })
        );
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn the_decision_search_refuses_what_offline_would_have_decided() {
        let corpus = FakeCorpus::new();
        let codes = codes();
        let resolver = resolver(&corpus, &codes);
        let cite = decision_cite(None, vec![pourvoi()], None);
        assert_eq!(resolver.decision(&cite).await.outcome, ambiguous_outcome(Note::NoCourt));
        assert_eq!(corpus.calls(), 0);
    }

    fn lookup_spec(forms: &[&str]) -> Lookup {
        Lookup {
            fond: Fond::Juri,
            kind: NumberKind::Case,
            forms: forms.iter().map(|form| (*form).to_owned()).collect(),
            title_filter: None,
            date: None,
            cc_type: None,
            chamber: None,
            seat: None,
            joined_fallback: None,
            absent: Note::CouldNotConfirm { index: "JURI" },
        }
    }

    #[tokio::test]
    async fn the_next_form_is_tried_only_when_the_previous_one_found_nothing() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, "JURITEXT000051743650")]));
        corpus.push_get_decision(Ok(decision("JURITEXT000051743650", civil(2025, 6, 4), None)));
        let codes = codes();
        let resolution = resolver(&corpus, &codes).lookup(lookup_spec(&["a", "b"])).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            corpus.seen_requests().iter().map(PortRequest::method).collect::<Vec<_>>(),
            ["find_by_number", "get_decision"]
        );
    }

    #[tokio::test]
    async fn every_hit_up_to_the_limit_is_consulted_and_one_more_is_not() {
        let ids: Vec<String> = (1..=CONSULT_LIMIT).map(|n| format!("JURITEXT{n:012}")).collect();
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(ids.iter().map(|id| hit(Fond::Juri, id)).collect()));
        for id in &ids {
            corpus.push_get_decision(Ok(decision(id, civil(2025, 6, 4), None)));
        }
        let codes = codes();
        let resolution = resolver(&corpus, &codes).lookup(lookup_spec(&["a"])).await;
        assert_eq!(corpus.calls_of("get_decision"), CONSULT_LIMIT);
        let (items, note) = candidates_of(resolution.outcome).expect("des candidats");
        assert_eq!(items.len(), MAX_CANDIDATES);
        assert_eq!(note, Note::Candidates { n: CONSULT_LIMIT });
    }

    #[tokio::test]
    async fn a_title_filter_drops_the_hits_of_other_courts_but_keeps_untitled_ones() {
        let spec = |filter| Lookup {
            fond: Fond::Cetat,
            kind: NumberKind::Decision,
            title_filter: Some(filter),
            absent: Note::CouldNotConfirm { index: "CETAT" },
            ..lookup_spec(&["506507"])
        };
        let tribunal =
            titled(Fond::Cetat, "CETATEXT000051655317", "Tribunal administratif de Paris");
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![tribunal.clone()]));
        let codes = codes();
        let resolution = resolver(&corpus, &codes).lookup(spec(is_conseil_etat)).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" })
        );
        assert_eq!(corpus.calls_of("get_decision"), 0);

        let untitled = hit(Fond::Cetat, "CETATEXT000051655318");
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![tribunal, untitled]));
        corpus.push_get_decision(Ok(decision("CETATEXT000051655318", civil(2026, 5, 29), None)));
        let resolution = resolver(&corpus, &codes).lookup(spec(is_conseil_etat)).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            resolution.outcome.record().map(|record| record.id.as_str().to_owned()).as_deref(),
            Some("CETATEXT000051655318")
        );
    }

    #[tokio::test]
    async fn a_hit_that_is_not_a_decision_is_skipped_and_a_failure_is_reported() {
        let mut stray = hit(Fond::Juri, "JURITEXT000051743650");
        stray.id = DocumentId::parse("LEGITEXT000033202746").unwrap();
        let codes = codes();

        let corpus = FakeCorpus::new();
        corpus
            .push_find_by_number(Ok(vec![stray.clone(), hit(Fond::Juri, "JURITEXT000051743651")]));
        corpus.push_get_decision(Ok(decision("JURITEXT000051743651", civil(2025, 6, 4), None)));
        let resolution = resolver(&corpus, &codes).lookup(lookup_spec(&["a"])).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(corpus.calls_of("get_decision"), 1);

        // Aucun hit consultable : introuvable, sans appel.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![stray]));
        let resolution = resolver(&corpus, &codes).lookup(lookup_spec(&["a"])).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "JURI" })
        );
        assert_eq!(corpus.calls_of("get_decision"), 0);

        // Une décision introuvable à la lecture ne compte pas ; une autre erreur est rendue.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, "JURITEXT000051743650")]));
        corpus.push_get_decision(Err(not_found()));
        let resolution = resolver(&corpus, &codes).lookup(lookup_spec(&["a"])).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "JURI" })
        );
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, "JURITEXT000051743650")]));
        corpus.push_get_decision(Err(upstream()));
        let resolution = resolver(&corpus, &codes).lookup(lookup_spec(&["a"])).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Err(upstream()));
        let resolution = resolver(&corpus, &codes).lookup(lookup_spec(&["a", "b"])).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
        assert_eq!(corpus.calls(), 1);
    }

    #[tokio::test]
    async fn a_number_the_api_cannot_take_is_an_invalid_request_without_a_call() {
        let corpus = FakeCorpus::new();
        let codes = codes();
        let resolver = resolver(&corpus, &codes);
        let invalid = |detail: &str| {
            Err(CorpusError::InvalidRequest { status: None, detail: detail.to_owned() })
        };
        let too_long = "9".repeat(NUMBER_VALUE_MAX_CHARS + 1);
        assert_eq!(
            resolver.by_number(Fond::Juri, NumberKind::Case, &too_long).await,
            invalid("number value")
        );
        assert_eq!(
            resolver.by_number(Fond::Juri, NumberKind::Case, "").await,
            invalid("number value")
        );
        assert_eq!(
            resolver.by_number(Fond::Juri, NumberKind::Case, "é").await,
            invalid("number value")
        );
        // Un fond qui n'a pas cette nature de numéro.
        assert_eq!(
            resolver.by_number(Fond::Juri, NumberKind::Nor, "ECFI1524250L").await,
            invalid("number query")
        );
        assert_eq!(corpus.calls(), 0);
        // La limite elle-même passe.
        let at_limit = "9".repeat(NUMBER_VALUE_MAX_CHARS);
        corpus.push_find_by_number(Ok(vec![]));
        assert_eq!(resolver.by_number(Fond::Juri, NumberKind::Case, &at_limit).await, Ok(vec![]));

        // Par la citation : un numéro de forme inconnue trop long n'atteint pas l'API.
        let corpus = FakeCorpus::new();
        let item = decision_item(Some(cassation()), vec![CaseNumber::Unknown(too_long)], None);
        let resolution = resolve_with(&corpus, &codes, &item, None).await;
        assert_eq!(
            resolution.outcome,
            Outcome::Failed(CorpusError::InvalidRequest {
                status: None,
                detail: "number value".to_owned()
            })
        );
        assert_eq!(corpus.calls(), 0);
    }

    // ----------------------------------------------------------------------------------------
    // Choix parmi les décisions consultées
    // ----------------------------------------------------------------------------------------

    fn found_of(dates: &[CivilDate], nature: Option<&str>) -> Vec<(DocumentId, Decision)> {
        dates
            .iter()
            .enumerate()
            .map(|(n, date)| {
                let id = format!("JURITEXT{:012}", n + 1);
                (DocumentId::parse(&id).unwrap(), decision(&id, *date, nature))
            })
            .collect()
    }

    fn record_id(resolution: &Resolution) -> Option<String> {
        resolution.outcome.record().map(|record| record.id.as_str().to_owned())
    }

    #[test]
    fn the_decision_of_the_cited_day_is_chosen_with_high_confidence_and_its_text() {
        let day = civil(2025, 6, 4);
        let found = found_of(&[civil(2025, 6, 3), day, civil(2025, 6, 5)], None);
        let chosen = choose_decision(&found, Some(day), None, None, None);
        assert_eq!(confidence_of(&chosen.outcome), Some(Confidence::High));
        assert_eq!(record_id(&chosen).as_deref(), Some("JURITEXT000000000002"));
        assert_eq!(chosen.official.as_deref(), Some("Texte de la décision."));
        assert_eq!(chosen.outcome.note(Proof::Production), None);
    }

    #[test]
    fn a_single_decision_of_another_day_is_a_date_mismatch_carrying_its_text() {
        let found = found_of(&[civil(2025, 6, 5)], None);
        let chosen = choose_decision(&found, Some(civil(2025, 6, 4)), None, None, None);
        assert_eq!(
            chosen.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Date,
                cited: "2025-06-04".to_owned(),
                actual: "2025-06-05".to_owned()
            })
        );
        assert_eq!(confidence_of(&chosen.outcome), None);
        assert_eq!(chosen.official.as_deref(), Some("Texte de la décision."));
        assert_eq!(record_id(&chosen).as_deref(), Some("JURITEXT000000000001"));
    }

    #[test]
    fn without_a_date_a_single_decision_is_medium_and_several_are_candidates() {
        let found = found_of(&[civil(2025, 6, 5)], None);
        let chosen = choose_decision(&found, None, None, None, None);
        assert_eq!(confidence_of(&chosen.outcome), Some(Confidence::Medium));
        assert_eq!(chosen.official.as_deref(), Some("Texte de la décision."));

        let many = found_of(&[civil(2025, 6, 5), civil(2025, 6, 6)], None);
        let (items, note) =
            candidates_of(choose_decision(&many, None, None, None, None).outcome).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(note, Note::Candidates { n: 2 });
        assert!(
            items.iter().all(|c| c.kind == CandidateKind::Juri && c.confidence == Confidence::Low)
        );
    }

    #[test]
    fn several_decisions_that_fit_or_none_of_them_are_candidates() {
        let day = civil(2025, 6, 4);
        // Deux décisions du jour cité.
        let twice = found_of(&[day, day], None);
        let (_, note) =
            candidates_of(choose_decision(&twice, Some(day), None, None, None).outcome).unwrap();
        assert_eq!(note, Note::Candidates { n: 2 });
        // Plusieurs décisions, aucune du jour cité : `lookup` l'écarte avant (`none_on_the_day`),
        // ce choix ne voit plus que les listes qu'une décision sans date laisse ouvertes.
        let other_days = found_of(&[civil(2025, 6, 5), civil(2025, 6, 6)], None);
        let (_, note) =
            candidates_of(choose_decision(&other_days, Some(day), None, None, None).outcome)
                .unwrap();
        assert_eq!(note, Note::Candidates { n: 2 });
        // Au-delà de cinq, cinq candidats et le compte exact.
        let dates: Vec<CivilDate> = (1..=6).map(|d| civil(2025, 7, d)).collect();
        let six = found_of(&dates, None);
        let (items, note) =
            candidates_of(choose_decision(&six, None, None, None, None).outcome).unwrap();
        assert_eq!(items.len(), MAX_CANDIDATES);
        assert_eq!(note, Note::Candidates { n: 6 });
    }

    #[test]
    fn a_constitutional_type_is_compared_only_when_the_record_names_one() {
        let day = civil(2025, 11, 7);
        let mismatch = choose_decision(
            &found_of(&[day], Some("DC")),
            Some(day),
            Some(CcType::Qpc),
            None,
            None,
        );
        assert_eq!(
            mismatch.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::CcType,
                cited: "QPC".to_owned(),
                actual: "DC".to_owned()
            })
        );
        assert_eq!(mismatch.official.as_deref(), Some("Texte de la décision."));
        let same = choose_decision(
            &found_of(&[day], Some("QPC")),
            Some(day),
            Some(CcType::Qpc),
            None,
            None,
        );
        assert_eq!(confidence_of(&same.outcome), Some(Confidence::High));
        assert_eq!(same.official.as_deref(), Some("Texte de la décision."));
        let unnamed =
            choose_decision(&found_of(&[day], None), Some(day), Some(CcType::Qpc), None, None);
        assert_eq!(confidence_of(&unnamed.outcome), Some(Confidence::High));
        // La date et le type en écart sont rendus ensemble.
        let found = found_of(&[day], Some("DC"));
        let both = choose_decision(&found, Some(civil(2025, 11, 8)), Some(CcType::Qpc), None, None);
        assert_eq!(
            both.outcome.note(Proof::Production),
            Some(Note::Mismatches(vec![
                (Field::Date, "2025-11-08".to_owned(), "2025-11-07".to_owned()),
                (Field::CcType, "QPC".to_owned(), "DC".to_owned()),
            ]))
        );
    }

    fn with_formation(dates: &[CivilDate], formation: Option<&str>) -> Vec<(DocumentId, Decision)> {
        let mut found = found_of(dates, None);
        for (_, official) in &mut found {
            official.formation = formation.map(str::to_owned);
        }
        found
    }

    #[test]
    fn only_the_modern_chambers_are_comparable() {
        let modern = [
            CassChamber::Civ1,
            CassChamber::Civ2,
            CassChamber::Civ3,
            CassChamber::Com,
            CassChamber::Soc,
            CassChamber::Crim,
            CassChamber::AssPlen,
            CassChamber::Mixte,
            CassChamber::PremierPresident,
        ];
        for chamber in CassChamber::ALL {
            assert_eq!(is_modern(chamber), modern.contains(&chamber), "{chamber:?}");
        }
    }

    #[test]
    fn the_cited_chamber_is_compared_with_the_official_formation() {
        let same = check_chamber(Some(CassChamber::Soc), Some("CHAMBRE_SOCIALE"));
        assert_eq!(same, ChamberCheck::Fine);
        let differs = check_chamber(Some(CassChamber::Civ1), Some("CHAMBRE_SOCIALE"));
        assert_eq!(differs, ChamberCheck::Differs(CassChamber::Civ1, CassChamber::Soc));
        // Les espaces autour de la valeur officielle ne comptent pas.
        let spaced = check_chamber(Some(CassChamber::Soc), Some(" CHAMBRE_SOCIALE "));
        assert_eq!(spaced, ChamberCheck::Fine);
        // Rien à comparer : chambre citée absente ou historique, formation absente ou vide.
        assert_eq!(check_chamber(None, Some("CHAMBRE_SOCIALE")), ChamberCheck::Fine);
        let unique = check_chamber(Some(CassChamber::CivUnique), Some("CHAMBRE_SOCIALE"));
        assert_eq!(unique, ChamberCheck::Fine);
        assert_eq!(check_chamber(Some(CassChamber::Soc), None), ChamberCheck::Fine);
        assert_eq!(check_chamber(Some(CassChamber::Soc), Some("")), ChamberCheck::Fine);
        assert_eq!(check_chamber(Some(CassChamber::Soc), Some("  ")), ChamberCheck::Fine);
        // Formation inattendue (relevés C4), historique ou casse différente : note, pas d'écart.
        for formation in ["CT0196", "I7", "CHAMBRES_REUNIES", "CHAMBRE_CIVILE", "chambre_sociale"] {
            let check = check_chamber(Some(CassChamber::Soc), Some(formation));
            assert_eq!(check, ChamberCheck::NotComparable, "{formation}");
        }
    }

    #[test]
    fn a_cassation_chamber_gap_is_reported_alone_or_with_the_date() {
        let day = civil(2025, 6, 4);
        let soc = with_formation(&[day], Some("CHAMBRE_SOCIALE"));
        // Chambre seule.
        let alone = choose_decision(&soc, Some(day), None, Some(CassChamber::Civ1), None);
        assert_eq!(
            alone.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Chamber,
                cited: "CIV1".to_owned(),
                actual: "SOC".to_owned()
            })
        );
        assert_eq!(alone.official.as_deref(), Some("Texte de la décision."));
        // Date et chambre.
        let both =
            choose_decision(&soc, Some(civil(2025, 6, 5)), None, Some(CassChamber::Civ1), None);
        assert_eq!(
            both.outcome.note(Proof::Production),
            Some(Note::Mismatches(vec![
                (Field::Date, "2025-06-05".to_owned(), "2025-06-04".to_owned()),
                (Field::Chamber, "CIV1".to_owned(), "SOC".to_owned()),
            ]))
        );
        // Date seule, bonne chambre : l'ancien rendu, un seul écart.
        let date_only =
            choose_decision(&soc, Some(civil(2025, 6, 5)), None, Some(CassChamber::Soc), None);
        assert_eq!(
            date_only.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Date,
                cited: "2025-06-05".to_owned(),
                actual: "2025-06-04".to_owned()
            })
        );
        // Bonne chambre et bonne date : vérifié, sans note.
        let fine = choose_decision(&soc, Some(day), None, Some(CassChamber::Soc), None);
        assert_eq!(confidence_of(&fine.outcome), Some(Confidence::High));
        assert_eq!(fine.outcome.note(Proof::Production), None);
    }

    #[test]
    fn an_unexpected_formation_is_verified_with_a_note_and_a_date_gap_still_wins() {
        let day = civil(2025, 6, 4);
        let odd = with_formation(&[day], Some("CT0196"));
        let noted = choose_decision(&odd, Some(day), None, Some(CassChamber::Soc), None);
        assert_eq!(confidence_of(&noted.outcome), Some(Confidence::High));
        assert_eq!(noted.outcome.note(Proof::Production), Some(Note::ChamberNotCompared));
        // Une chambre non citée ne produit aucune note, même devant une formation inattendue.
        let silent = choose_decision(&odd, Some(day), None, None, None);
        assert_eq!(silent.outcome.note(Proof::Production), None);
        // Un écart de date reste un écart de date : la note de chambre ne s'y ajoute pas.
        let late =
            choose_decision(&odd, Some(civil(2025, 6, 5)), None, Some(CassChamber::Soc), None);
        assert_eq!(
            late.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Date,
                cited: "2025-06-05".to_owned(),
                actual: "2025-06-04".to_owned()
            })
        );
    }

    // ----------------------------------------------------------------------------------------
    // ECLI
    // ----------------------------------------------------------------------------------------

    const CC_ECLI: &str = "ECLI:FR:CC:2025:2025.1173.QPC";
    const CE_ECLI: &str = "ECLI:FR:CECHR:2026:506507.20260529";
    const CASS_ECLI: &str = "ECLI:FR:CCASS:2025:C100399";

    fn ecli_item(text: &str) -> Spanned<CitationRef> {
        standalone(CitationRef::Ecli(Ecli::parse(text).unwrap()))
    }

    fn native_note(text: &str) -> Note {
        Note::NativeEcli(Ecli::parse(text).unwrap())
    }

    /// Garde de non-régression (L2-16) : le parseur ne signale pas l'ordinal d'un ECLI du Conseil
    /// constitutionnel à deux chiffres (`71.44.DC`) ni d'une décision jointe (`2010.14.QPC`).
    #[test]
    fn a_constitutional_ecli_ordinal_is_never_flagged_as_non_conforming() {
        for text in ["ECLI:FR:CC:1971:71.44.DC", "ECLI:FR:CC:2010:2010.14.QPC"] {
            let found = lf_domain::citation::parse_with(
                text,
                &lf_domain::citation::ParseOptions::default(),
            );
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].value.kind(), lf_domain::citation::CitationKind::Ecli);
            assert!(!found[0].flags.contains(&Flag::EcliOrdinalNonConforme(EcliFamily::Cc)));
        }
    }

    /// Garde de non-régression (L2-16, relevés C2 et C6) : la branche ECLI tirait déjà `71-44` de
    /// l'ordinal `71.44` ; l'ECLI natif d'une décision de 1971 est reconnu.
    #[tokio::test]
    async fn a_constitutional_ecli_of_1971_is_searched_as_71_44() {
        let id = "CONSTEXT000017665605";
        let ecli = "ECLI:FR:CC:1971:71.44.DC";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Constit, id)]));
        corpus.push_get_decision(Ok(with_ecli(
            decision(id, civil(1971, 7, 16), Some("DC")),
            Some(ecli),
        )));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(ecli), None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(resolution.outcome.note(Proof::Production), Some(native_note(ecli)));
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Constit, NumberKind::Decision, "71-44"),
                PortRequest::GetDecision(DecisionId::parse(id).unwrap()),
            ]
        );
    }

    /// V-154 (relevé C17, `recorded/search/c101/C17-constit-all-exacte-2010-14.json`) : l'ECLI d'une
    /// décision jointe (`2010.14` pour 2010-14/22 QPC) n'est pas retrouvée. La recherche exacte de
    /// `NUM_DEC` « 2010-14 » ne donne rien (relevé C6), et un repli par recherche plein texte
    /// n'aboutit pas non plus (relevé C17 : un résultat sans rapport) ; il a été retiré. Une seule
    /// requête part, et la réponse reste « could not confirm ».
    #[tokio::test]
    async fn a_joined_constitutional_ecli_stays_unconfirmed_after_one_number_search() {
        let ecli = "ECLI:FR:CC:2010:2010.14.QPC";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(ecli), None).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "CONSTIT" })
        );
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Constit, NumberKind::Decision, "2010-14")]
        );
    }

    #[tokio::test]
    async fn a_constitutional_ecli_is_searched_by_its_number_and_compared_with_the_native_one() {
        let id = "CONSTEXT000052555275";
        let day = civil(2025, 11, 7);
        let expected_requests = vec![
            find_request(Fond::Constit, NumberKind::Decision, "2025-1173"),
            PortRequest::GetDecision(DecisionId::parse(id).unwrap()),
        ];
        let corpus_for = |native: Option<&str>| {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![hit(Fond::Constit, id)]));
            corpus.push_get_decision(Ok(with_ecli(decision(id, day, Some("QPC")), native)));
            corpus
        };

        let corpus = corpus_for(Some(CC_ECLI));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(CC_ECLI), None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(resolution.outcome.note(Proof::Production), Some(native_note(CC_ECLI)));
        assert_eq!(resolution.official.as_deref(), Some("Texte de la décision."));
        assert_eq!(corpus.seen_requests(), expected_requests);

        // Un autre ECLI natif : `invalid`, avec l'enregistrement réel (N14).
        let other = "ECLI:FR:CC:2025:2025.9999.QPC";
        let corpus = corpus_for(Some(other));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(CC_ECLI), None).await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(resolution.outcome.note(Proof::Production), Some(native_note(other)));
        assert_eq!(record_id(&resolution).as_deref(), Some(id));
        assert_eq!(resolution.official.as_deref(), Some("Texte de la décision."));

        // Pas d'ECLI natif : rien à comparer.
        let corpus = corpus_for(None);
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(CC_ECLI), None).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "CONSTIT" })
        );
        assert_eq!(resolution.official.as_deref(), Some("Texte de la décision."));
    }

    #[tokio::test]
    async fn a_conseil_d_etat_ecli_is_searched_by_the_request_number_among_its_own_decisions() {
        let id = "CETATEXT000051655317";
        let day = civil(2026, 5, 29);
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![
            titled(Fond::Cetat, id, "Conseil d'État, 5ème chambre"),
            titled(Fond::Cetat, "CETATEXT000051655318", "Tribunal administratif de Paris"),
        ]));
        corpus.push_get_decision(Ok(with_ecli(decision(id, day, None), Some(CE_ECLI))));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(CE_ECLI), None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(resolution.outcome.note(Proof::Production), Some(native_note(CE_ECLI)));
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Cetat, NumberKind::Decision, "506507"),
                PortRequest::GetDecision(DecisionId::parse(id).unwrap()),
            ]
        );

        // Un hit d'une autre juridiction n'est pas consulté.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![titled(
            Fond::Cetat,
            "CETATEXT000051655318",
            "Tribunal administratif de Paris",
        )]));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(CE_ECLI), None).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" })
        );
        assert_eq!(corpus.calls_of("get_decision"), 0);

        // Un autre ECLI natif est un écart (la requête dérive de l'ordinal).
        let other = "ECLI:FR:CECHR:2026:506507.20260530";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![titled(Fond::Cetat, id, "Conseil d'État")]));
        corpus.push_get_decision(Ok(with_ecli(decision(id, day, None), Some(other))));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(CE_ECLI), None).await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(resolution.outcome.note(Proof::Production), Some(native_note(other)));
    }

    #[tokio::test]
    async fn a_cassation_ecli_is_searched_by_facet_and_must_match_exactly() {
        let id = "JURITEXT000051743650";
        let day = civil(2025, 6, 4);
        let corpus_for = |native: Option<&str>| {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, id)]));
            corpus.push_get_decision(Ok(with_ecli(decision(id, day, None), native)));
            corpus
        };

        let corpus = corpus_for(Some(CASS_ECLI));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(CASS_ECLI), None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(resolution.outcome.note(Proof::Production), Some(native_note(CASS_ECLI)));
        assert_eq!(
            corpus.seen_requests()[0],
            find_request(Fond::Juri, NumberKind::Ecli, CASS_ECLI)
        );

        // Le numéro n'est pas dérivé de l'ECLI de la Cour de cassation : un ECLI différent ou
        // absent ne prouve rien, ce n'est jamais un écart.
        for native in [Some("ECLI:FR:CCASS:2025:C100400"), None] {
            let corpus = corpus_for(native);
            let resolution = resolve_with(&corpus, &codes(), &ecli_item(CASS_ECLI), None).await;
            assert_eq!(
                resolution.outcome,
                unresolvable_outcome(Note::CouldNotConfirm { index: "JURI" }),
                "{native:?}"
            );
        }

        // Introuvable : la note de l'index traverse la comparaison.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve_with(&corpus, &codes(), &ecli_item(CASS_ECLI), None).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "JURI" })
        );
    }

    #[tokio::test]
    async fn an_ecli_of_another_court_or_without_a_sequence_is_not_supported() {
        let not_supported_ecli =
            unresolvable_outcome(Note::NotSupported { what: "ECLI of this court" });
        // « CC » sans numéro d'ordre, juridictions hors périmètre, et « CE » seul n'est pas « CC ».
        for text in ["ECLI:FR:CC:2025:1", "ECLI:FR:CAA:2025:1", "ECLI:FR:XYZ:2025:ABC.1"] {
            let corpus = FakeCorpus::new();
            let resolution = resolve_with(&corpus, &codes(), &ecli_item(text), None).await;
            assert_eq!(resolution.outcome, not_supported_ecli, "{text}");
            assert_eq!(corpus.calls(), 0, "{text}");
        }
    }

    #[test]
    fn a_failure_or_a_mismatch_passes_through_the_ecli_comparison() {
        let cited = Ecli::parse(CC_ECLI).unwrap();
        let failed = Resolution::failed(upstream());
        assert_eq!(
            check_ecli(failed, &cited, "CONSTIT", false).outcome,
            Outcome::Failed(upstream())
        );
        let official = Some("texte".to_owned());
        let given = Resolution {
            outcome: Outcome::Invalid { note: Note::NoCourt },
            official: official.clone(),
        };
        let checked = check_ecli(given, &cited, "CONSTIT", true);
        assert_eq!(checked.outcome, Outcome::Invalid { note: Note::NoCourt });
        assert_eq!(checked.official, official);
    }

    // ----------------------------------------------------------------------------------------
    // Délibérations de la CNIL
    // ----------------------------------------------------------------------------------------

    fn cnil_item(date: Option<CivilDate>) -> Spanned<CitationRef> {
        standalone(CitationRef::CnilDeliberation(CnilCite {
            series: Some("SAN".to_owned()),
            year: 2026,
            seq: 2,
            date,
            formation_restreinte: false,
        }))
    }

    #[tokio::test]
    async fn a_cnil_deliberation_is_sure_only_when_the_cited_date_agrees() {
        let id = "CNILTEXT000053352643";
        let dated = |cited: Option<CivilDate>, actual: Option<CivilDate>| {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, id)]));
            let mut found = deliberation(civil(2026, 1, 8));
            found.date_texte = actual;
            corpus.push_get_deliberation(Ok(found));
            (corpus, cnil_item(cited))
        };
        let day = civil(2026, 1, 8);

        let (corpus, item) = dated(Some(day), Some(day));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Cnil, NumberKind::Deliberation, "SAN-2026-002"),
                PortRequest::GetDeliberation(CnilTextId::parse(id).unwrap()),
            ]
        );

        // Une date citée sans date officielle, ou l'inverse, ne confirme rien.
        for (cited, actual) in [(None, Some(day)), (Some(day), None), (None, None)] {
            let (corpus, item) = dated(cited, actual);
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium), "{cited:?}");
        }

        let (corpus, item) = dated(Some(day), Some(civil(2026, 1, 9)));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Date,
                cited: "2026-01-08".to_owned(),
                actual: "2026-01-09".to_owned()
            })
        );
    }

    /// Résolution de `cnil_item(cited)` sur une fiche `found`.
    async fn resolve_cnil(cited: Option<CivilDate>, found: Deliberation) -> Resolution {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, "CNILTEXT000053352643")]));
        corpus.push_get_deliberation(Ok(found));
        resolve_with(&corpus, &codes(), &cnil_item(cited), None).await
    }

    /// Citation de la fiche d'un verdict `verified`.
    fn verified_citation(outcome: Outcome) -> Option<String> {
        if let Outcome::Verified { record, .. } = outcome { Some(record.citation) } else { None }
    }

    /// Fiche d'une décision CNIL dont la date a été retirée (date de repli de l'amont).
    fn dateless_decision() -> Deliberation {
        Deliberation {
            num: Some("DF-2017-1448".to_owned()),
            nature: Some("Décision".to_owned()),
            date_texte: None,
            title_long: Some("Décision DF-2017-1448 autorisant la société KEYMANTICS".to_owned()),
            ..deliberation(civil(2017, 12, 31))
        }
    }

    #[tokio::test]
    async fn cnil_with_unknown_date_is_medium() {
        // Citée « du 12 mai 2017 » sur une fiche sans date : jamais un faux écart, `verified` de
        // confiance moyenne.
        let resolution = resolve_cnil(Some(civil(2017, 5, 12)), dateless_decision()).await;
        assert_eq!(status(&resolution), CheckStatus::Verified, "{resolution:?}");
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        // Citée « du 31 décembre 2017 » (la date de repli) : pas de `High` circulaire non plus.
        let resolution = resolve_cnil(Some(civil(2017, 12, 31)), dateless_decision()).await;
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        // Un verdict qui n'est pas `verified` n'a pas de fiche.
        assert_eq!(verified_citation(Outcome::Failed(CorpusError::Timeout)), None);
        // La fiche rendue dit « décision », sans date.
        assert_eq!(
            verified_citation(resolution.outcome).as_deref(),
            Some("CNIL, décision n° DF-2017-1448")
        );
        // Une fiche décision à date établie : « décision » et sa date.
        let med = Deliberation {
            num: Some("MED-2024-150".to_owned()),
            nature: Some("Décision".to_owned()),
            title_long: Some(
                "Décision n° MED-2024-150 du 15 novembre 2024 mettant en demeure X".to_owned(),
            ),
            ..deliberation(civil(2024, 11, 15))
        };
        let resolution = resolve_cnil(Some(civil(2024, 11, 15)), med).await;
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(
            verified_citation(resolution.outcome).as_deref(),
            Some("CNIL, décision n° MED-2024-150 du 15 novembre 2024")
        );
    }

    #[tokio::test]
    async fn cnil_sanction_on_31_december_stays_high() {
        // SAN-2021-024 : le 31 décembre est la vraie date (confirmée par le titre long), citée
        // identique : `verified` de confiance haute, sans note.
        let record = deliberation(civil(2021, 12, 31));
        let resolution = resolve_cnil(Some(civil(2021, 12, 31)), record).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(resolution.outcome.note(Proof::Production), None);
    }

    #[tokio::test]
    async fn cnil_cited_date_unverifiable_is_noted() {
        // Date citée, fiche sans date : la note dit que la date n'a pas été contrôlée.
        let resolution = resolve_cnil(Some(civil(2017, 5, 12)), dateless_decision()).await;
        assert_eq!(resolution.outcome.note(Proof::Production), Some(Note::DateNotChecked));
        assert_eq!(note(&resolution), "Date not checked: the record has no reliable date.");
        // Aucune date citée, ou date citée sur une fiche datée : pas cette note.
        let resolution = resolve_cnil(None, dateless_decision()).await;
        assert_eq!(resolution.outcome.note(Proof::Production), None);
        let resolution =
            resolve_cnil(Some(civil(2026, 1, 8)), deliberation(civil(2026, 1, 8))).await;
        assert_eq!(resolution.outcome.note(Proof::Production), None);
        let resolution = resolve_cnil(None, deliberation(civil(2026, 1, 8))).await;
        assert_eq!(resolution.outcome.note(Proof::Production), None);
    }

    /// La seule citation que `parse` lit dans `text`.
    fn only_citation(text: &str) -> Spanned<CitationRef> {
        let mut items = parse(text);
        assert_eq!(items.len(), 1, "{text:?} : {items:?}");
        items.remove(0)
    }

    #[tokio::test]
    async fn a_four_digit_cnil_number_is_sent_as_written() {
        // U07 : le numéro à quatre chiffres part tel qu'il est écrit, sans « CNIL » devant.
        let id = "CNILTEXT000035945338";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, id)]));
        corpus.push_get_deliberation(Ok(dateless_decision()));
        let item = only_citation("décision DF-2017-1448");
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified, "{resolution:?}");
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Cnil, NumberKind::Deliberation, "DF-2017-1448"),
                PortRequest::GetDeliberation(CnilTextId::parse(id).unwrap()),
            ]
        );
        // Citée avec une date, sur une fiche sans date fiable : ni écart ni confiance haute.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, id)]));
        corpus.push_get_deliberation(Ok(dateless_decision()));
        let item = only_citation("décision DF-2017-1448 du 5 avril 2018");
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified, "{resolution:?}");
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        assert_eq!(resolution.outcome.note(Proof::Production), Some(Note::DateNotChecked));
    }

    #[tokio::test]
    async fn a_non_cnil_series_is_unresolvable_not_verified() {
        // Une série inconnue derrière « CNIL » est lue (voie existante) : rien n'existe sous ce
        // numéro, le verdict est « non vérifiable », jamais « vérifié » ni « absent ».
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let item = only_citation("CNIL, décision PC-2023-045");
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable, "{resolution:?}");
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Cnil, NumberKind::Deliberation, "PC-2023-045")]
        );
        // Sans « CNIL » ni « délibération », la série inconnue n'est pas lue : aucun appel.
        assert_eq!(parse("décision PC-2023-045 du 5 mai 2023"), []);
    }

    #[tokio::test]
    async fn a_dated_old_df_decision_is_not_invalid() {
        // Garde de la porte de livraison d'U07 (U06 d'abord) : « CNIL, décision DF-2014-288 du
        // 12 mars 2014 » sur une fiche à date de repli retirée n'est jamais `invalid`.
        let record = Deliberation { num: Some("DF-2014-288".to_owned()), ..dateless_decision() };
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, "CNILTEXT000035945338")]));
        corpus.push_get_deliberation(Ok(record));
        let item = only_citation("CNIL, décision DF-2014-288 du 12 mars 2014");
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified, "{resolution:?}");
        assert_eq!(resolution.outcome.note(Proof::Production), Some(Note::DateNotChecked));
    }

    #[tokio::test]
    async fn a_med_number_with_a_decision_and_its_closure_is_ambiguous() {
        // MED-2022-060 : la décision et sa clôture portent le même numéro, deux fiches : des
        // candidats, sans lecture, comme pour toute délibération à deux fiches.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![
            hit(Fond::Cnil, "CNILTEXT000046230001"),
            hit(Fond::Cnil, "CNILTEXT000046230002"),
        ]));
        let item = only_citation("CNIL, décision n° MED-2022-060");
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Ambiguous, "{resolution:?}");
        assert_eq!(corpus.calls_of("get_deliberation"), 0);
    }

    #[tokio::test]
    async fn a_cnil_search_that_goes_wrong_is_reported_as_it_is() {
        let id = "CNILTEXT000053352643";
        let unconfirmed = unresolvable_outcome(Note::CouldNotConfirm { index: "CNIL" });
        let item = cnil_item(None);

        // Le hit n'est pas une délibération.
        let mut stray = hit(Fond::Cnil, id);
        stray.id = DocumentId::parse("JURITEXT000051743650").unwrap();
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![stray]));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(resolution.outcome, unconfirmed);
        assert_eq!(corpus.calls_of("get_deliberation"), 0);

        // Délibération introuvable à la lecture.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, id)]));
        corpus.push_get_deliberation(Err(not_found()));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(resolution.outcome, unconfirmed);

        // Erreur amont à la lecture, puis à la recherche.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cnil, id)]));
        corpus.push_get_deliberation(Err(upstream()));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Err(upstream()));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));

        // Plusieurs délibérations : des candidats, sans lecture.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![
            hit(Fond::Cnil, id),
            hit(Fond::Cnil, "CNILTEXT000053352644"),
        ]));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        let (items, note) = candidates_of(resolution.outcome).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|candidate| candidate.kind == CandidateKind::Cnil));
        assert_eq!(note, Note::Candidates { n: 2 });
        assert_eq!(corpus.calls_of("get_deliberation"), 0);
    }

    // ----------------------------------------------------------------------------------------
    // Index : IDCC, NOR, ELI
    // ----------------------------------------------------------------------------------------

    #[tokio::test]
    async fn an_index_answers_with_a_record_candidates_or_a_failure() {
        let item = convention_item(Some(1486), None);
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Kali, "KALITEXT000005635096")]));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Kali, NumberKind::Idcc, "1486")]
        );

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "KALI" })
        );

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![
            hit(Fond::Kali, "KALITEXT000005635096"),
            hit(Fond::Kali, "KALITEXT000005635097"),
        ]));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        let (items, note) = candidates_of(resolution.outcome).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|candidate| candidate.kind == CandidateKind::Kali));
        assert_eq!(note, Note::Candidates { n: 2 });

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Err(upstream()));
        let resolution = resolve_with(&corpus, &codes(), &nor_item(), None).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Loda, NumberKind::Nor, "ECFI1524250L")]
        );
    }

    #[tokio::test]
    async fn a_convention_without_an_idcc_is_ambiguous_without_a_call() {
        let corpus = FakeCorpus::new();
        let codes = codes();
        let resolution = resolver(&corpus, &codes).convention(&convention_cite(None, None)).await;
        assert_eq!(resolution.outcome, ambiguous_outcome(Note::NoAgreement));
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn an_eli_is_sent_up_to_the_length_of_a_number_value() {
        // « /eli/jo/ » compte 8 caractères : le chemin tient pile dans la limite.
        let path = format!("/eli/jo/{}", "a".repeat(NUMBER_VALUE_MAX_CHARS - "/eli/jo/".len()));
        assert_eq!(path.chars().count(), NUMBER_VALUE_MAX_CHARS);
        let eli = standalone(CitationRef::Eli(Eli::parse(&path).unwrap()));
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Loda, "LEGITEXT000033202746")]));
        let resolution = resolve_with(&corpus, &codes(), &eli, None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(corpus.seen_requests(), vec![find_request(Fond::Loda, NumberKind::Eli, &path)]);
    }

    // ----------------------------------------------------------------------------------------
    // Textes numérotés
    // ----------------------------------------------------------------------------------------

    #[test]
    fn only_the_four_plain_natures_have_an_api_nature() {
        let plain = [
            (TextNature::Loi, "LOI"),
            (TextNature::Ordonnance, "ORDONNANCE"),
            (TextNature::Decret, "DECRET"),
            (TextNature::Arrete, "ARRETE"),
        ];
        for (nature, expected) in plain {
            assert_eq!(plain_nature(nature), Some(expected), "{nature:?}");
        }
        for nature in
            TextNature::ALL.into_iter().filter(|nature| plain.iter().all(|(p, _)| p != nature))
        {
            assert_eq!(plain_nature(nature), None, "{nature:?}");
        }
    }

    #[test]
    fn a_hit_of_another_nature_or_date_does_not_fit_the_cited_text() {
        let day = civil(2016, 10, 7);
        for (nature, name) in [
            (TextNature::Loi, "LOI"),
            (TextNature::Ordonnance, "ORDONNANCE"),
            (TextNature::Decret, "DECRET"),
            (TextNature::Arrete, "ARRETE"),
        ] {
            let cite = text_cite(nature, Some((2016, 1321)), Some(day));
            let mut found = law_hit();
            found.nature = Some(name.to_lowercase());
            assert_eq!(fit_of(&cite, &found), TextFit::Exact, "{name}");
            let other = if name == "LOI" { "DECRET" } else { "LOI" };
            found.nature = Some(other.to_owned());
            assert_eq!(fit_of(&cite, &found), TextFit::Nature(other.to_owned()), "{name}");
        }
        // Une nature sans nom univoque ne se compare pas ; la date, si.
        let cite = text_cite(TextNature::Circulaire, Some((2016, 1321)), Some(day));
        let mut found = law_hit();
        found.nature = Some("DECRET".to_owned());
        found.title = Some("LOI n° 2016-1321 du 8 octobre 2016 pour une République".into());
        assert_eq!(fit_of(&cite, &found), TextFit::Date(civil(2016, 10, 8)));
        // Sans titre lisible, rien ne contredit la date citée.
        found.title = None;
        assert_eq!(fit_of(&cite, &found), TextFit::Exact);
    }

    #[test]
    fn a_text_mismatch_names_the_field_and_both_values() {
        let day = civil(2016, 10, 7);
        let cite = text_cite(TextNature::Decret, Some((2016, 1321)), Some(day));
        let found = law_hit();
        let by_date = text_mismatch(&cite, &found, &TextFit::Date(civil(2016, 10, 8)));
        assert_eq!(
            by_date.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Date,
                cited: "2016-10-07".to_owned(),
                actual: "2016-10-08".to_owned()
            })
        );
        let by_nature = text_mismatch(&cite, &found, &TextFit::Nature("LOI".to_owned()));
        assert_eq!(
            by_nature.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Nature,
                cited: "DECRET".to_owned(),
                actual: "LOI".to_owned()
            })
        );
        let exact = text_mismatch(&cite, &found, &TextFit::Exact);
        assert_eq!(confidence_of(&exact.outcome), Some(Confidence::Medium));
        assert_eq!(record_id(&exact).as_deref(), Some("LEGITEXT000033202746"));
    }

    fn text_item(date: Option<CivilDate>) -> Spanned<CitationRef> {
        standalone(CitationRef::Text(text_cite(TextNature::Loi, Some((2016, 1321)), date)))
    }

    #[tokio::test]
    async fn a_numbered_text_is_sure_only_with_a_cited_date() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        let resolution =
            resolve_with(&corpus, &codes(), &text_item(Some(civil(2016, 10, 7))), None).await;
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Loda, NumberKind::Text, "2016-1321")]
        );

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        let resolution = resolve_with(&corpus, &codes(), &text_item(None), None).await;
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));

        // Une date citée qui diffère de celle du texte est un écart.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        let resolution =
            resolve_with(&corpus, &codes(), &text_item(Some(civil(2016, 10, 8))), None).await;
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Date,
                cited: "2016-10-08".to_owned(),
                actual: "2016-10-07".to_owned()
            })
        );
    }

    #[test]
    fn a_text_number_is_searched_in_the_forms_the_index_may_hold() {
        let number =
            |year: Option<u16>, seq| TextNumber { year, seq, extra: None, raw: String::new() };
        for (year, expected) in [
            (None, vec!["1419"]),
            (Some(1993), vec!["93-1419", "1993-1419"]),
            (Some(1900), vec!["00-1419", "1900-1419"]),
            (Some(1905), vec!["05-1419", "1905-1419"]),
            (Some(1999), vec!["99-1419", "1999-1419"]),
            (Some(2000), vec!["2000-1419"]),
            (Some(2016), vec!["2016-1419"]),
            (Some(1899), vec!["1899-1419"]),
            (Some(1804), vec!["1804-1419"]),
        ] {
            assert_eq!(text_keys(&number(year, 1419)), expected, "{year:?}");
        }
    }

    /// `text_fit` avec la date de signature lue dans le titre pour le numéro cité.
    fn fit_of(cite: &TextCite, hit: &SearchHit) -> TextFit {
        text_fit(cite, hit, cite.number.as_ref().and_then(|number| signed_on(hit, number)))
    }

    #[test]
    fn the_signature_date_is_read_in_the_title_for_the_cited_number_only() {
        let number =
            |year, seq| TextNumber { year: Some(year), seq, extra: None, raw: String::new() };
        let mut found = law_hit();
        found.title = Some(
            "Décret n° 2019-536 du 29 mai 2019 pris pour l'application de la loi n° 2018-493 du \
             20 juin 2018"
                .to_owned(),
        );
        // Le numéro du décret, pas celui de la loi qu'il applique.
        assert_eq!(signed_on(&found, &number(2019, 536)), Some(civil(2019, 5, 29)));
        assert_eq!(signed_on(&found, &number(2018, 493)), Some(civil(2018, 6, 20)));
        assert_eq!(signed_on(&found, &number(2019, 537)), None);
        assert_eq!(signed_on(&found, &number(2018, 536)), None);
        // Un numéro sans année ne se lit pas dans un titre à numéro daté.
        let yearless = TextNumber { year: None, seq: 536, extra: None, raw: String::new() };
        assert_eq!(signed_on(&found, &yearless), None);
        // Sans titre, ou sans date dans le titre : rien à lire.
        found.title = None;
        assert_eq!(signed_on(&found, &number(2019, 536)), None);
        found.title = Some("Décret n° 2019-536 portant diverses mesures".to_owned());
        assert_eq!(signed_on(&found, &number(2019, 536)), None);
        // La date d'entrée en vigueur du hit n'est jamais lue.
        found.date = Some(civil(2019, 6, 1));
        assert_eq!(signed_on(&found, &number(2019, 536)), None);
    }

    /// L2-01 (ground_truth-1) : la sandbox trouve `89-462` et ne trouve rien avec `1989-462`.
    #[tokio::test]
    async fn a_pre_2000_law_is_searched_by_its_two_digit_number_first() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![loda_hit(
            "LEGITEXT000006069108",
            "LOI",
            "Loi n° 89-462 du 6 juillet 1989 tendant à améliorer les rapports locatifs",
            Some(civil(1989, 7, 8)),
        )]));
        let resolution = resolve(&corpus, "loi n° 89-462 du 6 juillet 1989").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(record_id(&resolution).as_deref(), Some("LEGITEXT000006069108"));
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Loda, NumberKind::Text, "89-462")]
        );
    }

    #[tokio::test]
    async fn a_pre_2000_law_falls_back_to_the_four_digit_number() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_find_by_number(Ok(vec![loda_hit(
            "LEGITEXT000006068624",
            "LOI",
            "Loi n° 78-17 du 6 janvier 1978 relative à l'informatique, aux fichiers et aux libertés",
            Some(civil(1978, 1, 7)),
        )]));
        let resolution = resolve(&corpus, "loi n° 78-17 du 6 janvier 1978").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(record_id(&resolution).as_deref(), Some("LEGITEXT000006068624"));
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Loda, NumberKind::Text, "78-17"),
                find_request(Fond::Loda, NumberKind::Text, "1978-17"),
            ]
        );
    }

    #[tokio::test]
    async fn a_pre_2000_law_found_nowhere_is_unconfirmed_after_exactly_two_requests() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve(&corpus, "décret n° 93-1419 du 29 décembre 1993").await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" })
        );
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Loda, NumberKind::Text, "93-1419"),
                find_request(Fond::Loda, NumberKind::Text, "1993-1419"),
            ]
        );
    }

    /// Une forme qui ne rend que des hits hors LEGI (Journal officiel) ne compte pas comme un
    /// résultat : la forme suivante est essayée.
    #[tokio::test]
    async fn a_form_that_returns_no_legal_text_does_not_stop_the_search() {
        let mut journal = law_hit();
        journal.id = DocumentId::parse("JORFTEXT000006069108").unwrap();
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![journal]));
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        let resolution = resolve(&corpus, "loi n° 89-462").await;
        assert_eq!(record_id(&resolution).as_deref(), Some("LEGITEXT000033202746"));
        assert_eq!(corpus.calls_of("find_by_number"), 2);
    }

    #[tokio::test]
    async fn a_failing_form_fails_the_resolution() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Err(upstream()));
        let resolution = resolve(&corpus, "loi n° 89-462").await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
        assert_eq!(corpus.calls_of("find_by_number"), 1);

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_find_by_number(Err(upstream()));
        let resolution = resolve(&corpus, "loi n° 89-462").await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
        assert_eq!(corpus.calls_of("find_by_number"), 2);
    }

    /// Les lois de 2000 et après, et les numéros sans année, ne coûtent qu'une requête.
    #[tokio::test]
    async fn a_post_1999_law_is_searched_once() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve(&corpus, "loi n° 2016-1321 du 7 octobre 2016").await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" })
        );
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Loda, NumberKind::Text, "2016-1321")]
        );
    }

    #[tokio::test]
    async fn an_article_of_a_pre_2000_law_is_searched_in_the_law_found_by_its_short_number() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![loda_hit(
            "LEGITEXT000006069108",
            "LOI",
            "Loi n° 89-462 du 6 juillet 1989 tendant à améliorer les rapports locatifs",
            Some(civil(1989, 7, 8)),
        )]));
        corpus.push_find_article(Ok(article(Some("22"))));
        let resolution = resolve(&corpus, "article 22 de la loi n° 89-462 du 6 juillet 1989").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            corpus.seen_requests(),
            vec![
                find_request(Fond::Loda, NumberKind::Text, "89-462"),
                PortRequest::FindArticle(
                    LegiTextId::parse("LEGITEXT000006069108").unwrap(),
                    "22".to_owned(),
                    ArticleAt::Today(today())
                ),
            ]
        );
    }

    /// L2-02 (resolve-2) : la date citée est la signature, lue dans le titre ; `hit.date`
    /// (entrée en vigueur) n'est jamais comparée.
    #[tokio::test]
    async fn the_cited_date_is_compared_to_the_signature_date_read_in_the_title() {
        let cases = [
            (
                "LOI",
                "LEGITEXT000033205014",
                "LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique (1)",
                civil(2016, 10, 9),
                "loi n° 2016-1321 du 7 octobre 2016",
            ),
            (
                "ORDONNANCE",
                "LEGITEXT000032004939",
                "Ordonnance n° 2016-131 du 10 février 2016 portant réforme du droit des contrats, du régime général et de la preuve des obligations",
                civil(2016, 10, 1),
                "ordonnance n° 2016-131 du 10 février 2016",
            ),
            (
                "DECRET",
                "LEGITEXT000038531569",
                "Décret n° 2019-536 du 29 mai 2019 pris pour l'application de la loi n° 2018-493 du 20 juin 2018 relative à la protection des données personnelles",
                civil(2019, 6, 1),
                "décret n° 2019-536 du 29 mai 2019",
            ),
            (
                "LOI",
                "LEGITEXT000005789847",
                "Loi n° 2004-575 du 21 juin 2004 pour la confiance dans l'économie numérique",
                civil(2004, 6, 22),
                "loi n° 2004-575 du 21 juin 2004",
            ),
        ];
        for (nature, id, title, in_force, cited) in cases {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![loda_hit(id, nature, title, Some(in_force))]));
            let resolution = resolve(&corpus, cited).await;
            assert_eq!(status(&resolution), CheckStatus::Verified, "{cited}");
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High), "{cited}");
            assert_eq!(resolution.outcome.note(Proof::Production), None, "{cited}");
        }
    }

    /// Jumeau « vrai positif conservé » : une date de signature fausse reste un écart, et l'écart
    /// cite la date du titre, jamais la date d'entrée en vigueur.
    #[tokio::test]
    async fn a_wrong_signature_date_is_still_a_mismatch_naming_the_title_date() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        let resolution = resolve(&corpus, "loi n° 2016-1321 du 9 octobre 2016").await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::Mismatch {
                field: Field::Date,
                cited: "2016-10-09".to_owned(),
                actual: "2016-10-07".to_owned()
            })
        );
    }

    /// Le résultat ne dépend pas de `hit.date` : absente ou différente, la signature décide.
    #[tokio::test]
    async fn the_hit_date_never_decides() {
        for date in [None, Some(civil(2016, 10, 7)), Some(civil(1999, 1, 1))] {
            let mut found = law_hit();
            found.date = date;
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![found.clone()]));
            let resolution = resolve(&corpus, "loi n° 2016-1321 du 7 octobre 2016").await;
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High), "{date:?}");
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![found]));
            let resolution = resolve(&corpus, "loi n° 2016-1321 du 8 octobre 2016").await;
            assert_eq!(status(&resolution), CheckStatus::Invalid, "{date:?}");
        }
    }

    /// Titre absent, sans numéro ou sans date : rien n'a été comparé, confiance moyenne.
    #[tokio::test]
    async fn an_unreadable_title_is_exact_with_medium_confidence() {
        for title in [
            None,
            Some("Loi relative à la République numérique"),
            Some("LOI n° 2016-1321 pour une République numérique"),
            Some("Loi n° 2015-990 du 6 août 2015 pour la croissance"),
        ] {
            let mut found = law_hit();
            found.title = title.map(str::to_owned);
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![found]));
            let resolution = resolve(&corpus, "loi n° 2016-1321 du 7 octobre 2016").await;
            assert_eq!(status(&resolution), CheckStatus::Verified, "{title:?}");
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium), "{title:?}");
        }
    }

    /// Les deux repros de ground_truth-1 sans « n° » (si la grammaire les lit) et sans date.
    #[tokio::test]
    async fn a_pre_2000_law_without_date_is_found_with_medium_confidence() {
        for (cited, number, id, title) in [
            (
                "loi n° 89-462",
                "89-462",
                "LEGITEXT000006069108",
                "Loi n° 89-462 du 6 juillet 1989 tendant à améliorer les rapports locatifs",
            ),
            (
                "loi n° 78-17",
                "78-17",
                "LEGITEXT000006068624",
                "Loi n° 78-17 du 6 janvier 1978 relative à l'informatique, aux fichiers et aux libertés",
            ),
        ] {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![loda_hit(id, "LOI", title, None)]));
            let resolution = resolve(&corpus, cited).await;
            assert_eq!(record_id(&resolution).as_deref(), Some(id), "{cited}");
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium), "{cited}");
            assert_eq!(
                corpus.seen_requests(),
                vec![find_request(Fond::Loda, NumberKind::Text, number)],
                "{cited}"
            );
        }
    }

    #[tokio::test]
    async fn a_text_search_keeps_only_legal_texts_and_reports_a_failure() {
        let unconfirmed = unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" });
        // Un hit du Journal officiel n'est pas un texte LEGI.
        let mut journal = law_hit();
        journal.id = DocumentId::parse("JORFTEXT000033202746").unwrap();
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![journal.clone()]));
        let resolution = resolve_with(&corpus, &codes(), &text_item(None), None).await;
        assert_eq!(resolution.outcome, unconfirmed);
        // Mêlé à un texte LEGI, il est écarté : le texte restant est seul.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![journal, law_hit()]));
        let resolution = resolve_with(&corpus, &codes(), &text_item(None), None).await;
        assert_eq!(record_id(&resolution).as_deref(), Some("LEGITEXT000033202746"));
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Err(upstream()));
        let resolution = resolve_with(&corpus, &codes(), &text_item(None), None).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
    }

    #[tokio::test]
    async fn a_text_without_a_number_is_not_searched() {
        let corpus = FakeCorpus::new();
        let codes = codes();
        let step = resolver(&corpus, &codes).text(&text_cite(TextNature::Loi, None, None)).await;
        assert_eq!(step.into_resolution().outcome, unresolvable_outcome(Note::NumberlessText));
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn an_article_of_a_text_uses_the_cited_date_or_gives_up() {
        let cited_article = |at_date| {
            standalone(CitationRef::TextArticle {
                text: Some(text_cite(
                    TextNature::Loi,
                    Some((2016, 1321)),
                    Some(civil(2016, 10, 7)),
                )),
                article: art("6"),
                at_date,
            })
        };
        let on = civil(2018, 1, 1);
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Ok(article(Some("6"))));
        let resolution = resolve_with(&corpus, &codes(), &cited_article(Some(on)), None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            corpus.seen_requests()[1],
            PortRequest::FindArticle(
                LegiTextId::parse("LEGITEXT000033202746").unwrap(),
                "6".to_owned(),
                ArticleAt::On(VersionDate::try_from(on).unwrap())
            )
        );

        let corpus = FakeCorpus::new();
        let resolution =
            resolve_with(&corpus, &codes(), &cited_article(Some(civil(1400, 1, 1))), None).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::NotSupported { what: "date out of range" })
        );
        assert_eq!(corpus.calls(), 0);

        // Le texte lui-même introuvable : l'issue du texte est rendue telle quelle.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let resolution = resolve_with(&corpus, &codes(), &cited_article(None), None).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" })
        );
        assert_eq!(corpus.calls_of("find_article"), 0);
    }

    // ----------------------------------------------------------------------------------------
    // Articles de code
    // ----------------------------------------------------------------------------------------

    #[test]
    fn the_version_date_comes_from_the_qualifier_then_the_citation_then_the_caller() {
        let explicit =
            |version, cited, tool| Resolver::<FakeCorpus>::explicit_date(version, cited, tool);
        let tool = VersionDate::parse("2022-01-01").unwrap();
        let version = |date: CivilDate| VersionDate::try_from(date).unwrap();
        let (qualified, cited) = (civil(2020, 1, 1), civil(2021, 1, 1));

        let in_force_at = VersionQualifier::EnVigueurAu(qualified);
        assert_eq!(
            explicit(Some(&in_force_at), Some(cited), Some(tool)),
            Ok(Some(version(qualified)))
        );
        let wording = VersionQualifier::RedactionEnVigueur(Some(qualified));
        assert_eq!(explicit(Some(&wording), Some(cited), Some(tool)), Ok(Some(version(qualified))));

        let newer = VersionQualifier::Nouveau;
        let wording_in_force = VersionQualifier::RedactionEnVigueur(None);
        for open in [Some(&newer), Some(&wording_in_force), None] {
            assert_eq!(explicit(open, Some(cited), Some(tool)), Ok(Some(version(cited))));
            assert_eq!(explicit(open, None, Some(tool)), Ok(Some(tool)));
            assert_eq!(explicit(open, None, None), Ok(None));
        }

        let amending = Box::new(text_cite(TextNature::Loi, Some((2016, 1321)), None));
        let unknown = [
            VersionQualifier::Ancien,
            VersionQualifier::RedactionApplicableAuLitige,
            VersionQualifier::RedactionApplicableDateDesFaits,
            VersionQualifier::RedactionIssueDe(amending.clone()),
            VersionQualifier::RedactionAnterieureA(amending),
        ];
        for qualifier in &unknown {
            assert_eq!(
                explicit(Some(qualifier), Some(cited), Some(tool)),
                Err("version date unknown"),
                "{qualifier:?}"
            );
        }
        assert_eq!(explicit(None, Some(civil(1400, 1, 1)), None), Err("date out of range"));
        assert_eq!(
            explicit(Some(&VersionQualifier::EnVigueurAu(civil(1400, 1, 1))), None, None),
            Err("date out of range")
        );
    }

    /// U01-N : sans date, la note conseille d'en donner une ; avec une date explicite, y compris
    /// celle du jour de Paris, elle conseille d'en essayer une autre (jamais « retry »).
    #[tokio::test]
    async fn a_dated_absence_says_try_another_date_and_an_undated_one_says_retry_with_a_date() {
        let item = first("article 9 du code civil");
        let head = "Code civil has no article 9 in force on";
        let later = "The article may exist in an earlier or later version;";
        let cases = [
            (None, "2026-10-29", "retry with a date."),
            (Some("2020-01-01"), "2020-01-01", "try another date."),
            (Some("2026-10-29"), "2026-10-29", "try another date."),
        ];
        for (given, shown, advice) in cases {
            let corpus = FakeCorpus::new();
            corpus.push_find_article(Err(not_found()));
            let at = given.map(|raw| VersionDate::parse(raw).unwrap());
            let resolution = resolve_with(&corpus, &codes(), &item, at).await;
            assert_eq!(status(&resolution), CheckStatus::NotFound, "{given:?}");
            assert_eq!(note(&resolution), format!("{head} {shown}. {later} {advice}"), "{given:?}");
        }
    }

    /// U01-N, garde : l'adapter refait son repli pour chaque variante de clé, le port est donc
    /// interrogé une fois par variante (« 1er » puis « 1 »).
    #[tokio::test]
    async fn a_dated_absence_with_two_key_variants_asks_the_port_once_per_variant() {
        let item = first("article 1er du code civil");
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(not_found()));
        corpus.push_find_article(Err(not_found()));
        let at = Some(VersionDate::parse("2020-01-01").unwrap());
        let resolution = resolve_with(&corpus, &codes(), &item, at).await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert_eq!(corpus.calls(), 2);
        assert_eq!(corpus.calls_of("find_article"), 2);
        let asked = corpus.seen_requests();
        for (request, num) in asked.iter().zip(["1er", "1"]) {
            assert!(format!("{request:?}").contains(&format!("{num:?}")), "{request:?} / {num}");
        }
    }

    #[tokio::test]
    async fn a_code_cited_by_a_title_outside_the_dictionary_is_searched_by_its_listed_id() {
        let item = code_item(CodeRef::Unknown("code civil".to_owned()), art("9"));
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(not_found()));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(
            corpus.seen_requests(),
            vec![PortRequest::FindArticle(
                LegiTextId::parse(CIVIL).unwrap(),
                "9".to_owned(),
                ArticleAt::Today(today())
            )]
        );
        // L'absence est prouvée ; la note nomme le code par son identifiant listé.
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::NotInForce {
                code: CIVIL.to_owned(),
                num: "9".to_owned(),
                date: today(),
                date_given: false
            })
        );

        let unlisted = code_item(CodeRef::Unknown("code de la voirie".to_owned()), art("9"));
        let corpus = FakeCorpus::new();
        let resolution = resolve_with(&corpus, &codes(), &unlisted, None).await;
        assert_eq!(resolution.outcome, unresolvable_outcome(Note::CodeNotListed));
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn an_article_without_a_code_to_read_is_ambiguous() {
        let corpus = FakeCorpus::new();
        let codes = codes();
        for code in [CodeRef::Missing, CodeRef::Anaphora(Anaphora::Dudit)] {
            let resolution =
                resolver(&corpus, &codes).code_article(&code, &art("12").num, None, None).await;
            assert_eq!(
                resolution.outcome,
                ambiguous_outcome(Note::MissingTarget { num: "12".to_owned() }),
                "{code:?}"
            );
        }
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn a_failing_article_search_is_reported_and_the_sigle_reading_does_not_hide_it() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(upstream()));
        let resolution = resolve(&corpus, "article 9 du code civil").await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));

        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(upstream()));
        let resolution = resolve(&corpus, "article 121-3 CP").await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
    }

    /// Article d'un code, d'identifiant propre à `n`.
    fn numbered(n: u32, num: &str) -> ArticleText {
        ArticleText {
            article_id: ArticleId::parse(&format!("LEGIARTI{n:012}")).unwrap(),
            ..article(Some(num))
        }
    }

    fn find_civil(num: &str) -> PortRequest {
        PortRequest::FindArticle(
            LegiTextId::parse(CIVIL).unwrap(),
            num.to_owned(),
            ArticleAt::Today(today()),
        )
    }

    /// L2-07 (verify_citations-9, gap3-7) : les deux bornes d'une plage sont lues ; la plage est
    /// vérifiée de confiance moyenne, avec la note qui dit que le milieu n'est pas lu.
    #[tokio::test]
    async fn a_range_resolves_both_ends_and_says_so() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(numbered(1, "1240")));
        corpus.push_find_article(Ok(numbered(2, "1244")));
        let resolution = resolve(&corpus, "articles 1240 à 1244 du code civil").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        assert_eq!(resolution.outcome.note(Proof::Production), Some(Note::RangeEndpointsOnly));
        assert_eq!(record_id(&resolution).as_deref(), Some("LEGIARTI000000000001"));
        assert_eq!(resolution.official, None, "pas de comparaison d'extrait sur une plage");
        assert_eq!(corpus.seen_requests(), vec![find_civil("1240"), find_civil("1244")]);
    }

    /// Une plage lue avec le code par défaut d'un sigle ambigu : les deux bornes sont lues, la note
    /// dit à la fois la lecture du sigle et que le milieu de la plage n'est pas lu.
    #[tokio::test]
    async fn a_range_with_an_ambiguous_sigle_says_both_the_reading_and_the_range() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(numbered(1, "121-3")));
        corpus.push_find_article(Ok(numbered(2, "121-5")));
        let resolution = resolve(&corpus, "articles 121-3 à 121-5 CP").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(
            note(&resolution),
            "Read 'CP' as Code pénal. Only the first and last articles of the range were checked."
        );
        assert_eq!(corpus.calls_of("find_article"), 2);
    }

    #[tokio::test]
    async fn a_range_whose_last_article_does_not_exist_is_not_verified() {
        for proof in [Proof::Production, Proof::Sandbox, Proof::Snapshot] {
            let corpus = FakeCorpus::new();
            corpus.push_find_article(Ok(numbered(1, "1240")));
            corpus.push_find_article(Err(not_found()));
            let resolution = resolve(&corpus, "articles 1240 à 9999 du code civil").await;
            assert_eq!(
                resolution.outcome,
                ambiguous_outcome(Note::RangeEndNotFound { num: "9999".to_owned() })
            );
            assert_eq!(resolution.outcome.status(proof), CheckStatus::Ambiguous, "{proof:?}");
            assert_eq!(resolution.official, None);
            assert_eq!(corpus.seen_requests(), vec![find_civil("1240"), find_civil("9999")]);
        }
    }

    #[tokio::test]
    async fn a_range_whose_first_article_is_missing_makes_a_single_call() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(not_found()));
        let resolution = resolve(&corpus, "articles 9998 à 9999 du code civil").await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert_eq!(corpus.seen_requests(), vec![find_civil("9998")]);

        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(upstream()));
        let resolution = resolve(&corpus, "articles 1240 à 1244 du code civil").await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
        assert_eq!(corpus.calls_of("find_article"), 1);
    }

    /// La seconde borne garde son issue quand ce n'est pas une absence : écart de numéro, échec
    /// amont.
    #[tokio::test]
    async fn a_range_end_that_is_not_absent_keeps_its_own_outcome() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(numbered(1, "1240")));
        corpus.push_find_article(Ok(numbered(2, "1245")));
        let resolution = resolve(&corpus, "articles 1240 à 1244 du code civil").await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert_eq!(
            note(&resolution),
            "Cited article number 1244 differs from the official record (1245)."
        );
        assert_eq!(resolution.official, None);

        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(numbered(1, "1240")));
        corpus.push_find_article(Err(upstream()));
        let resolution = resolve(&corpus, "articles 1240 à 1244 du code civil").await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
    }

    /// Jumeau de « plage » : un article seul garde la confiance haute et son extrait ; une liste
    /// (« 1240 et 1241 ») n'est pas une plage.
    #[tokio::test]
    async fn a_single_article_and_a_list_are_not_ranges() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(numbered(1, "1240")));
        let resolution = resolve(&corpus, "article 1240 du code civil").await;
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(resolution.official.as_deref(), Some("Texte officiel."));
        assert_eq!(corpus.calls_of("find_article"), 1);

        let items = parse("articles 1240 et 1241 du code civil");
        assert_eq!(items.len(), 2);
        for (item, num) in items.iter().zip(["1240", "1241"]) {
            let corpus = FakeCorpus::new();
            corpus.push_find_article(Ok(numbered(1, num)));
            let resolution = resolve_with(&corpus, &codes(), item, None).await;
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
            assert_eq!(corpus.calls_of("find_article"), 1);
        }
    }

    // ----------------------------------------------------------------------------------------
    // U10 : l'absence d'un article de texte non codifié se prouve par le sommaire
    // ----------------------------------------------------------------------------------------

    const LAW_ID: &str = "LEGITEXT000033202746";
    const LAW_TITLE: &str = "LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique (1)";
    const LAW_REF: &str = "de la loi n° 2016-1321 du 7 octobre 2016";

    fn law_id() -> LegiTextId {
        LegiTextId::parse(LAW_ID).unwrap()
    }

    fn law_article(num: &str) -> String {
        format!("article {num} {LAW_REF}")
    }

    fn toc_article_id(n: u32) -> String {
        format!("LEGIARTI{n:012}")
    }

    /// Article de sommaire brut : rang `n` (identifiant), numéro et état brut.
    fn toc_entry(n: u32, num: &str, etat: Option<&str>) -> ArticleDraft {
        ArticleDraft {
            id: Some(toc_article_id(n)),
            num: Some(num.to_owned()),
            etat: etat.map(str::to_owned),
            ..ArticleDraft::default()
        }
    }

    fn act_of(toc: Toc) -> Act {
        Act { text_id: law_id(), body: TextBody { toc, ..TextBody::default() } }
    }

    /// Loi dont le sommaire à plat porte ces articles.
    fn toc_act(entries: &[ArticleDraft]) -> Act {
        act_of(Toc::build(TocDraft { sections: vec![], articles: entries.to_vec() }).unwrap())
    }

    /// Les `count` premiers numéros d'un sommaire d'articles sans état.
    fn numbered_entries(count: u32) -> Vec<ArticleDraft> {
        (1..=count).map(|n| toc_entry(n, &n.to_string(), None)).collect()
    }

    /// Article modificatif tel que l'amont le rend : ni état ni date.
    fn amending(n: u32, num: Option<&str>) -> ArticleText {
        ArticleText {
            article_id: ArticleId::parse(&toc_article_id(n)).unwrap(),
            num: num.map(str::to_owned),
            etat: None,
            date_debut: None,
            date_fin: None,
            text: LongText::from_plain("A modifié les dispositions suivantes : LOI n° 78-17.")
                .unwrap(),
            ..article(num)
        }
    }

    fn get_act_of(date: VersionDate) -> PortRequest {
        PortRequest::GetAct(law_id(), date)
    }

    fn get_article_of(n: u32) -> PortRequest {
        PortRequest::GetArticle(ArticleId::parse(&toc_article_id(n)).unwrap())
    }

    fn methods(corpus: &FakeCorpus) -> Vec<&'static str> {
        corpus.seen_requests().iter().map(PortRequest::method).collect()
    }

    /// Corpus où la loi est trouvée, l'article manque à `find_article` (trois fois, de quoi couvrir
    /// toutes les variantes de clé), et le sommaire est `entries`.
    fn law_with_toc(entries: &[ArticleDraft]) -> FakeCorpus {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        for _ in 0..3 {
            corpus.push_find_article(Err(not_found()));
        }
        corpus.push_get_act(Ok(toc_act(entries)));
        corpus
    }

    #[tokio::test]
    async fn an_amending_article_listed_in_the_toc_is_verified_with_a_note() {
        let corpus = law_with_toc(&[toc_entry(1, "1", None), toc_entry(2, "2", None)]);
        corpus.push_get_article(Ok(amending(2, Some("2"))));
        let resolution = resolve(&corpus, &law_article("2")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        assert_eq!(record_id(&resolution).as_deref(), Some("LEGIARTI000000000002"));
        let expected = Note::ArticleWithoutVersion {
            title: LAW_TITLE.to_owned(),
            num: "2".to_owned(),
            date: today(),
        };
        assert_eq!(resolution.outcome.note(Proof::Production), Some(expected));
        let text = note(&resolution);
        assert!(
            text.starts_with("No version in force on 2026-10-29: art. 2 of LOI n° 2016-1321"),
            "{text}"
        );
        // La version lue sert de texte officiel : un extrait collé est comparé au texte réel.
        assert_eq!(
            resolution.official.as_deref(),
            Some("A modifié les dispositions suivantes : LOI n° 78-17.")
        );
        assert_eq!(methods(&corpus), ["find_by_number", "find_article", "get_act", "get_article"]);
        let requests = corpus.seen_requests();
        assert_eq!(requests[2], get_act_of(today()));
        assert_eq!(requests[3], get_article_of(2));
    }

    /// Intégration 3b : le sommaire liste « 2 » mais la lecture rend un autre numéro : l'écart
    /// d'`article_found` est rendu tel quel, sans la note de l'article modificatif.
    #[tokio::test]
    async fn a_listed_article_read_under_another_number_is_a_mismatch_not_an_amending_note() {
        let corpus = law_with_toc(&[toc_entry(1, "1", None), toc_entry(2, "2", None)]);
        corpus.push_get_article(Ok(amending(2, Some("3"))));
        let resolution = resolve(&corpus, &law_article("2")).await;
        assert_eq!(status(&resolution), CheckStatus::Invalid);
        assert!(!matches!(
            resolution.outcome.note(Proof::Production),
            Some(Note::ArticleWithoutVersion { .. })
        ));
    }

    #[tokio::test]
    async fn an_article_missing_from_the_toc_stays_not_found_and_names_the_law() {
        let corpus = law_with_toc(&numbered_entries(37));
        let resolution = resolve(&corpus, &law_article("50")).await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert_eq!(
            note(&resolution),
            format!(
                "{LAW_TITLE} has no article 50 in force on 2026-10-29. The article may exist in an earlier or later version; retry with a date."
            )
        );
        assert_eq!(corpus.calls_of("get_act"), 1);
        assert_eq!(corpus.calls_of("get_article"), 0);
    }

    #[tokio::test]
    async fn absence_needs_a_complete_toc() {
        // Un article en double est écarté du sommaire : l'arbre n'est plus complet.
        let mut entries = numbered_entries(3);
        entries.push(toc_entry(1, "9", None));
        assert_eq!(toc_act(&entries).body.toc.dropped(), 1);
        let corpus = law_with_toc(&entries);
        let resolution = resolve(&corpus, &law_article("50")).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" })
        );
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
    }

    #[tokio::test]
    async fn an_unsure_text_reads_the_toc_but_never_proves_absence() {
        // Garde : un texte de confiance moyenne (date non citée) ne prouve jamais l'absence.
        let corpus = law_with_toc(&numbered_entries(5));
        let resolution = resolve(&corpus, "article 50 de la loi n° 2016-1321").await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" })
        );
        assert_eq!(corpus.calls_of("get_act"), 1);

        // Trouvé au sommaire : `verified`, de confiance moyenne.
        let corpus = law_with_toc(&numbered_entries(5));
        corpus.push_get_article(Ok(amending(3, Some("3"))));
        let resolution = resolve(&corpus, "article 3 de la loi n° 2016-1321").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
    }

    /// À une date qui précède la signature du texte, celui-ci n'existait pas : son sommaire (celui
    /// d'aujourd'hui, faute de version ce jour-là) ne fait pas exister l'article. Le jour de la
    /// signature, il est lu comme avant.
    #[tokio::test]
    async fn an_amending_article_cited_before_its_law_was_signed_is_not_verified() {
        let before = Some(VersionDate::parse("2000-01-01").unwrap());
        let corpus = law_with_toc(&[toc_entry(1, "1", None)]);
        corpus.push_get_article(Ok(amending(1, Some("1"))));
        let resolution = resolve_with(&corpus, &codes(), &first(&law_article("1")), before).await;
        assert_ne!(status(&resolution), CheckStatus::Verified);
        assert_eq!((corpus.calls_of("get_act"), corpus.calls_of("get_article")), (0, 0));

        let signed = Some(VersionDate::parse("2016-10-07").unwrap());
        let corpus = law_with_toc(&[toc_entry(1, "1", None)]);
        corpus.push_get_article(Ok(amending(1, Some("1"))));
        let resolution = resolve_with(&corpus, &codes(), &first(&law_article("1")), signed).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
    }

    #[tokio::test]
    async fn the_cited_1er_matches_a_toc_num_1() {
        let corpus = law_with_toc(&[toc_entry(1, "1", None)]);
        corpus.push_get_article(Ok(amending(1, Some("1"))));
        let resolution = resolve(&corpus, &law_article("1er")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        let find = |num: &str| {
            PortRequest::FindArticle(law_id(), num.to_owned(), ArticleAt::Today(today()))
        };
        assert_eq!(
            corpus.seen_requests()[1..],
            [find("1er"), find("1"), get_act_of(today()), get_article_of(1)]
        );
    }

    /// Revue finale (U10) : le sommaire apparie « 1er » à une citation « 1 » ; l'article lu porte
    /// alors le numéro « 1er », et la comparaison de `article_found` doit admettre la même
    /// équivalence (jamais un faux `invalid`), qu'il soit modificatif ou en vigueur.
    #[tokio::test]
    async fn a_toc_read_article_numbered_1er_verifies_a_cited_1() {
        for read in
            [amending(1, Some("1er")), ArticleText { num: Some("1er".into()), ..article(None) }]
        {
            for cited in ["1", "1er"] {
                let corpus = law_with_toc(&[toc_entry(1, "1er", None)]);
                corpus.push_get_article(Ok(read.clone()));
                let resolution = resolve(&corpus, &law_article(cited)).await;
                assert_eq!(status(&resolution), CheckStatus::Verified, "{cited:?} / {read:?}");
            }
        }
    }

    #[test]
    fn article_found_accepts_1_and_1er_in_both_directions_and_nothing_wider() {
        let at = ArticleAt::Today(today());
        let cases = [
            ("1er", vec!["1"], CheckStatus::Verified),
            ("1", vec!["1er", "1"], CheckStatus::Verified),
            ("1", vec!["1"], CheckStatus::Verified),
            ("1er", vec!["10"], CheckStatus::Invalid),
            ("1er", vec!["11"], CheckStatus::Invalid),
            ("1er", vec!["1 bis"], CheckStatus::Invalid),
            ("1 bis", vec!["1"], CheckStatus::Invalid),
            ("1er bis", vec!["1"], CheckStatus::Invalid),
            ("10", vec!["1"], CheckStatus::Invalid),
            ("102", vec!["10-2"], CheckStatus::Invalid),
            // Le suffixe « er » n'est retiré qu'après un chiffre (revue finale).
            ("1 ter", vec!["1 t"], CheckStatus::Invalid),
            ("1 quater", vec!["1 quat"], CheckStatus::Invalid),
            ("Aer", vec!["A"], CheckStatus::Invalid),
            ("1ER", vec!["1"], CheckStatus::Verified),
        ];
        for (actual, cited, expected) in cases {
            let variants: Vec<String> = cited.iter().map(|v| (*v).to_owned()).collect();
            let found = article_found(&numbered(1, actual), &variants, at);
            assert_eq!(status(&found), expected, "lu {actual:?} cité {cited:?}");
            let amended = amending_found(
                &ArticleText { etat: None, date_debut: None, ..numbered(1, actual) },
                &variants,
                at,
                "Loi",
                &"1".parse::<ArticleNum>().unwrap(),
            );
            assert_eq!(status(&amended), expected, "modificatif lu {actual:?} cité {cited:?}");
        }
    }

    #[tokio::test]
    async fn an_article_in_a_nested_section_is_found() {
        let leaf = SectionDraft {
            id: Some("LEGISCTA000000000002".to_owned()),
            title: Some("Chapitre Ier".to_owned()),
            articles: vec![toc_entry(7, "7", None)],
            ..SectionDraft::default()
        };
        let root = SectionDraft {
            id: Some("LEGISCTA000000000001".to_owned()),
            title: Some("Titre Ier".to_owned()),
            sections: vec![leaf],
            articles: vec![toc_entry(1, "1", None)],
            ..SectionDraft::default()
        };
        let toc = Toc::build(TocDraft { sections: vec![root], articles: vec![] }).unwrap();
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Ok(act_of(toc)));
        corpus.push_get_article(Ok(amending(7, Some("7"))));
        let resolution = resolve(&corpus, &law_article("7")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(record_id(&resolution).as_deref(), Some("LEGIARTI000000000007"));
    }

    /// Un seul article au sommaire (numéro `toc_num`), cité sous le numéro `cited` : `verified`
    /// s'il est lu, `not_found` sinon. La version lue ne porte pas de numéro : aucun écart n'est
    /// possible, seul l'appariement du sommaire décide.
    async fn toc_decides(toc_num: &str, cited: &str) -> CheckStatus {
        let corpus = law_with_toc(&[toc_entry(1, toc_num, None)]);
        corpus.push_get_article(Ok(amending(1, None)));
        status(&resolve(&corpus, &law_article(cited)).await)
    }

    #[tokio::test]
    async fn toc_num_er_suffix_and_duplicate_numbers() {
        let cases = [
            // « er » du sommaire ou de la citation : le même article.
            ("1er", "1", CheckStatus::Verified),
            ("1er", "1er", CheckStatus::Verified),
            ("1", "1er", CheckStatus::Verified),
            // Un suffixe latin, un numéro composé : jamais le même article.
            ("1 bis", "1", CheckStatus::NotFound),
            ("1", "1 bis", CheckStatus::NotFound),
            ("102", "102-1", CheckStatus::NotFound),
            ("102-1", "102", CheckStatus::NotFound),
            ("102-1", "102-1", CheckStatus::Verified),
            ("10-2", "102", CheckStatus::NotFound),
            ("102", "10-2", CheckStatus::NotFound),
            ("1 bis", "1 bis", CheckStatus::Verified),
            ("Unique", "unique", CheckStatus::Verified),
        ];
        for (toc_num, cited, expected) in cases {
            assert_eq!(toc_decides(toc_num, cited).await, expected, "{toc_num:?} cité {cited:?}");
        }
    }

    #[tokio::test]
    async fn two_toc_articles_with_the_same_number_pick_the_covering_one() {
        for entries in [
            vec![toc_entry(10, "5", Some("ABROGE")), toc_entry(11, "5", Some("VIGUEUR"))],
            vec![toc_entry(11, "5", Some("VIGUEUR")), toc_entry(10, "5", Some("ABROGE"))],
        ] {
            let corpus = law_with_toc(&entries);
            corpus.push_get_article(Ok(ArticleText {
                article_id: ArticleId::parse(&toc_article_id(11)).unwrap(),
                ..article(Some("5"))
            }));
            let resolution = resolve(&corpus, &law_article("5")).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
            assert_eq!(corpus.seen_requests().last(), Some(&get_article_of(11)));
        }
    }

    #[tokio::test]
    async fn a_toc_with_dropped_entries_still_finds_a_present_article() {
        let mut entries = numbered_entries(3);
        entries.push(toc_entry(1, "9", None));
        assert_eq!(toc_act(&entries).body.toc.dropped(), 1);
        let corpus = law_with_toc(&entries);
        corpus.push_get_article(Ok(amending(2, Some("2"))));
        let resolution = resolve(&corpus, &law_article("2")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
    }

    /// Sommaire fixe : un article cité est trouvé si et seulement si son numéro replié y figure.
    #[tokio::test]
    async fn toc_membership_decides_not_found() {
        let in_toc = ["1", "2", "2 bis", "3", "36", "37", "Unique"];
        let entries: Vec<ArticleDraft> =
            in_toc.iter().zip(1_u32..).map(|(num, n)| toc_entry(n, num, None)).collect();
        let present = ["1", "1er", "2", "2 bis", "3", "36", "37", "unique"];
        let absent = [
            "2 ter", "2-1", "4", "10", "11", "12", "20", "21", "35", "38", "50", "100", "999",
            "1 bis", "3 bis", "36 bis", "37-1", "13", "14", "15", "16", "17", "18", "19", "22",
            "23", "24", "25", "26", "27", "28", "29",
        ];
        assert_eq!(present.len() + absent.len(), 40);
        for (num, expected) in present
            .iter()
            .map(|num| (num, CheckStatus::Verified))
            .chain(absent.iter().map(|num| (num, CheckStatus::NotFound)))
        {
            let corpus = law_with_toc(&entries);
            corpus.push_get_article(Ok(amending(1, None)));
            let resolution = resolve(&corpus, &law_article(num)).await;
            assert_eq!(status(&resolution), expected, "article {num}");
        }
    }

    #[tokio::test]
    async fn toc_membership_uses_the_real_number_lists() {
        // Loi de 37 articles (loi 2018-493) : 1 à 37 trouvés, 38 à 60 non.
        let thirty_seven = numbered_entries(37);
        for n in 1_u32..=60 {
            let corpus = law_with_toc(&thirty_seven);
            corpus.push_get_article(Ok(amending(1, None)));
            let expected = if n <= 37 { CheckStatus::Verified } else { CheckStatus::NotFound };
            let resolution = resolve(&corpus, &law_article(&n.to_string())).await;
            assert_eq!(status(&resolution), expected, "article {n}");
        }
        // Loi de 113 articles avec un 102-1 : « 102 » et « 102-1 » trouvés, « 102-2 » et 114 non.
        let mut hundred_thirteen = numbered_entries(113);
        hundred_thirteen.push(toc_entry(500, "102-1", None));
        for (cited, expected) in [
            ("102", CheckStatus::Verified),
            ("102-1", CheckStatus::Verified),
            ("102-2", CheckStatus::NotFound),
            ("113", CheckStatus::Verified),
            ("114", CheckStatus::NotFound),
        ] {
            let corpus = law_with_toc(&hundred_thirteen);
            corpus.push_get_article(Ok(amending(1, None)));
            let resolution = resolve(&corpus, &law_article(cited)).await;
            assert_eq!(status(&resolution), expected, "article {cited}");
        }
        // Un texte à article unique.
        let corpus = law_with_toc(&[toc_entry(1, "Unique", None)]);
        corpus.push_get_article(Ok(amending(1, None)));
        let resolution = resolve(&corpus, &law_article("unique")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
    }

    #[tokio::test]
    async fn a_toc_article_in_force_on_the_date_is_verified_high() {
        let corpus = law_with_toc(&[toc_entry(6, "6", Some("VIGUEUR"))]);
        corpus.push_get_article(Ok(ArticleText {
            article_id: ArticleId::parse(&toc_article_id(6)).unwrap(),
            ..article(Some("6"))
        }));
        let resolution = resolve(&corpus, &law_article("6")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::VersionSince(civil(2016, 10, 1)))
        );
        assert_eq!(resolution.official.as_deref(), Some("Texte officiel."));
    }

    #[tokio::test]
    async fn a_toc_version_of_a_past_date_that_covers_it_is_high_with_the_not_current_note() {
        let day = VersionDate::parse("2018-01-01").unwrap();
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Ok(toc_act(&[toc_entry(6, "6", Some("MODIFIE"))])));
        corpus.push_get_article(Ok(ArticleText {
            article_id: ArticleId::parse(&toc_article_id(6)).unwrap(),
            etat: Some(LegalStatus::Modifie),
            date_fin: Some(civil(2019, 5, 1)),
            ..article(Some("6"))
        }));
        let item = first(&law_article("6"));
        let resolution = resolve_with(&corpus, &codes(), &item, Some(day)).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::NotCurrentVersion {
                on: day,
                etat: "MODIFIE",
                ended: Some(civil(2019, 5, 1))
            })
        );
        assert_eq!(corpus.seen_requests()[2], get_act_of(day));
    }

    /// Fenêtre de couverture d'une version lue au sommaire : `debut <= jour < fin`, début compris,
    /// fin exclue (même table que la parité avec la fenêtre du DILA, `map.rs`). Le début absent est
    /// hors parité : état en vigueur sans dates couvre, `VIGUEUR_DIFF` ne couvre pas.
    #[tokio::test]
    async fn a_toc_version_window_is_debut_inclusive_fin_exclusive() {
        // (début, fin, état, couvre le 2026-10-29)
        let rows = [
            (Some(civil(2026, 10, 29)), None, LegalStatus::Vigueur, true),
            (Some(civil(2026, 10, 30)), None, LegalStatus::Vigueur, false),
            (Some(civil(2026, 10, 28)), Some(civil(2026, 10, 29)), LegalStatus::Vigueur, false),
            (Some(civil(2026, 10, 28)), Some(civil(2026, 10, 30)), LegalStatus::Vigueur, true),
            (Some(civil(2020, 1, 1)), None, LegalStatus::Vigueur, true),
            (Some(civil(2020, 1, 1)), Some(civil(2021, 1, 1)), LegalStatus::Vigueur, false),
            (None, None, LegalStatus::Vigueur, true),
            (None, None, LegalStatus::VigueurDifferee, false),
        ];
        for (start, end, etat, covers) in rows {
            let corpus = law_with_toc(&[toc_entry(6, "6", Some("VIGUEUR"))]);
            corpus.push_get_article(Ok(ArticleText {
                article_id: ArticleId::parse(&toc_article_id(6)).unwrap(),
                etat: Some(etat.clone()),
                date_debut: start,
                date_fin: end,
                ..article(Some("6"))
            }));
            let resolution = resolve(&corpus, &law_article("6")).await;
            let expected = if covers { CheckStatus::Verified } else { CheckStatus::NotFound };
            assert_eq!(status(&resolution), expected, "{start:?} {end:?} {etat:?}");
            if covers {
                assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
            }
        }
    }

    #[tokio::test]
    async fn a_text_without_a_version_on_the_date_falls_back_to_todays_toc() {
        let day = VersionDate::parse("2018-06-21").unwrap();
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Err(not_found()));
        corpus.push_get_act(Ok(toc_act(&[toc_entry(1, "1", None)])));
        corpus.push_get_article(Ok(amending(1, Some("1"))));
        let item = first(&law_article("1"));
        let resolution = resolve_with(&corpus, &codes(), &item, Some(day)).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        let requests = corpus.seen_requests();
        assert_eq!(requests[2], get_act_of(day));
        assert_eq!(requests[3], get_act_of(today()));
        assert_eq!(requests[4], get_article_of(1));
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::ArticleWithoutVersion {
                title: LAW_TITLE.to_owned(),
                num: "1".to_owned(),
                date: day
            })
        );
    }

    #[tokio::test]
    async fn get_act_not_found_on_the_final_try_is_unresolvable_never_not_found() {
        type Case = (Vec<CorpusError>, Option<VersionDate>, Outcome, usize);
        let past = VersionDate::parse("2018-06-21").unwrap();
        let confirm = || unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" });
        let rate = || CorpusError::RateLimited { retry_after: None };
        let cases: Vec<Case> = vec![
            // Aujourd'hui : un seul essai ; un jour passé : le sommaire d'aujourd'hui en repli.
            (vec![not_found()], None, confirm(), 1),
            (vec![not_found(), not_found()], Some(past), confirm(), 2),
            (vec![upstream()], None, Outcome::Failed(upstream()), 1),
            (vec![upstream()], Some(past), Outcome::Failed(upstream()), 1),
            (vec![rate()], None, Outcome::Failed(rate()), 1),
            (vec![CorpusError::Timeout], None, Outcome::Failed(CorpusError::Timeout), 1),
            (vec![CorpusError::TooLarge { detail: "16 MiB".to_owned() }], None, confirm(), 1),
            (vec![CorpusError::Decode { detail: "json".to_owned() }], None, confirm(), 1),
        ];
        for (answers, date, expected, reads) in cases {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![law_hit()]));
            corpus.push_find_article(Err(not_found()));
            for answer in &answers {
                corpus.push_get_act(Err(answer.clone()));
            }
            let item = first(&law_article("50"));
            let resolution = resolve_with(&corpus, &codes(), &item, date).await;
            assert_eq!(resolution.outcome, expected, "{answers:?} {date:?}");
            assert_eq!(corpus.calls_of("get_act"), reads, "{answers:?} {date:?}");
            assert_eq!(corpus.calls_of("get_article"), 0);
        }
    }

    #[tokio::test]
    async fn an_unreadable_listed_article_is_unresolvable() {
        let corpus = law_with_toc(&[toc_entry(1, "1", None)]);
        corpus.push_get_article(Err(not_found()));
        let resolution = resolve(&corpus, &law_article("1")).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" })
        );
        let corpus = law_with_toc(&[toc_entry(1, "1", None)]);
        corpus.push_get_article(Err(upstream()));
        let resolution = resolve(&corpus, &law_article("1")).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
    }

    #[tokio::test]
    async fn a_made_up_article_of_a_toocommon_big_law_toc_is_unresolvable_with_the_wanted_wording()
    {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Err(CorpusError::TooLarge { detail: "16 MiB".to_owned() }));
        let resolution = resolve(&corpus, &law_article("9999")).await;
        assert_eq!(status(&resolution), CheckStatus::Unresolvable);
        assert_eq!(
            note(&resolution),
            "Could not confirm existence: nothing was found in LODA, which does not prove that it does not exist."
        );
    }

    #[tokio::test]
    async fn a_range_keeps_the_amending_note() {
        let corpus = law_with_toc(&numbered_entries(3));
        corpus.push_get_article(Ok(amending(1, Some("1"))));
        corpus.push_get_article(Ok(amending(3, Some("3"))));
        let resolution = resolve(&corpus, &format!("articles 1 à 3 {LAW_REF}")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        let text = note(&resolution);
        assert!(text.starts_with("No version in force on 2026-10-29: art. 1 of"), "{text}");
        assert!(
            text.ends_with("Only the first and last articles of the range were checked."),
            "{text}"
        );
        assert!(text.chars().count() <= 200, "{text}");
        // Le sommaire est lu une fois pour les deux bornes.
        assert_eq!(corpus.calls_of("get_act"), 1);

        // Borne finale absente du sommaire : `ambiguous`.
        let corpus = law_with_toc(&numbered_entries(3));
        corpus.push_get_article(Ok(amending(1, Some("1"))));
        let resolution = resolve(&corpus, &format!("articles 1 à 40 {LAW_REF}")).await;
        assert_eq!(status(&resolution), CheckStatus::Ambiguous);
        assert!(note(&resolution).contains("its last, article 40, was not found"));
    }

    #[tokio::test]
    async fn a_list_and_a_mixed_range_of_amending_articles() {
        // Plage « 32 à 36 » : le début est un article de fond, la fin un article modificatif.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Ok(numbered(32, "32")));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Ok(toc_act(&[toc_entry(36, "36", None)])));
        corpus.push_get_article(Ok(amending(36, Some("36"))));
        let resolution = resolve(&corpus, &format!("articles 32 à 36 {LAW_REF}")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        assert_eq!(resolution.outcome.note(Proof::Production), Some(Note::RangeEndpointsOnly));

        // Plage « 1 à 36 » : les deux bornes sont modificatives, la note de la première reste en tête.
        let corpus = law_with_toc(&[toc_entry(1, "1", None), toc_entry(36, "36", None)]);
        corpus.push_get_article(Ok(amending(1, Some("1"))));
        corpus.push_get_article(Ok(amending(36, Some("36"))));
        let resolution = resolve(&corpus, &format!("articles 1 à 36 {LAW_REF}")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        let text = note(&resolution);
        assert!(text.starts_with("No version in force on 2026-10-29: art. 1 of"), "{text}");
        assert!(text.ends_with("were checked."), "{text}");
    }

    // ---- gardes : cas qui marchent en 1.1.0 et ne changent pas ----

    #[tokio::test]
    async fn a_repealed_toc_article_stays_not_found() {
        let corpus = law_with_toc(&[toc_entry(42, "42", Some("ABROGE"))]);
        let resolution = resolve(&corpus, &law_article("42")).await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        let text = note(&resolution);
        assert!(text.contains("has no article 42 in force on 2026-10-29"), "{text}");
    }

    #[tokio::test]
    async fn an_article_listed_before_its_start_date_is_not_found() {
        let day = VersionDate::parse("2018-06-21").unwrap();
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Ok(toc_act(&[toc_entry(32, "32", Some("VIGUEUR"))])));
        corpus.push_get_article(Ok(ArticleText {
            article_id: ArticleId::parse(&toc_article_id(32)).unwrap(),
            date_debut: Some(civil(2018, 6, 22)),
            ..article(Some("32"))
        }));
        let item = first(&law_article("32"));
        let resolution = resolve_with(&corpus, &codes(), &item, Some(day)).await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert!(note(&resolution).contains("has no article 32 in force on 2018-06-21"));
    }

    #[tokio::test]
    async fn a_range_across_a_repealed_end_is_not_verified() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Ok(numbered(1, "5")));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Ok(toc_act(&[
            toc_entry(5, "5", None),
            toc_entry(51, "5-1", Some("ABROGE")),
        ])));
        let resolution = resolve(&corpus, &format!("articles 5 à 5-1 {LAW_REF}")).await;
        assert_eq!(status(&resolution), CheckStatus::Ambiguous);
        assert!(note(&resolution).contains("its last, article 5-1, was not found"));
    }

    #[tokio::test]
    async fn a_code_article_never_reads_a_toc() {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Err(not_found()));
        let resolution = resolve(&corpus, "article 9999 du code civil").await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert_eq!(corpus.calls_of("get_act"), 0);
        assert_eq!(corpus.calls_of("get_article"), 0);
    }

    #[tokio::test]
    async fn a_code_article_miss_makes_no_toc_call_in_every_proof_mode() {
        let on = VersionDate::parse("2018-01-01").unwrap();
        for proof in [Proof::Production, Proof::Sandbox, Proof::Snapshot] {
            for date in [None, Some(on)] {
                let corpus = FakeCorpus::new();
                corpus.push_find_article(Err(not_found()));
                corpus.push_find_article(Err(not_found()));
                let item = first("article 9999 du code civil");
                let resolution = resolve_with(&corpus, &codes(), &item, date).await;
                let expected = if proof == Proof::Production {
                    CheckStatus::NotFound
                } else {
                    CheckStatus::Unresolvable
                };
                assert_eq!(resolution.outcome.status(proof), expected, "{proof:?} {date:?}");
                assert_eq!(corpus.calls_of("get_act"), 0, "{proof:?} {date:?}");
                assert_eq!(corpus.calls_of("get_article"), 0, "{proof:?} {date:?}");
            }
        }
    }

    #[tokio::test]
    async fn a_found_article_never_reads_the_toc() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![law_hit()]));
        corpus.push_find_article(Ok(article(Some("6"))));
        let resolution = resolve(&corpus, &law_article("6")).await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(corpus.calls_of("get_act"), 0);
        assert_eq!(corpus.calls_of("get_article"), 0);
    }

    /// Plage d'un texte non codifié : le texte est cherché une fois, les deux articles dans ce
    /// texte.
    #[tokio::test]
    async fn a_range_of_a_numbered_text_resolves_the_text_once() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Loda, "LEGITEXT000033202746")]));
        corpus.push_find_article(Ok(numbered(1, "3")));
        corpus.push_find_article(Ok(numbered(2, "5")));
        let resolution = resolve(&corpus, "articles 3 à 5 de la loi n° 2016-1321").await;
        assert_eq!(status(&resolution), CheckStatus::Verified);
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::Medium));
        assert_eq!(resolution.outcome.note(Proof::Production), Some(Note::RangeEndpointsOnly));
        assert_eq!(corpus.calls_of("find_by_number"), 1);
        assert_eq!(corpus.calls_of("find_article"), 2);

        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Loda, "LEGITEXT000033202746")]));
        corpus.push_find_article(Ok(numbered(1, "3")));
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_act(Ok(toc_act(&[toc_entry(1, "3", None)])));
        let resolution = resolve(&corpus, "articles 3 à 99 de la loi n° 2016-1321").await;
        assert_eq!(status(&resolution), CheckStatus::Ambiguous);
        assert_eq!(
            note(&resolution),
            "The first article of the range exists, but its last, article 99, was not found; \
             check the number or the date."
        );
    }

    #[test]
    fn an_article_is_read_from_its_own_family_and_dated_only_for_the_current_version() {
        let kali = ArticleText {
            article_id: ArticleId::parse("KALIARTI000005805295").unwrap(),
            ..article(Some("1"))
        };
        let variants = vec!["1er".to_owned(), "1".to_owned()];
        let current = article_found(&kali, &variants, ArticleAt::Today(today()));
        assert_eq!(record_id(&current).as_deref(), Some("KALIARTI000005805295"));
        assert_eq!(
            current.outcome.note(Proof::Production),
            Some(Note::VersionSince(civil(2016, 10, 1)))
        );
        assert_eq!(current.official.as_deref(), Some("Texte officiel."));
        let past = article_found(&kali, &variants, ArticleAt::On(today()));
        assert_eq!(past.outcome.note(Proof::Production), None);

        let legi = article_found(
            &article(Some("L. 121-3")),
            &["L121-3".to_owned()],
            ArticleAt::On(today()),
        );
        assert_eq!(record_id(&legi).as_deref(), Some("LEGIARTI000006419288"));
        assert_eq!(status(&legi), CheckStatus::Verified);
    }

    /// Version de l'article 779 du CGI lue à une date : l'état et la fin de vigueur de l'API.
    fn dated(etat: Option<LegalStatus>, date_fin: Option<CivilDate>) -> ArticleText {
        ArticleText { etat, date_fin, ..numbered(1, "121-3") }
    }

    /// D-03 : l'article trouvé garde sa période de validité (état, début, fin) à la date du jour
    /// comme à une date passée ; `etat` et bornes sont ceux de l'API, la sentinelle comprise.
    #[test]
    fn an_article_found_keeps_its_validity() {
        let variants = ["121-3".to_owned()];
        let validity_of =
            |resolution: &Resolution| resolution.outcome.record().unwrap().validity.clone();
        // Aujourd'hui : version en vigueur, sans fin.
        let current = article_found(
            &ArticleText { etat: Some(LegalStatus::Vigueur), ..numbered(1, "121-3") },
            &variants,
            ArticleAt::Today(today()),
        );
        assert_eq!(
            validity_of(&current),
            Some(Validity {
                etat: Some(LegalStatus::Vigueur),
                date_debut: Some(civil(2016, 10, 1)),
                date_fin: None,
            })
        );
        // Cas 779 CGI à 2011-06-01 : version MODIFIE du 2010-05-01 au 2011-06-12.
        let past = article_found(
            &ArticleText {
                etat: Some(LegalStatus::Modifie),
                date_debut: Some(civil(2010, 5, 1)),
                date_fin: Some(civil(2011, 6, 12)),
                ..numbered(1, "121-3")
            },
            &variants,
            ArticleAt::On(VersionDate::parse("2011-06-01").unwrap()),
        );
        assert_eq!(
            validity_of(&past),
            Some(Validity {
                etat: Some(LegalStatus::Modifie),
                date_debut: Some(civil(2010, 5, 1)),
                date_fin: Some(civil(2011, 6, 12)),
            })
        );
        // La sentinelle de fin ouverte est gardée telle quelle : c'est la vue qui l'écarte.
        let open = article_found(
            &ArticleText { date_fin: Some(civil(2999, 1, 1)), ..numbered(1, "121-3") },
            &variants,
            ArticleAt::Today(today()),
        );
        assert_eq!(validity_of(&open).unwrap().date_fin, Some(civil(2999, 1, 1)));
        // Un article en écart de numéro porte aussi la validité de la version lue.
        let wrong =
            article_found(&numbered(1, "121-3"), &["9".to_owned()], ArticleAt::Today(today()));
        assert_eq!(status(&wrong), CheckStatus::Invalid);
        assert_eq!(validity_of(&wrong).unwrap().date_debut, Some(civil(2016, 10, 1)));
    }

    /// Jumeau de D-03 : une réponse sans état ni date ne fabrique pas de période vide, et un
    /// document qui n'est pas un article n'en porte jamais.
    #[test]
    fn an_article_without_etat_or_dates_and_the_other_documents_have_no_validity() {
        let bare =
            ArticleText { etat: None, date_debut: None, date_fin: None, ..numbered(1, "121-3") };
        let found = article_found(&bare, &["121-3".to_owned()], ArticleAt::Today(today()));
        assert_eq!(found.outcome.record().unwrap().validity, None);
        // Un résultat de recherche (texte, décision…) n'a pas de période.
        let hit = hit(Fond::Loda, "LEGITEXT000033202746");
        assert_eq!(ResolvedRecord::of(hit.id.clone(), &hit).validity, None);
        // Une seule borne suffit à produire une période.
        let only_end = ArticleText {
            etat: None,
            date_debut: None,
            date_fin: Some(civil(2011, 6, 12)),
            ..numbered(1, "121-3")
        };
        let found = article_found(&only_end, &["121-3".to_owned()], ArticleAt::Today(today()));
        assert_eq!(
            found.outcome.record().unwrap().validity.as_ref().unwrap().date_fin,
            Some(civil(2011, 6, 12))
        );
    }

    /// Un article sans début couvre le jour seulement si son état est en vigueur et qu'il n'a pas
    /// de fin ; une fin présente le range parmi les versions d'ailleurs (mutation vague 3b).
    #[test]
    fn an_article_without_start_covers_only_while_in_force_and_open_ended() {
        let undated = |etat: LegalStatus, date_fin: Option<CivilDate>| ArticleText {
            etat: Some(etat),
            date_debut: None,
            date_fin,
            ..numbered(1, "121-3")
        };
        for etat in [
            LegalStatus::Vigueur,
            LegalStatus::VigueurEtendue,
            LegalStatus::VigueurNonEtendue,
            LegalStatus::AbrogeDiff,
        ] {
            assert_eq!(
                reading_of(&undated(etat.clone(), None), today()),
                Reading::Covers,
                "{etat:?} sans fin"
            );
            assert_eq!(
                reading_of(&undated(etat.clone(), Some(civil(2011, 6, 12))), today()),
                Reading::Elsewhere,
                "{etat:?} avec fin"
            );
        }
    }

    /// Revue finale I2 : `replaced_code` et la règle commune `is_superseded` (celle de
    /// `fr_get_text`) donnent le même verdict pour chacun des 17 codes et pour un code inconnu ;
    /// un code remplacé est le code de l'API.
    #[test]
    fn the_replaced_code_follows_the_one_superseded_rule() {
        let all = [
            "VIGUEUR",
            "VIGUEUR_ETEN",
            "VIGUEUR_NON_ETEN",
            "VIGUEUR_DIFF",
            "ABROGE",
            "ABROGE_DIFF",
            "MODIFIE",
            "MODIFIE_MORT_NE",
            "PERIME",
            "ANNULE",
            "DISJOINT",
            "TRANSFERE",
            "REMPLACE",
            "DENONCE",
            "INITIALE",
            "SANS_ETAT",
            "SUBSTITUE",
            "EN_COURS",
        ];
        for raw in all {
            let status = LegalStatus::parse(raw).unwrap();
            let expected = status.is_superseded().then_some(raw);
            assert_eq!(replaced_code(&status), expected, "{raw}");
        }
        assert_eq!(replaced_code(&LegalStatus::Disjoint), Some("DISJOINT"));
        assert_eq!(replaced_code(&LegalStatus::AbrogeDiff), None);
    }

    /// L2-12 : seule une version lue à une date et qui n'est plus en vigueur porte l'avertissement ;
    /// chaque état de l'API est classé, et les états sans signal n'en portent pas.
    #[test]
    fn only_a_version_read_at_a_date_that_is_no_longer_in_force_is_flagged() {
        let on = VersionDate::parse("2011-06-01").unwrap();
        let end = Some(civil(2011, 6, 12));
        let variants = ["121-3".to_owned()];
        let flagged = [
            (LegalStatus::Abroge, "ABROGE"),
            (LegalStatus::Modifie, "MODIFIE"),
            (LegalStatus::ModifieMortNe, "MODIFIE_MORT_NE"),
            (LegalStatus::Perime, "PERIME"),
            (LegalStatus::Annule, "ANNULE"),
            (LegalStatus::Disjoint, "DISJOINT"),
            (LegalStatus::Transfere, "TRANSFERE"),
            (LegalStatus::Remplace, "REMPLACE"),
            (LegalStatus::Denonce, "DENONCE"),
            (LegalStatus::Substitue, "SUBSTITUE"),
        ];
        for (etat, code) in flagged {
            let resolution =
                article_found(&dated(Some(etat.clone()), end), &variants, ArticleAt::On(on));
            assert_eq!(
                resolution.outcome.note(Proof::Production),
                Some(Note::NotCurrentVersion { on, etat: code, ended: end }),
                "{etat:?}"
            );
            assert_eq!(status(&resolution), CheckStatus::Verified, "{etat:?}");
            assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High), "{etat:?}");
            // Sans fin de vigueur dans la réponse, la note n'en invente pas.
            let open =
                article_found(&dated(Some(etat.clone()), None), &variants, ArticleAt::On(on));
            assert_eq!(
                open.outcome.note(Proof::Production),
                Some(Note::NotCurrentVersion { on, etat: code, ended: None }),
                "{etat:?}"
            );
            // La version du jour n'est jamais « remplacée » : sa note reste celle du début.
            let today_note = article_found(
                &dated(Some(etat.clone()), end),
                &variants,
                ArticleAt::Today(today()),
            );
            assert_eq!(
                today_note.outcome.note(Proof::Production),
                Some(Note::VersionSince(civil(2016, 10, 1))),
                "{etat:?}"
            );
        }
        let quiet = [
            Some(LegalStatus::Vigueur),
            Some(LegalStatus::VigueurEtendue),
            Some(LegalStatus::VigueurNonEtendue),
            Some(LegalStatus::VigueurDifferee),
            // Abrogation différée : encore en vigueur aujourd'hui, pas une version remplacée.
            Some(LegalStatus::AbrogeDiff),
            Some(LegalStatus::Initiale),
            Some(LegalStatus::SansEtat),
            Some(LegalStatus::Other("INCONNU".to_owned())),
            None,
        ];
        for etat in quiet {
            let resolution = article_found(&dated(etat.clone(), end), &variants, ArticleAt::On(on));
            assert_eq!(resolution.outcome.note(Proof::Production), None, "{etat:?}");
        }
        // Un article d'un autre numéro reste un écart, sans note de version.
        let wrong = article_found(
            &dated(Some(LegalStatus::Modifie), end),
            &["9".to_owned()],
            ArticleAt::On(on),
        );
        assert_eq!(status(&wrong), CheckStatus::Invalid);
    }

    /// L2-12 : l'avertissement de la première borne d'une plage, ou d'un sigle lu par défaut, reste
    /// en tête de la mention de plage et de la lecture du sigle.
    #[tokio::test]
    async fn the_version_warning_stays_first_with_a_range_and_a_default_sigle() {
        let on = VersionDate::parse("2011-06-01").unwrap();
        let warning =
            Note::NotCurrentVersion { on, etat: "MODIFIE", ended: Some(civil(2011, 6, 12)) };
        let old = |n: u32, num: &str| ArticleText {
            etat: Some(LegalStatus::Modifie),
            date_fin: Some(civil(2011, 6, 12)),
            ..numbered(n, num)
        };
        let item = |text: &str| first(text);
        let run = |text: &'static str, bounds: Vec<ArticleText>| async move {
            let corpus = FakeCorpus::new();
            for article in bounds {
                corpus.push_find_article(Ok(article));
            }
            resolve_with(&corpus, &codes(), &item(text), Some(on)).await
        };

        // Plage de deux bornes datées.
        let range =
            run("articles 1240 à 1244 du code civil", vec![old(1, "1240"), old(2, "1244")]).await;
        assert_eq!(
            range.outcome.note(Proof::Production),
            Some(warning.clone().then(Note::RangeEndpointsOnly))
        );
        assert_eq!(confidence_of(&range.outcome), Some(Confidence::Medium));
        // Revue finale I1 : le texte rendu garde la version ET la plage.
        let text = range.outcome.note(Proof::Production).unwrap().text();
        assert!(
            text.starts_with("Version in force on 2011-06-01 (etat=MODIFIE, ended 2011-06-12)")
        );
        assert!(text.ends_with("Only the first and last articles of the range were checked."));

        // Sigle ambigu seul.
        let sigle = run("article 121-3 CP", vec![old(1, "121-3")]).await;
        assert_eq!(
            sigle.outcome.note(Proof::Production),
            Some(warning.clone().then(Note::ReadAs { sigle: Sigle::Cp, code: "Code pénal" }))
        );

        // Plage et sigle ambigu : l'avertissement, la lecture, puis la plage.
        let both = run("articles 121-3 à 121-5 CP", vec![old(1, "121-3"), old(2, "121-5")]).await;
        assert_eq!(
            both.outcome.note(Proof::Production),
            Some(warning.then(Note::WithRange(Box::new(Note::ReadAs {
                sigle: Sigle::Cp,
                code: "Code pénal",
            }))))
        );

        // Jumeaux : des versions en vigueur gardent les notes d'avant (sigle seul, plage seule).
        let current = |n: u32, num: &str| ArticleText { date_fin: None, ..numbered(n, num) };
        let sigle = run("article 121-3 CP", vec![current(1, "121-3")]).await;
        assert_eq!(
            sigle.outcome.note(Proof::Production),
            Some(Note::ReadAs { sigle: Sigle::Cp, code: "Code pénal" })
        );
        let range =
            run("articles 1240 à 1244 du code civil", vec![current(1, "1240"), current(2, "1244")])
                .await;
        assert_eq!(range.outcome.note(Proof::Production), Some(Note::RangeEndpointsOnly));
    }

    /// Résolution de `text` quand le corpus rend l'article 9 en vigueur.
    async fn resolved_article_9(text: &str) -> Resolution {
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(article(Some("9"))));
        resolve(&corpus, text).await
    }

    /// L2-17 (gap3-8) : une subdivision citée ajoute sa note, en dernier, aux seules issues
    /// `verified` ; sans subdivision, l'issue est inchangée.
    #[tokio::test]
    async fn a_subdivision_adds_its_note_last_to_a_verified_outcome_only() {
        let flagged = resolved_article_9("article 9, alinéa 2 du code civil").await;
        assert_eq!(
            flagged.outcome.note(Proof::Production),
            Some(Note::VersionSince(civil(2016, 10, 1)).then(Note::SubdivisionNotChecked))
        );
        assert_eq!(status(&flagged), CheckStatus::Verified);
        assert_eq!(flagged.official.as_deref(), Some("Texte officiel."));
        let plain = resolved_article_9("article 9 du code civil").await;
        assert_eq!(
            plain.outcome.note(Proof::Production),
            Some(Note::VersionSince(civil(2016, 10, 1)))
        );

        // Une version datée et en vigueur n'a pas de note : celle de la subdivision reste seule.
        let corpus = FakeCorpus::new();
        corpus.push_find_article(Ok(article(Some("9"))));
        let on = VersionDate::parse("2018-01-01").unwrap();
        let item = first("article 9, alinéa 2 du code civil");
        let bare = resolve_with(&corpus, &codes(), &item, Some(on)).await;
        assert_eq!(bare.outcome.note(Proof::Production), Some(Note::SubdivisionNotChecked));

        // Un article absent n'est pas annoté.
        let corpus = FakeCorpus::new();
        for _ in 0..3 {
            corpus.push_find_article(Err(not_found()));
        }
        let missing = resolve(&corpus, "article 9999, alinéa 2 du code civil").await;
        assert_eq!(status(&missing), CheckStatus::NotFound);
        assert!(!note(&missing).contains("sub-division"));

        // Un texte non codifié : même note.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Loda, "LEGITEXT000033202746")]));
        corpus.push_find_article(Ok(numbered(1, "3")));
        let text = resolve(&corpus, "article 3, alinéa 2 de la loi n° 2016-1321").await;
        assert_eq!(status(&text), CheckStatus::Verified);
        assert!(note(&text).ends_with("The sub-division was not checked, only the article."));
    }

    // ----------------------------------------------------------------------------------------
    // Identifiants Légifrance
    // ----------------------------------------------------------------------------------------

    fn convention_entity() -> Convention {
        Convention {
            text_id: KaliTextId::parse("KALITEXT000005635096").unwrap(),
            body: TextBody::default(),
            idcc: None,
            container_title: None,
            container_id: None,
            bulletin: None,
        }
    }

    fn agreement_entity() -> CompanyAgreement {
        CompanyAgreement {
            agreement_id: AccoTextId::parse("ACCOTEXT000050000001").unwrap(),
            nature: None,
            title: None,
            raison_sociale: None,
            siret: None,
            idcc: None,
            code_ape: None,
            secteur: None,
            themes: vec![],
            syndicats: vec![],
            date_texte: None,
            date_effet: None,
            date_depot: None,
        }
    }

    /// Le document cité par son identifiant est lu par une seule requête, de confiance haute.
    async fn assert_consulted(
        corpus: FakeCorpus,
        item: Spanned<CitationRef>,
        request: PortRequest,
        official: Option<&str>,
    ) {
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::Verified, "{request:?}");
        assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
        assert_eq!(resolution.official.as_deref(), official, "{request:?}");
        assert_eq!(corpus.seen_requests(), vec![request]);
    }

    #[tokio::test]
    async fn each_identifier_family_is_read_with_its_own_method_and_text() {
        let check = assert_consulted;

        let corpus = FakeCorpus::new();
        corpus.push_get_article(Ok(article(Some("9"))));
        check(
            corpus,
            id_citation(IdPrefix::LegiArti, 6_419_288, None),
            PortRequest::GetArticle(ArticleId::parse("LEGIARTI000006419288").unwrap()),
            Some("Texte officiel."),
        )
        .await;

        let corpus = FakeCorpus::new();
        corpus.push_get_article(Ok(article(Some("1"))));
        check(
            corpus,
            id_citation(IdPrefix::KaliArti, 5_805_295, None),
            PortRequest::GetArticle(ArticleId::parse("KALIARTI000005805295").unwrap()),
            Some("Texte officiel."),
        )
        .await;

        for (prefix, digits, id) in [
            (IdPrefix::JuriText, 51_743_650, "JURITEXT000051743650"),
            (IdPrefix::ConsText, 52_555_275, "CONSTEXT000052555275"),
            (IdPrefix::CetaText, 51_655_317, "CETATEXT000051655317"),
        ] {
            let corpus = FakeCorpus::new();
            corpus.push_get_decision(Ok(decision(id, civil(2025, 6, 4), None)));
            check(
                corpus,
                id_citation(prefix, digits, None),
                PortRequest::GetDecision(DecisionId::parse(id).unwrap()),
                Some("Texte de la décision."),
            )
            .await;
        }

        let corpus = FakeCorpus::new();
        corpus.push_get_deliberation(Ok(deliberation(civil(2026, 1, 8))));
        check(
            corpus,
            id_citation(IdPrefix::CnilText, 53_352_643, None),
            PortRequest::GetDeliberation(CnilTextId::parse("CNILTEXT000053352643").unwrap()),
            None,
        )
        .await;

        let corpus = FakeCorpus::new();
        corpus.push_get_convention(Ok(convention_entity()));
        check(
            corpus,
            id_citation(IdPrefix::KaliText, 5_635_096, None),
            PortRequest::GetConvention(KaliTextId::parse("KALITEXT000005635096").unwrap()),
            None,
        )
        .await;

        let corpus = FakeCorpus::new();
        corpus.push_get_company_agreement(Ok(agreement_entity()));
        check(
            corpus,
            id_citation(IdPrefix::AccoText, 50_000_001, None),
            PortRequest::GetCompanyAgreement(AccoTextId::parse("ACCOTEXT000050000001").unwrap()),
            None,
        )
        .await;
    }

    /// D-03-suite : un article lu par son identifiant porte la même période de validité que par
    /// son numéro (ARTICLE LEGI et KALI) ; une décision, un texte LODA ou une délibération n'en
    /// portent jamais. Une réponse sans état ni date ne fabrique pas de période.
    #[tokio::test]
    async fn an_article_read_by_its_identifier_keeps_its_validity() {
        let validity_by_id = |corpus: FakeCorpus, prefix, digits| async move {
            let item = id_citation(prefix, digits, None);
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified, "{prefix:?}");
            resolution.outcome.record().unwrap().validity.clone()
        };
        let past = ArticleText {
            etat: Some(LegalStatus::Modifie),
            date_debut: Some(civil(2010, 5, 1)),
            date_fin: Some(civil(2011, 6, 12)),
            ..article(Some("779"))
        };
        let expected = Some(Validity {
            etat: Some(LegalStatus::Modifie),
            date_debut: Some(civil(2010, 5, 1)),
            date_fin: Some(civil(2011, 6, 12)),
        });
        for (prefix, digits) in [(IdPrefix::LegiArti, 6_419_288), (IdPrefix::KaliArti, 5_805_295)] {
            let corpus = FakeCorpus::new();
            corpus.push_get_article(Ok(past.clone()));
            assert_eq!(validity_by_id(corpus, prefix, digits).await, expected, "{prefix:?}");
        }
        // Jumeau : l'article sans état ni date n'a pas de période.
        let bare =
            ArticleText { etat: None, date_debut: None, date_fin: None, ..article(Some("779")) };
        let corpus = FakeCorpus::new();
        corpus.push_get_article(Ok(bare));
        assert_eq!(validity_by_id(corpus, IdPrefix::LegiArti, 6_419_288).await, None);
        // Les autres familles n'en portent pas.
        let corpus = FakeCorpus::new();
        corpus.push_get_decision(Ok(decision("JURITEXT000051743650", civil(2025, 6, 4), None)));
        assert_eq!(validity_by_id(corpus, IdPrefix::JuriText, 51_743_650).await, None);
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Ok(Act {
            text_id: LegiTextId::parse("LEGITEXT000033205014").unwrap(),
            body: TextBody::default(),
        }));
        assert_eq!(validity_by_id(corpus, IdPrefix::LegiText, 33_205_014).await, None);
    }

    #[tokio::test]
    async fn a_failure_reading_any_identifier_family_is_reported() {
        let failed = |corpus: FakeCorpus, prefix, digits| async move {
            let item = id_citation(prefix, digits, None);
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(resolution.outcome, Outcome::Failed(upstream()), "{prefix:?}");
            assert_eq!(corpus.calls(), 1, "{prefix:?}");
        };
        for (prefix, digits) in [(IdPrefix::LegiArti, 6_419_288), (IdPrefix::KaliArti, 5_805_295)] {
            let corpus = FakeCorpus::new();
            corpus.push_get_article(Err(upstream()));
            failed(corpus, prefix, digits).await;
        }
        for (prefix, digits) in [
            (IdPrefix::JuriText, 51_743_650),
            (IdPrefix::ConsText, 52_555_275),
            (IdPrefix::CetaText, 51_655_317),
        ] {
            let corpus = FakeCorpus::new();
            corpus.push_get_decision(Err(upstream()));
            failed(corpus, prefix, digits).await;
        }
        let corpus = FakeCorpus::new();
        corpus.push_get_act(Err(upstream()));
        failed(corpus, IdPrefix::LegiText, 33_205_014).await;
        let corpus = FakeCorpus::new();
        corpus.push_get_deliberation(Err(upstream()));
        failed(corpus, IdPrefix::CnilText, 53_352_643).await;
        let corpus = FakeCorpus::new();
        corpus.push_get_convention(Err(upstream()));
        failed(corpus, IdPrefix::KaliText, 5_635_096).await;
        let corpus = FakeCorpus::new();
        corpus.push_get_company_agreement(Err(upstream()));
        failed(corpus, IdPrefix::AccoText, 50_000_001).await;
    }

    #[tokio::test]
    async fn a_text_number_without_a_year_is_searched_by_its_sequence_alone() {
        let mut cite = text_cite(TextNature::Decret, Some((1993, 1419)), None);
        cite.number.as_mut().unwrap().year = None;
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let item = standalone(CitationRef::Text(cite));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(
            resolution.outcome,
            unresolvable_outcome(Note::CouldNotConfirm { index: "LODA" })
        );
        assert_eq!(
            corpus.seen_requests(),
            vec![find_request(Fond::Loda, NumberKind::Text, "1419")]
        );
    }

    #[tokio::test]
    async fn an_identifier_that_cannot_be_read_is_absent_or_failed() {
        let item = id_citation(IdPrefix::JuriText, 51_743_650, None);
        let corpus = FakeCorpus::new();
        corpus.push_get_decision(Err(not_found()));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(status(&resolution), CheckStatus::NotFound);
        assert_eq!(
            resolution.outcome.note(Proof::Production),
            Some(Note::NoRecord {
                family: "identifier",
                value: "JURITEXT000051743650".to_owned(),
                date: None
            })
        );
        assert_eq!(
            resolution.outcome.note(Proof::Sandbox),
            Some(Note::NotInSandbox {
                family: "identifier",
                value: "JURITEXT000051743650".to_owned(),
                date: None,
                date_given: false
            })
        );
        let corpus = FakeCorpus::new();
        corpus.push_get_decision(Err(upstream()));
        let resolution = resolve_with(&corpus, &codes(), &item, None).await;
        assert_eq!(resolution.outcome, Outcome::Failed(upstream()));
    }

    /// U11 (verify_citations-2) : décisions du Conseil d'État à numéros joints. Les titres sont
    /// copiés de réponses publiques de production (Licence Ouverte) ; aucune forme amont n'est
    /// prouvée ici, seulement la logique du résolveur.
    mod joined_ce {
        use std::num::NonZeroU32;

        use lf_domain::{
            entity::SearchPage,
            fond::PaginationMode,
            search::{MatchMode, PageSize, QueryText, SearchQuery},
        };

        use pretty_assertions::assert_eq;

        use super::*;

        const ROUQUETTE: &str = "CETATEXT000008000361";
        const ROUQUETTE_TITLE: &str =
            "Conseil d'Etat, Assemblée, du 5 mars 1999, 194658 196116, publié au recueil Lebon";
        const SARRAN_TITLE: &str =
            "Conseil d'Etat, Assemblée, du 30 octobre 1998, 200286 200287, publié au recueil Lebon";
        const MODERN_TITLE: &str =
            "Conseil d'État, 6ème - 5ème chambres réunies, 21/04/2021, 393099";
        const NOISE_TITLE: &str =
            "Conseil d'Etat, 10ème et 9ème sous-sections réunies, du 30 décembre 2009, 322484";

        fn page(hits: Vec<SearchHit>) -> SearchPage {
            SearchPage::new(Fond::Cetat, "194658", None, None, hits, 0, PaginationMode::Defaut)
        }

        /// La recherche plein texte de repli : CETAT, exacte, page 1 de 10, sans période.
        fn fallback_request(text: &str) -> PortRequest {
            PortRequest::Search(
                SearchQuery::new(
                    Fond::Cetat,
                    QueryText::parse(text).unwrap(),
                    NonZeroU32::MIN,
                    PageSize::new(10).unwrap(),
                    MatchMode::Exact,
                    None,
                    None,
                )
                .unwrap(),
            )
        }

        fn get_request(id: &str) -> PortRequest {
            PortRequest::GetDecision(DecisionId::parse(id).unwrap())
        }

        fn cited(numbers: &[u32], on: CivilDate) -> Spanned<CitationRef> {
            decision_item(
                Some(conseil_etat()),
                numbers.iter().map(|&n| CaseNumber::CeRequete(n)).collect(),
                Some(on),
            )
        }

        fn rouquette_corpus() -> FakeCorpus {
            let corpus = FakeCorpus::new();
            corpus.push_search(Ok(page(vec![titled(Fond::Cetat, ROUQUETTE, ROUQUETTE_TITLE)])));
            corpus.push_get_decision(Ok(decision(ROUQUETTE, civil(1999, 3, 5), None)));
            corpus
        }

        #[tokio::test]
        async fn a_joined_ce_decision_is_found_by_either_of_its_numbers() {
            let day = civil(1999, 3, 5);
            for (numbers, tried, searched) in [
                (vec![194_658], vec!["194658"], "194658"),
                (vec![196_116], vec!["196116"], "196116"),
                (vec![194_658, 196_116], vec!["194658", "196116"], "194658"),
            ] {
                let corpus = rouquette_corpus();
                for _ in &tried {
                    corpus.push_find_by_number(Ok(vec![]));
                }
                let resolution = resolve_with(&corpus, &codes(), &cited(&numbers, day), None).await;
                assert_eq!(status(&resolution), CheckStatus::Verified, "{numbers:?}");
                assert_eq!(confidence_of(&resolution.outcome), Some(Confidence::High));
                assert_eq!(record_id(&resolution).as_deref(), Some(ROUQUETTE), "{numbers:?}");
                let mut want: Vec<PortRequest> = tried
                    .iter()
                    .map(|form| find_request(Fond::Cetat, NumberKind::Decision, form))
                    .collect();
                want.push(fallback_request(searched));
                want.push(get_request(ROUQUETTE));
                assert_eq!(corpus.seen_requests(), want, "{numbers:?}");
                assert_eq!(corpus.unserved(), 0, "{numbers:?}");
            }
        }

        #[tokio::test]
        async fn the_fallback_filters_on_the_searched_number_not_on_every_cited_number() {
            let day = civil(1999, 3, 5);
            // L'année citée à côté du numéro n'est jamais cherchée comme numéro.
            let corpus = rouquette_corpus();
            corpus.push_find_by_number(Ok(vec![]));
            let resolution =
                resolve_with(&corpus, &codes(), &cited(&[194_658, 1999], day), None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            assert_eq!(corpus.calls_of("find_by_number"), 1);
            // Un second numéro absent du titre ne fait pas écarter la décision : seul le numéro
            // cherché compte, comme pour l'exacte.
            let corpus = rouquette_corpus();
            corpus.push_find_by_number(Ok(vec![]));
            corpus.push_find_by_number(Ok(vec![]));
            let resolution =
                resolve_with(&corpus, &codes(), &cited(&[194_658, 999_999], day), None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            assert_eq!(
                corpus.seen_requests(),
                vec![
                    find_request(Fond::Cetat, NumberKind::Decision, "194658"),
                    find_request(Fond::Cetat, NumberKind::Decision, "999999"),
                    fallback_request("194658"),
                    get_request(ROUQUETTE),
                ]
            );
        }

        #[tokio::test]
        async fn a_joined_ce_decision_with_a_wrong_date_is_invalid() {
            let corpus = rouquette_corpus();
            corpus.push_find_by_number(Ok(vec![]));
            let item = cited(&[194_658], civil(1999, 3, 6));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(status(&resolution), CheckStatus::Invalid);
            assert_eq!(
                resolution.outcome.note(Proof::Production),
                Some(Note::Mismatch {
                    field: Field::Date,
                    cited: "1999-03-06".to_owned(),
                    actual: "1999-03-05".to_owned()
                })
            );
            assert_eq!(record_id(&resolution).as_deref(), Some(ROUQUETTE));
        }

        #[tokio::test]
        async fn the_fallback_runs_when_the_exact_search_finds_only_another_court() {
            let corpus = rouquette_corpus();
            corpus.push_find_by_number(Ok(vec![titled(
                Fond::Cetat,
                "CETATEXT000051655318",
                "Tribunal administratif de Paris",
            )]));
            let item = cited(&[194_658], civil(1999, 3, 5));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            assert_eq!(corpus.calls_of("search"), 1);
            assert_eq!(corpus.calls_of("get_decision"), 1);
        }

        /// Revue finale (U11) : le filtre de titre s'applique à chaque numéro, pas après le premier
        /// qui rend un hit. Un premier numéro qui ne ramène qu'un tribunal ou une cour d'appel
        /// administrative n'arrête pas la recherche : les numéros suivants sont essayés.
        #[tokio::test]
        async fn a_first_number_found_only_in_another_court_does_not_stop_the_next_numbers() {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![titled(
                Fond::Cetat,
                "CETATEXT000051655318",
                "Tribunal administratif de Paris",
            )]));
            corpus.push_find_by_number(Ok(vec![titled(Fond::Cetat, ROUQUETTE, ROUQUETTE_TITLE)]));
            corpus.push_get_decision(Ok(decision(ROUQUETTE, civil(1999, 3, 5), None)));
            let item = cited(&[111_111, 222_222], civil(1999, 3, 5));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            assert_eq!(record_id(&resolution).as_deref(), Some(ROUQUETTE));
            assert_eq!(
                corpus.seen_requests(),
                vec![
                    find_request(Fond::Cetat, NumberKind::Decision, "111111"),
                    find_request(Fond::Cetat, NumberKind::Decision, "222222"),
                    get_request(ROUQUETTE),
                ]
            );
            assert_eq!(corpus.unserved(), 0);
        }

        /// Revue finale (U11) : le filtre vaut pour chaque numéro, y compris le deuxième. Le deuxième
        /// ne ramène qu'un tribunal : il est écarté à son tour, le troisième donne la décision.
        #[tokio::test]
        async fn a_second_number_found_only_in_another_court_does_not_stop_the_third() {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            corpus.push_find_by_number(Ok(vec![titled(
                Fond::Cetat,
                "CETATEXT000051655318",
                "Tribunal administratif de Paris",
            )]));
            corpus.push_find_by_number(Ok(vec![titled(Fond::Cetat, ROUQUETTE, ROUQUETTE_TITLE)]));
            corpus.push_get_decision(Ok(decision(ROUQUETTE, civil(1999, 3, 5), None)));
            let item = cited(&[111_111, 222_222, 333_333], civil(1999, 3, 5));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            assert_eq!(record_id(&resolution).as_deref(), Some(ROUQUETTE));
            assert_eq!(
                corpus.seen_requests(),
                vec![
                    find_request(Fond::Cetat, NumberKind::Decision, "111111"),
                    find_request(Fond::Cetat, NumberKind::Decision, "222222"),
                    find_request(Fond::Cetat, NumberKind::Decision, "333333"),
                    get_request(ROUQUETTE),
                ]
            );
            assert_eq!(corpus.unserved(), 0);
        }

        /// Revue de sécurité (U11) : coût au pire quand chaque numéro cité ne ramène qu'un
        /// tribunal ou une cour administrative d'appel. Trois recherches par numéro (plafond des
        /// formes), une seule recherche plein texte de repli, aucune décision consultée, et la
        /// citation reste `unresolvable` comme en 1.1.0.
        #[tokio::test]
        async fn three_numbers_found_only_in_other_courts_cost_three_finds_and_one_search() {
            let corpus = FakeCorpus::new();
            for court in [
                "Tribunal administratif de Paris",
                "Cour administrative d'appel de Lyon",
                "Tribunal administratif de Lille",
            ] {
                corpus.push_find_by_number(Ok(vec![titled(
                    Fond::Cetat,
                    "CETATEXT000051655318",
                    court,
                )]));
            }
            corpus.push_search(Ok(page(vec![])));
            let item = cited(&[111_111, 222_222, 333_333], civil(1999, 3, 5));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(
                resolution.outcome,
                unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" })
            );
            assert_eq!(corpus.calls_of("find_by_number"), 3);
            assert_eq!(corpus.calls_of("search"), 1);
            assert_eq!(corpus.calls_of("get_decision"), 0);
            assert_eq!(
                corpus.seen_requests().get(..3),
                Some(
                    &[
                        find_request(Fond::Cetat, NumberKind::Decision, "111111"),
                        find_request(Fond::Cetat, NumberKind::Decision, "222222"),
                        find_request(Fond::Cetat, NumberKind::Decision, "333333"),
                    ][..]
                )
            );
            assert_eq!(corpus.unserved(), 0);
        }

        #[tokio::test]
        async fn a_failing_fallback_search_keeps_the_1_1_0_unresolvable() {
            let errors =
                [CorpusError::RateLimited { retry_after: None }, CorpusError::Timeout, upstream()];
            for error in errors {
                let corpus = FakeCorpus::new();
                corpus.push_find_by_number(Ok(vec![]));
                corpus.push_search(Err(error.clone()));
                let item = cited(&[194_658], civil(1999, 3, 5));
                let resolution = resolve_with(&corpus, &codes(), &item, None).await;
                assert_eq!(
                    resolution.outcome,
                    unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" }),
                    "{error:?}"
                );
                // Une recherche de repli a bien été tentée : sans cela le test serait vert sans
                // le correctif.
                assert_eq!(corpus.calls_of("search"), 1, "{error:?}");
                assert_eq!(corpus.calls_of("get_decision"), 0, "{error:?}");
            }
        }

        #[tokio::test]
        async fn a_failing_fallback_search_leaves_a_debug_trace_with_the_variant_only() {
            let errors = [
                (CorpusError::RateLimited { retry_after: None }, "RateLimited"),
                (CorpusError::Timeout, "Timeout"),
                (upstream(), "Upstream"),
            ];
            for (error, variant) in errors {
                let (capture, _guard) = crate::capture::Capture::install();
                let corpus = FakeCorpus::new();
                corpus.push_find_by_number(Ok(vec![]));
                corpus.push_search(Err(error));
                let item = cited(&[194_658], civil(1999, 3, 5));
                let _ = resolve_with(&corpus, &codes(), &item, None).await;
                let events = capture.event_fields();
                assert_eq!(events.len(), 1, "{variant}");
                assert_eq!(events[0].0, tracing::Level::DEBUG, "{variant}");
                assert_eq!(events[0].1["variant"], variant);
                // Ni le numéro cité (texte de l'appelant) ni le `detail` de l'erreur.
                assert!(
                    !capture
                        .all_values()
                        .iter()
                        .any(|v| v.contains("194658") || v.contains("down")),
                    "{variant}"
                );
            }
        }

        #[tokio::test]
        async fn the_fallback_search_page_limit_is_the_documented_one() {
            let noise = |n: u32| {
                titled(
                    Fond::Cetat,
                    &format!("CETATEXT{:012}", 100 + n),
                    &format!("Conseil d'Etat, du 30 décembre 2009, {}", 322_000 + n),
                )
            };
            let proper = titled(Fond::Cetat, ROUQUETTE, ROUQUETTE_TITLE);
            let day = civil(1999, 3, 5);
            // Le rang 10 (la page entière) est retenu.
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            let mut hits: Vec<SearchHit> = (1..=9).map(noise).collect();
            hits.push(proper.clone());
            corpus.push_search(Ok(page(hits)));
            corpus.push_get_decision(Ok(decision(ROUQUETTE, day, None)));
            let resolution = resolve_with(&corpus, &codes(), &cited(&[194_658], day), None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            // Le rang 11 ne l'est pas : la page demandée est de 10.
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            let mut hits: Vec<SearchHit> = (1..=10).map(noise).collect();
            hits.push(proper);
            corpus.push_search(Ok(page(hits)));
            let resolution = resolve_with(&corpus, &codes(), &cited(&[194_658], day), None).await;
            assert_eq!(
                resolution.outcome,
                unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" })
            );
            assert_eq!(corpus.calls_of("get_decision"), 0);
        }

        #[test]
        fn every_cited_ce_number_is_tried_as_a_form_up_to_three() {
            let req = |n: u32| CaseNumber::CeRequete(n);
            let ce = conseil_etat();
            let want = |forms: &[&str]| super::forms(Fond::Cetat, NumberKind::Decision, forms);
            assert_eq!(
                number_forms(&ce, &[req(194_658), req(196_116)]),
                want(&["194658", "196116"])
            );
            // Trois au plus, dans l'ordre de la citation.
            assert_eq!(
                number_forms(&ce, &[req(100_001), req(100_002), req(100_003), req(100_004)]),
                want(&["100001", "100002", "100003"])
            );
            // Sans doublon.
            assert_eq!(
                number_forms(&ce, &[req(194_658), req(194_658), req(196_116)]),
                want(&["194658", "196116"])
            );
            // Un nombre de 1500 à 2099 à côté d'un autre numéro est une année, jamais cherchée ;
            // seul, il reste un numéro.
            assert_eq!(number_forms(&ce, &[req(999_999), req(2022)]), want(&["999999"]));
            assert_eq!(number_forms(&ce, &[req(2022), req(999_999)]), want(&["999999"]));
            assert_eq!(number_forms(&ce, &[req(2022)]), want(&["2022"]));
            assert_eq!(number_forms(&ce, &[req(1499), req(1500)]), want(&["1499"]));
            assert_eq!(number_forms(&ce, &[req(2099), req(2100)]), want(&["2100"]));
            // Un numéro de forme inconnue reste cherché tel quel, seul.
            let unknown = CaseNumber::Unknown("X 1".to_owned());
            assert_eq!(number_forms(&ce, &[unknown, req(194_658)]), want(&["X 1"]));
        }

        #[tokio::test]
        async fn a_number_that_is_not_a_query_makes_no_fallback_call() {
            let corpus = FakeCorpus::new();
            let codes = codes();
            assert_eq!(resolver(&corpus, &codes).joined_hits("").await, vec![]);
            assert_eq!(corpus.calls(), 0);
        }

        #[tokio::test]
        async fn the_fallback_never_validates_noise() {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            corpus.push_search(Ok(page(vec![
                titled(Fond::Cetat, "CETATEXT000021630789", NOISE_TITLE),
                titled(
                    Fond::Cetat,
                    "CETATEXT000051655317",
                    "Tribunal administratif de Paris, 6ème chambre, 01/01/2020, 196116",
                ),
                hit(Fond::Cetat, "CETATEXT000051655318"),
                titled(Fond::Cetat, "CETATEXT000051655319", "Conseil d'Etat, sans date, 196116"),
            ])));
            let item = cited(&[196_116], civil(1999, 3, 5));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(
                resolution.outcome,
                unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" })
            );
            assert_eq!(corpus.calls_of("get_decision"), 0);
        }

        #[tokio::test]
        async fn a_decision_quoting_the_number_in_its_text_is_not_validated() {
            // CE 30/12/2009 n° 327366 cite « n°s 290604, 290605 » dans son texte : le plein texte
            // la ramène pour 290604, mais son titre ne porte que son propre numéro.
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            corpus.push_search(Ok(page(vec![titled(
                Fond::Cetat,
                "CETATEXT000021630789",
                "Conseil d'Etat, 10ème et 9ème sous-sections réunies, du 30 décembre 2009, 327366",
            )])));
            let item = cited(&[290_604], civil(2009, 12, 30));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(
                resolution.outcome,
                unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" })
            );
            assert_eq!(corpus.calls_of("get_decision"), 0);
        }

        #[tokio::test]
        async fn a_modern_joined_second_number_stays_unresolvable_with_the_declared_limit() {
            // Limite connue (garantie 14, n° 4) : le titre d'une décision moderne jointe ne porte
            // que le premier numéro ; cité par le second, il n'est pas retrouvé.
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            corpus.push_search(Ok(page(vec![titled(
                Fond::Cetat,
                "CETATEXT000043000000",
                MODERN_TITLE,
            )])));
            let item = cited(&[397_844], civil(2021, 4, 21));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(
                resolution.outcome,
                unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" })
            );
            assert_eq!(corpus.calls_of("get_decision"), 0);
        }

        #[tokio::test]
        async fn the_fallback_is_for_the_conseil_d_etat_only() {
            let rg = || CaseNumber::Rg("24/15215".parse().unwrap());
            let cases = [
                (cassation(), pourvoi()),
                (Court::CourAppel { seat: None, chamber: None }, rg()),
                (Court::TribunalJudiciaire { seat: None }, rg()),
                (Court::AutreJudiciaire { label: "CPH".to_owned() }, rg()),
                (
                    Court::Caa { seat: None, chamber: None },
                    CaseNumber::Caa("24MA02429".parse().unwrap()),
                ),
                (
                    Court::Ta { seat: None, chamber: None },
                    CaseNumber::Ta("2005064".parse().unwrap()),
                ),
                (Court::ConseilConstitutionnel, CaseNumber::Cc("2025-1173 QPC".parse().unwrap())),
            ];
            for (court, number) in cases {
                let label = format!("{court:?}");
                let corpus = FakeCorpus::new();
                for _ in 0..3 {
                    corpus.push_find_by_number(Ok(vec![]));
                }
                let item = decision_item(Some(court), vec![number], Some(civil(1999, 3, 5)));
                let _ = resolve_with(&corpus, &codes(), &item, None).await;
                assert!(corpus.calls_of("find_by_number") >= 1, "{label}");
                assert_eq!(corpus.calls_of("search"), 0, "{label}");
            }
        }

        #[tokio::test]
        async fn the_fallback_never_runs_for_unknown_case_numbers_or_other_courts() {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            let item = decision_item(
                Some(conseil_etat()),
                vec![CaseNumber::Unknown("X 1".to_owned())],
                Some(civil(1999, 3, 5)),
            );
            let _ = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(corpus.calls_of("search"), 0);
            // Un numéro de pourvoi cité devant le Conseil d'État n'est pas un numéro de requête.
            let corpus = FakeCorpus::new();
            let item = decision_item(Some(conseil_etat()), vec![pourvoi()], None);
            let _ = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(corpus.calls(), 0);
        }

        #[tokio::test]
        async fn the_fallback_is_skipped_when_the_exact_search_finds_a_conseil_d_etat_hit() {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![titled(Fond::Cetat, ROUQUETTE, ROUQUETTE_TITLE)]));
            corpus.push_get_decision(Ok(decision(ROUQUETTE, civil(1999, 3, 5), None)));
            let item = cited(&[194_658], civil(1999, 3, 5));
            let resolution = resolve_with(&corpus, &codes(), &item, None).await;
            assert_eq!(status(&resolution), CheckStatus::Verified);
            assert_eq!(
                corpus.seen_requests(),
                vec![
                    find_request(Fond::Cetat, NumberKind::Decision, "194658"),
                    get_request(ROUQUETTE),
                ]
            );
        }

        #[tokio::test]
        async fn the_ce_ecli_path_makes_no_fallback_search() {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![]));
            let resolution = resolve_with(&corpus, &codes(), &ecli_item(CE_ECLI), None).await;
            assert_eq!(
                resolution.outcome,
                unresolvable_outcome(Note::CouldNotConfirm { index: "CETAT" })
            );
            assert_eq!(corpus.calls_of("search"), 0);
            assert_eq!(corpus.calls_of("find_by_number"), 1);
        }

        #[test]
        fn title_numbers_reads_the_numbers_after_the_date() {
            let both = ["194658", "196116"];
            for (title, want) in [
                (ROUQUETTE_TITLE, &both[..]),
                (SARRAN_TITLE, &["200286", "200287"][..]),
                (
                    "Conseil d'État, 6ème - 5ème chambres réunies, 31/05/2024, 467427",
                    &["467427"][..],
                ),
                (NOISE_TITLE, &["322484"][..]),
                ("Conseil d'Etat, du 5 mars 1999, 194658,196116", &both[..]),
                ("Conseil d'Etat, du 5 mars 1999, 194658 et 196116", &both[..]),
                ("Conseil d'Etat, du 5 mars 1999, 194658/196116", &both[..]),
                ("Conseil d'Etat, du 5 mars 1999, 194658-196116", &both[..]),
                ("Conseil d'Etat, du 5 mars 1999, 194658\u{a0}196116", &both[..]),
                // Sans date lisible, ou sans rien après elle : aucun numéro.
                ("Conseil d'Etat, 194658 196116", &[][..]),
                ("Conseil d'Etat, du 5 mars 1999", &[][..]),
                ("", &[][..]),
            ] {
                assert_eq!(title_numbers(title), want, "{title:?}");
            }
        }

        #[test]
        fn title_numbers_ignores_digits_before_the_date_and_the_year() {
            for (title, want) in [
                ("Conseil d'Etat, 10/ 8 SSR, du 25 mars 1988, 65022", &["65022"][..]),
                (
                    "Conseil d'Etat, 7 / 5 SSR, du 28 décembre 2001, 216642, mentionné aux tables du recueil Lebon",
                    &["216642"][..],
                ),
                (
                    "Conseil d'État, 2ème - 7ème chambres réunies, 29/05/2026, 506507",
                    &["506507"][..],
                ),
                // L'année du segment de date n'est jamais un numéro ; une année égale au numéro
                // n'est lue que dans le segment qui suit la date.
                ("Conseil d'Etat, Assemblée, du 5 mars 1999, 194658", &["194658"][..]),
                ("Conseil d'Etat, du 5 mars 1999, 1999", &["1999"][..]),
                // Seuls les jetons de 4 à 6 chiffres sont des numéros.
                ("Conseil d'Etat, du 5 mars 1999, 123 1234567 12345", &["12345"][..]),
                ("Conseil d'Etat, du 5 mars 1999, 12PA03899 410000", &["410000"][..]),
            ] {
                assert_eq!(title_numbers(title), want, "{title:?}");
            }
        }

        #[test]
        fn title_numbers_on_real_titles_of_every_shape() {
            for (title, want) in [
                ("Conseil d'Etat, 10/ 8 SSR, du 25 mars 1988, 65022", vec!["65022"]),
                (
                    "Conseil d'Etat, 8 / 3 SSR, du 20 octobre 1989, 108243, publié au recueil Lebon",
                    vec!["108243"],
                ),
                (MODERN_TITLE, vec!["393099"]),
                ("Conseil d'État, 5ème chambre, 29/05/2026, 506507", vec!["506507"]),
            ] {
                assert_eq!(title_numbers(title), want, "{title:?}");
            }
        }

        #[test]
        fn a_modern_joined_title_carries_only_the_first_number() {
            assert_eq!(title_numbers(MODERN_TITLE), ["393099"]);
        }

        #[tokio::test]
        async fn bofip_citations_resolve_via_tax_doctrine_with_zero_piste_calls() {
            use crate::testing::{DoctrineRequest, FakeDoctrine, fixtures::bofip};

            let corpus = FakeCorpus::new();
            let codes = CodeTable::empty();
            let parse_one = |text: &str| parse(text).into_iter().next().unwrap();

            // 1. Citation BOFiP sans date ni paragraphe -> verified + texte officiel.
            let doctrine = FakeDoctrine::new();
            let doc = bofip::doc(3369, "Doctrine fiscale officielle.");
            doctrine.push_get(Ok(vec![doc.clone()]));
            let res = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20"), None)
                .await;
            assert_eq!(res.official.as_deref(), Some("Doctrine fiscale officielle."));
            assert_eq!(
                res.outcome,
                Outcome::Verified {
                    record: ResolvedRecord::of_doctrine(&doc),
                    confidence: Confidence::High,
                    note: None,
                }
            );
            assert_eq!(doctrine.seen_requests(), [DoctrineRequest::Get(bofip::id())]);
            assert_eq!(corpus.calls(), 0);

            // 2. Citation datée avec paragraphe -> appelle `get` puis `get_version`, note paragraphe.
            let doctrine = FakeDoctrine::new();
            let past = DoctrineDoc {
                valid_from: CivilDate::new(2013, 1, 21),
                valid_to: CivilDate::new(2023, 5, 24),
                ..bofip::doc(3369, "Ancienne doctrine.")
            };
            doctrine.push_get(Ok(vec![doc.clone()]));
            doctrine.push_get_version(Ok(past.clone()));
            let res = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20-20150601 § 120"), None)
                .await;
            assert_eq!(res.official.as_deref(), Some("Ancienne doctrine."));
            assert_eq!(
                res.outcome,
                Outcome::Verified {
                    record: ResolvedRecord::of_doctrine(&past),
                    confidence: Confidence::High,
                    note: Some(Note::BofipParagraphNotChecked),
                }
            );
            assert_eq!(
                doctrine.seen_requests(),
                [
                    DoctrineRequest::Get(bofip::id()),
                    DoctrineRequest::GetVersion {
                        id: bofip::id(),
                        publication_id: doc.publication_id,
                        version_date: CivilDate::new(2015, 6, 1).unwrap(),
                    },
                ]
            );

            // 3. Date passée via `at` (paramètre `date` de `fr_resolve`) : antérieure à 2012-09-12
            // -> Unresolvable sans appel ; future (dans la même année mais après `today`) -> Invalid.
            let doctrine = FakeDoctrine::new();
            let res_old = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(
                    &parse_one("BOI-ENR-DMTG-10-50-20"),
                    Some(VersionDate::parse("2012-09-11").unwrap()),
                )
                .await;
            assert_eq!(
                res_old.outcome,
                Outcome::Unresolvable {
                    note: Note::BofipNotFound {
                        id: bofip::ID.to_owned(),
                        date: CivilDate::new(2012, 9, 11),
                    }
                }
            );
            let res_future = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(
                    &parse_one("BOI-ENR-DMTG-10-50-20"),
                    Some(VersionDate::parse("2026-12-31").unwrap()),
                )
                .await;
            assert_eq!(
                res_future.outcome,
                Outcome::Invalid { note: Note::Impossible { fact: "The date is in the future" } }
            );
            assert_eq!(doctrine.calls(), 0);

            // 3b. `at == today` (borne haute exacte) est acceptée et appelle `get_version`.
            let doctrine = FakeDoctrine::new();
            doctrine.push_get(Ok(vec![doc.clone()]));
            doctrine.push_get_version(Ok(doc.clone()));
            let res_today = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20"), Some(today()))
                .await;
            assert_eq!(
                res_today.outcome,
                Outcome::Verified {
                    record: ResolvedRecord::of_doctrine(&doc),
                    confidence: Confidence::High,
                    note: None,
                }
            );

            assert_eq!(corpus.calls(), 0);
        }

        #[tokio::test]
        async fn bofip_citations_guard_candidates_identity_and_errors() {
            use crate::testing::{FakeDoctrine, fixtures::bofip};

            let corpus = FakeCorpus::new();
            let codes = CodeTable::empty();
            let parse_one = |text: &str| parse(text).into_iter().next().unwrap();
            let doc = bofip::doc(3369, "Doctrine fiscale officielle.");

            // 4. Plusieurs publications sous un même identifiant -> Candidates plafonnés à
            // MAX_CANDIDATES (`n` garde le total) et URL canonique de secours si `source_url` manque.
            let doctrine = FakeDoctrine::new();
            let mut docs_many: Vec<DoctrineDoc> = (1..=10).map(|n| bofip::doc(n, "X")).collect();
            docs_many[0].source_url = None;
            doctrine.push_get(Ok(docs_many.clone()));
            let res_multi = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20"), None)
                .await;
            let expected_items: Vec<Candidate> = docs_many
                .iter()
                .take(MAX_CANDIDATES)
                .map(|d| Candidate {
                    kind: CandidateKind::Bofip,
                    record: ResolvedRecord::of_doctrine(d),
                    confidence: Confidence::Medium,
                })
                .collect();
            assert_eq!(
                expected_items[0].record.source_url,
                "https://bofip.impots.gouv.fr/bofip/1-PGP.html"
            );
            assert_eq!(
                res_multi.outcome,
                Outcome::Candidates { items: expected_items, note: Note::Candidates { n: 10 } }
            );

            // 5. Défense en profondeur : trop de publications, identifiant étranger sur `get`,
            // ou identifiant / numéro de publication étranger sur `get_version` -> Upstream.
            let upstream = Outcome::Unresolvable {
                note: Note::NotChecked { reason: NotCheckedReason::Upstream },
            };
            let doctrine = FakeDoctrine::new();
            doctrine.push_get(Ok((1..=11).map(|n| bofip::doc(n, "X")).collect()));
            let r_too_many = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20"), None)
                .await;
            assert_eq!(r_too_many.outcome, upstream);

            let doctrine = FakeDoctrine::new();
            let foreign = DoctrineDoc {
                id: lf_domain::doctrine::BoiId::parse("BOI-IR-LIQ-20-10").unwrap(),
                ..bofip::doc(3369, "Autre")
            };
            doctrine.push_get(Ok(vec![foreign.clone()]));
            let r_foreign = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20"), None)
                .await;
            assert_eq!(r_foreign.outcome, upstream);

            for bad_version in [foreign, bofip::doc(9999, "Mauvais numéro")] {
                let doctrine = FakeDoctrine::new();
                doctrine.push_get(Ok(vec![doc.clone()]));
                doctrine.push_get_version(Ok(bad_version));
                let r_bad_ver = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                    .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20-20150601"), None)
                    .await;
                assert_eq!(r_bad_ver.outcome, upstream);
            }

            // 6. Liste vide, NotFound, Disabled (`LF_BOFIP=off`), Timeout, et échec `get_version`.
            let doctrine = FakeDoctrine::new();
            doctrine.push_get(Ok(Vec::new()));
            let r_empty = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20"), None)
                .await;
            assert_eq!(
                r_empty.outcome,
                Outcome::Unresolvable {
                    note: Note::BofipNotFound { id: bofip::ID.to_owned(), date: None }
                }
            );

            let r_off = Resolver::new(&corpus, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20"), None)
                .await;
            assert_eq!(r_off.outcome, Outcome::Unresolvable { note: Note::BofipDisabled });

            let doctrine = FakeDoctrine::new();
            doctrine.push_get(Err(DoctrineError::Timeout));
            let r_err = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20"), None)
                .await;
            assert_eq!(
                r_err.outcome,
                Outcome::Unresolvable {
                    note: Note::NotChecked { reason: NotCheckedReason::Upstream }
                }
            );

            let doctrine = FakeDoctrine::new();
            doctrine.push_get(Ok(vec![doc]));
            doctrine.push_get_version(Err(DoctrineError::NotFound));
            let r_ver_nf = Resolver::with_doctrine(&corpus, &doctrine, today(), &codes)
                .resolve_ref(&parse_one("BOI-ENR-DMTG-10-50-20-20130101"), None)
                .await;
            assert_eq!(
                r_ver_nf.outcome,
                Outcome::Unresolvable {
                    note: Note::BofipNotFound {
                        id: bofip::ID.to_owned(),
                        date: CivilDate::new(2013, 1, 1),
                    }
                }
            );
            assert_eq!(corpus.calls(), 0);
        }
    }
}
