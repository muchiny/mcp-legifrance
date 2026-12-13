//! Couverture déclarée du connecteur (`coverage.py`, élément 9 du canon `MateMatic`).
//!
//! Invariant : la liste des lacunes connues n'est jamais vide — une liste vide
//! voudrait dire « personne n'a vérifié », pas « aucune lacune » (`coverage.py:1-8`).
//!
//! La forme livrée est gardée (D11 du plan « fin du projet », qui tranche M1-D20) ; la fonction
//! pure [`coverage`] la remplit (03 §4.8) : le catalogue statique des lacunes FR-001 à FR-009 et
//! les lacunes calculées FR-101 à FR-113 d'après l'environnement, la configuration
//! ([`ConfigFacts`]) et les fonds servis. Le domaine ne nomme aucun outil MCP : une famille porte
//! le nom du fond (`Fond::name`), et c'est l'adapter MCP qui rattache libellé et outils à ce
//! fond. De même, une lacune nomme le fond concerné dans `family`, vide quand elle vaut pour le
//! connecteur entier.
//!
//! La doctrine fiscale (BOFiP, ADR-0028) n'est pas un fond de Légifrance : son état
//! ([`DoctrineSource`]) ne crée aucune famille ici et ne change jamais le statut. Il donne une
//! lacune de famille [`DOCTRINE_FAMILY`] (FR-106 ou FR-107) et reformule trois lacunes ; tant
//! que le serveur ne sert aucun outil du BOFiP, la couverture est celle d'avant, mot pour mot.
//!
//! Les fiches de Service-Public (ADR-0033) suivent le même chemin à part : leur état
//! ([`GuidanceSource`]) donne une lacune de famille [`GUIDANCE_FAMILY`] (FR-108 ou FR-109), après
//! celle du BOFiP, sans changer le statut, les familles ni aucune autre lacune. Le domaine la
//! calcule pour toute surface ; la vue l'écarte hors de la v0.3 (05 §5.8).
//!
//! Judilibre (ADR-0035) suit le même chemin : son état ([`JudilibreSource`]) donne une lacune de
//! famille [`JUDILIBRE_FAMILY`] (FR-110 ou FR-111). FR-005 garde le texte du catalogue ; la vue
//! de la v0.3 lui substitue [`judilibre_fr005`].
//!
//! Le droit européen (EUR-Lex, CJUE, CEDH, ADR-0043) suit le même chemin : son état
//! ([`EuLawSource`]) donne une lacune de famille [`EU_LAW_FAMILY`] (FR-112 ou FR-113), en dernier.
//!
//! De même, FR-009 garde le texte du catalogue (et sa reformulation du BOFiP) dans le domaine ;
//! la vue de la v0.3 lui substitue [`fr009_excluding_jufi`] pour nommer l'exclusion des
//! juridictions financières (`JUFI`) sans lister UE/CJUE/CEDH comme exclus, sans toucher aux
//! surfaces v0.1 et v0.2 (jalons MF et MEU, 05 §5.8).

use std::fmt;

use crate::{date::CivilDate, error::DomainError, fond::Fond};

/// État de la source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageStatus {
    /// Source joignable.
    Ok,
    /// Source partiellement joignable.
    Degraded,
    /// Source injoignable.
    Failed,
}

/// Famille de données exposée.
///
/// Forme reprise de `CoverageFamily` de la référence (`coverage.py:29-33`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageFamily {
    /// Nom de la famille : pour [`coverage`], le nom du fond servi (`Fond::name`, ex. `LODA`).
    pub name: String,
    /// Outil(s) qui y donnent accès. [`coverage`] le laisse vide : le domaine ne nomme pas les
    /// outils MCP, l'adapter les rattache au fond.
    pub tool: String,
    /// Source officielle.
    pub source: String,
    /// Date de capture, absente pour une interrogation en direct.
    pub captured_at: Option<CivilDate>,
    /// Interrogée en direct plutôt que depuis un instantané.
    pub live: bool,
}

/// Lacune connue et moyen de la contourner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageGap {
    /// Identifiant stable, ex. `FR-001`.
    pub id: String,
    /// Famille concernée. Pour [`coverage`], le nom du fond (`Fond::name`, ex. `ACCO`) ou une
    /// chaîne vide quand la lacune vaut pour le connecteur entier.
    pub family: String,
    /// Ce qui manque.
    pub missing: String,
    /// Où aller à la place.
    pub fallback: String,
}

/// Environnement de l'API PISTE interrogée.
///
/// Seul type d'environnement du workspace : il n'existe pas de double (R3), de sorte que
/// l'adapter PISTE, le cache et l'audit l'emploient sans dépendre les uns des autres.
/// La lecture de `LF_PISTE_ENV` n'appartient pas au domaine : elle se fait dans `lf-app`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PisteEnvironment {
    /// Bac à sable de PISTE.
    Sandbox,
    /// Production de PISTE.
    Production,
}

impl PisteEnvironment {
    /// Nom de l'environnement, valeur de `LF_PISTE_ENV`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Production => "production",
        }
    }
}

impl fmt::Display for PisteEnvironment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Couverture du connecteur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    status: CoverageStatus,
    as_of_note: String,
    families: Vec<CoverageFamily>,
    known_gaps: Vec<CoverageGap>,
}

impl Coverage {
    /// Construit la déclaration.
    ///
    /// # Errors
    ///
    /// [`DomainError::EmptyCoverageGaps`] si `known_gaps` est vide.
    pub fn new(
        status: CoverageStatus,
        as_of_note: String,
        families: Vec<CoverageFamily>,
        known_gaps: Vec<CoverageGap>,
    ) -> Result<Self, DomainError> {
        Self { status, as_of_note, families, known_gaps }.checked()
    }

    /// La déclaration, si elle nomme au moins une lacune. Le contrôle vit ici et non dans
    /// `new`, que cargo-mutants ne mute jamais (`CONTRIBUTING.md`).
    fn checked(self) -> Result<Self, DomainError> {
        let has_gaps = !self.known_gaps.is_empty();
        has_gaps.then_some(self).ok_or(DomainError::EmptyCoverageGaps)
    }

    /// État de la source.
    pub fn status(&self) -> CoverageStatus {
        self.status
    }

    /// Ce que signifient (et ne garantissent pas) les dates.
    pub fn as_of_note(&self) -> &str {
        &self.as_of_note
    }

    /// Familles exposées.
    pub fn families(&self) -> &[CoverageFamily] {
        &self.families
    }

    /// Lacunes connues, jamais vides.
    pub fn known_gaps(&self) -> &[CoverageGap] {
        &self.known_gaps
    }
}

/// État de la source de doctrine fiscale (BOFiP, ADR-0028), tel que la couverture le lit : un
/// fait à trois états, pas un booléen. Il ne change jamais le statut : le BOFiP n'est pas un fond
/// de Légifrance, et il se lit sans identifiants PISTE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DoctrineSource {
    /// Le serveur ne sert aucun outil du BOFiP : la couverture n'en dit rien, et ses textes sont
    /// ceux d'avant le jalon MB.
    #[default]
    NotServed,
    /// Source active : lacune FR-106 (recherche sur les publications en vigueur ; historique via
    /// `version_date` pour les pages présentes dans `bofip-vigueur`, hors publications retirées).
    Active,
    /// Source coupée (`LF_BOFIP=off`, valeur invalide ou mode hors ligne) : lacune FR-107.
    Off,
}

/// Famille (`family`) des lacunes du BOFiP, qui n'est pas un fond de Légifrance.
pub const DOCTRINE_FAMILY: &str = "BOFIP";

/// État de la source des fiches de Service-Public (ADR-0033), tel que la couverture le lit : un
/// fait à trois états, comme [`DoctrineSource`], et sans plus d'effet sur le statut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GuidanceSource {
    /// Le serveur ne sert aucun outil de Service-Public : la couverture n'en dit rien.
    #[default]
    NotServed,
    /// Source active : lacune FR-108 (recherche sur les titres et résumés, version du jour).
    Active,
    /// Source coupée (`LF_SERVICE_PUBLIC=off`, valeur invalide ou mode hors ligne) : lacune
    /// FR-109.
    Off,
}

/// Famille (`family`) des lacunes de Service-Public, qui n'est pas un fond de Légifrance.
pub const GUIDANCE_FAMILY: &str = "SERVICE_PUBLIC";

/// État de la source Judilibre (ADR-0035), tel que la couverture le lit : un fait à trois états,
/// comme [`GuidanceSource`], et sans plus d'effet sur le statut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum JudilibreSource {
    /// Le serveur ne sert aucun outil de Judilibre : la couverture n'en dit rien.
    #[default]
    NotServed,
    /// Source active : lacune FR-110 (bêta, juridictions judiciaires seules).
    Active,
    /// Source coupée (`LF_JUDILIBRE=off`, valeur invalide ou mode hors ligne) : lacune FR-111.
    Off,
}

/// Famille (`family`) des lacunes de Judilibre, qui n'est pas un fond de Légifrance.
pub const JUDILIBRE_FAMILY: &str = "JUDILIBRE";

/// État de la source de droit européen (EUR-Lex, CJUE, CEDH ; ADR-0043), tel que la couverture le
/// lit : un fait à trois états, comme [`JudilibreSource`], et sans plus d'effet sur le statut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EuLawSource {
    /// Le serveur ne sert aucun outil du droit européen : la couverture n'en dit rien.
    #[default]
    NotServed,
    /// Source active : lacune FR-112 (titres/métadonnées CELLAR sensibles aux accents, repli EN
    /// sur HUDOC, réutilisation HUDOC non commerciale).
    Active,
    /// Source coupée (`LF_EU_LAW=off`, valeur invalide ou mode hors ligne) : lacune FR-113.
    Off,
}

/// Famille (`family`) des lacunes du droit européen, qui n'est pas un fond de Légifrance.
pub const EU_LAW_FAMILY: &str = "EU_LAW";

/// Ce que la configuration du processus apprend à la couverture (03 §4.8) : huit faits, sans
/// secret ni phrase. La liste des problèmes détectés reste dans `lf-application`
/// (`ConfigurationState`) et n'entre pas dans le domaine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "quatre faits indépendants, chacun donnant sa lacune FR-102 à FR-105 : aucune machine à états ne les range"
)]
pub struct ConfigFacts {
    /// Les identifiants PISTE sont présents (FR-102 sinon).
    pub credentials_configured: bool,
    /// Un hôte hors des quatre hôtes officiels est configuré (FR-103).
    pub custom_host: bool,
    /// Au moins un problème de configuration est détecté, mode dégradé compris (FR-104).
    pub has_problems: bool,
    /// La source des textes est l'instantané local de l'index DILA (LEGI seul), non PISTE en
    /// direct (FR-105) : la couverture le dit, et son statut n'est jamais `Ok`.
    pub local_snapshot: bool,
    /// État de la source de doctrine fiscale (FR-106 active, FR-107 coupée), sans effet sur le
    /// statut.
    pub doctrine: DoctrineSource,
    /// État de la source des fiches de Service-Public (FR-108 active, FR-109 coupée), sans effet
    /// sur le statut.
    pub guidance: GuidanceSource,
    /// État de la source Judilibre (FR-110 active, FR-111 coupée), sans effet sur le statut.
    pub judilibre: JudilibreSource,
    /// État de la source droit européen (FR-112 active, FR-113 coupée), sans effet sur le statut.
    pub eu_law: EuLawSource,
}

/// Source des données de chaque famille (`SOURCE`, `coverage.py:57`).
pub const SOURCE: &str = "legifrance.gouv.fr via the PISTE API";

/// Source des données de chaque famille quand la source des textes est l'index local DILA
/// ([`ConfigFacts::local_snapshot`]) : un instantané des dumps LEGI, pas une interrogation en
/// direct de PISTE.
pub const SNAPSHOT_SOURCE: &str =
    "local snapshot of the DILA LEGI dumps (laws, decrees and codes), not queried live";

/// Ce que signifient, et ne garantissent pas, les dates (`AS_OF_NOTE`, `coverage.py:59-63`) :
/// la valeur `as_of_note` de `fr_coverage` (05 §5.8), mot pour mot.
pub const AS_OF_NOTE: &str = "Data is queried live against the source, so there is no local snapshot date. \
Any date on a record states when the source published it - not that this connector verified the \
text is still in force today.";

/// Ce que signifient, et ne garantissent pas, les dates quand la source est l'index local DILA :
/// la valeur `as_of_note` de `fr_coverage` en mode instantané. Elle ne dit plus « interrogé en
/// direct » : le dump peut être périmé, et sa date n'est pas rendue.
pub const SNAPSHOT_AS_OF_NOTE: &str = "Data comes from a local snapshot of the DILA LEGI dumps, not from a live query: texts published or \
amended after the dump are missing, and the dump date is not reported. Any date on a record states \
when the source published it - not that this connector verified the text is still in force today.";

/// Texte d'une lacune du catalogue (05 §5.8) : `fond` est le fond concerné, `None` quand elle
/// vaut pour le connecteur entier.
struct GapText {
    id: &'static str,
    fond: Option<Fond>,
    missing: &'static str,
    fallback: &'static str,
}

impl GapText {
    /// La lacune telle que `Coverage` la porte : `family` nomme le fond, vide sans fond.
    fn to_gap(&self) -> CoverageGap {
        CoverageGap {
            id: self.id.to_owned(),
            family: self.fond.map(Fond::name).unwrap_or_default().to_owned(),
            missing: self.missing.to_owned(),
            fallback: self.fallback.to_owned(),
        }
    }
}

/// Catalogue statique FR-001 à FR-009 (05 §5.8). FR-007 est levée dès que `Fond::Jorf` figure
/// parmi les fonds servis (ADR-0041) ; elle reste déclarée lorsque `JORF` n'est pas servi (mode
/// hors ligne DILA, ou surfaces v0.1 et v0.2).
const STATIC_GAPS: [GapText; 9] = [
    GapText {
        id: "FR-001",
        fond: None,
        missing: "The API returns no native ELI for legislation.",
        fallback: "Cite source_url; never build an /eli/ path.",
    },
    GapText {
        id: "FR-002",
        fond: None,
        missing: "Legal force for a given case is not evaluated: texts are returned as published.",
        fallback: "Check etat, validity dates and transitional provisions on the record itself.",
    },
    GapText {
        id: "FR-003",
        fond: Some(Fond::Acco),
        missing: "The full text of company agreements is only a .docx attachment and is not returned.",
        fallback: "Send the user to source_url.",
    },
    GapText {
        id: "FR-004",
        fond: Some(Fond::Cetat),
        missing: "Many CAA and TA decisions have no ECLI, and tribunal decisions are only partly published.",
        fallback: "Cite citation and source_url; never invent an ECLI.",
    },
    GapText {
        id: "FR-005",
        fond: Some(Fond::Juri),
        missing: "Only a selection of courts of appeal and almost no first-instance decisions are on Légifrance; Judilibre is not integrated.",
        fallback: "Search Judilibre (Cour de cassation open data) for other judicial decisions.",
    },
    GapText {
        id: "FR-006",
        fond: Some(Fond::Juri),
        missing: "Published decisions are pseudonymised (JURI) and CNIL texts redacted: party names are replaced.",
        fallback: "Do not try to re-identify parties.",
    },
    GapText {
        id: "FR-007",
        fond: None,
        missing: "The Journal officiel (JORF) fond is not searchable yet.",
        fallback: "Search LODA: consolidated texts carry their JO reference.",
    },
    GapText {
        id: "FR-008",
        fond: None,
        missing: "Search pages hold at most 100 hits and results beyond 10,000 are not reachable.",
        fallback: "Narrow the query (match=all or exact, date_from/date_to).",
    },
    GapText {
        id: "FR-009",
        fond: None,
        missing: "Not covered: EU law, CJEU and ECHR case law, doctrine, circulars, parliamentary documents.",
        fallback: "Use EUR-Lex, HUDOC or the relevant official source.",
    },
];

/// FR-101 : environnement bac à sable (D-18).
const SANDBOX_GAP: GapText = GapText {
    id: "FR-101",
    fond: None,
    missing: "Running on the PISTE sandbox: data may differ from production and availability is not guaranteed.",
    fallback: "Set LF_PISTE_ENV=production with production credentials.",
};

/// FR-102 : identifiants absents.
const NO_CREDENTIALS_GAP: GapText = GapText {
    id: "FR-102",
    fond: None,
    missing: "PISTE credentials are not configured: every tool except fr_coverage fails with config_error.",
    fallback: "Set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET.",
};

/// FR-103 : hôte hors des quatre hôtes officiels (avertissement `CustomHost`, 00 §1).
const CUSTOM_HOST_GAP: GapText = GapText {
    id: "FR-103",
    fond: None,
    missing: "A custom API host is configured (LF_PISTE_BASE_URL or LF_PISTE_OAUTH_URL): responses may not come from Légifrance.",
    fallback: "Remove the override unless it is intended.",
};

/// FR-104 : configuration invalide, mode dégradé de 00 §1 (dont `EnvMismatch`).
const INVALID_CONFIG_GAP: GapText = GapText {
    id: "FR-104",
    fond: None,
    missing: "The server configuration is invalid (see configuration.problems): every tool except fr_coverage fails with config_error.",
    fallback: "Fix the variables listed in configuration.problems; run mcp-legifrance check-config.",
};

/// FR-105 : source locale, un instantané des dumps LEGI (index DILA, M9, V-180).
const LOCAL_SNAPSHOT_GAP: GapText = GapText {
    id: "FR-105",
    fond: None,
    missing: "Texts come from a local snapshot of the DILA LEGI dumps (laws, decrees and codes only), not from a live query: it may be out of date, and case law, CNIL deliberations and collective or company agreements are not in it.",
    fallback: "Treat an absence as unproven; unset LF_DILA_DIR to query Légifrance live.",
};

/// FR-106 : source BOFiP active. La recherche ne porte que sur les publications en vigueur ; les
/// versions passées sont accessibles par `version_date` sur `fr_get_bofip` pour les publications
/// présentes dans `bofip-vigueur`, pas pour les pages totalement retirées (ADR-0042, V-287).
const DOCTRINE_IN_FORCE_ONLY_GAP: GapText = GapText {
    id: "FR-106",
    fond: None,
    missing: "BOFiP search covers current pages only; publications withdrawn from bofip-vigueur are not served.",
    fallback: "Use fr_get_bofip with version_date for past versions (from 2012-09-12), or check source_url.",
};

/// FR-107 : source BOFiP coupée (`LF_BOFIP=off`, valeur invalide, ou mode hors ligne).
const DOCTRINE_OFF_GAP: GapText = GapText {
    id: "FR-107",
    fond: None,
    missing: "The BOFiP source is turned off (LF_BOFIP, or offline mode): fr_search_bofip and fr_get_bofip fail with config_error.",
    fallback: "The operator can set LF_BOFIP=on; search words are then sent to the DGFiP open data portal.",
};

/// FR-108 : source Service-Public active. La recherche ne lit que les titres et résumés, et
/// seule la version du jour est servie.
const GUIDANCE_TODAY_ONLY_GAP: GapText = GapText {
    id: "FR-108",
    fond: None,
    missing: "Service-Public sheets are searched by their titles and summaries, not their full text, and served as published today, for Particuliers and Entreprendre (not Associations); the first search downloads the day's archive.",
    fallback: "Browse the folders (N... ids) with fr_get_service_public; for the rule at a given date, read the Légifrance texts listed in legal_references.",
};

/// FR-109 : source Service-Public coupée (`LF_SERVICE_PUBLIC=off`, valeur invalide, ou mode hors
/// ligne).
const GUIDANCE_OFF_GAP: GapText = GapText {
    id: "FR-109",
    fond: None,
    missing: "The Service-Public source is turned off (LF_SERVICE_PUBLIC, or offline mode): fr_search_service_public and fr_get_service_public fail with config_error.",
    fallback: "The operator can set LF_SERVICE_PUBLIC=on; the day's archive is then downloaded from the DILA server, and neither search words nor sheet numbers are ever sent.",
};

/// FR-110 : source Judilibre active. La base est en bêta et ne sert que l'ordre judiciaire.
const JUDILIBRE_BETA_GAP: GapText = GapText {
    id: "FR-110",
    fond: None,
    missing: "Judilibre is in beta and serves judicial courts only (no administrative courts); what is published varies by court and period.",
    fallback: "Check the court and date of each decision; for administrative case law, search fond CETAT.",
};

/// FR-111 : source Judilibre coupée (`LF_JUDILIBRE=off`, valeur invalide, ou mode hors ligne).
const JUDILIBRE_OFF_GAP: GapText = GapText {
    id: "FR-111",
    fond: None,
    missing: "The Judilibre source is turned off (LF_JUDILIBRE, or offline mode): fr_search_judilibre and fr_get_judilibre fail with config_error.",
    fallback: "The operator can set LF_JUDILIBRE=on; it needs PISTE credentials and an application subscribed to the Judilibre API (free).",
};

/// FR-112 : source droit européen active (ADR-0043, V-290, V-292).
const EU_LAW_ACTIVE_GAP: GapText = GapText {
    id: "FR-112",
    fond: None,
    missing: "EU law search (CELLAR SPARQL) matches titles and metadata with accent-sensitive words, not full text; some ECHR rulings on HUDOC exist in English only (served with explicit fallback_from=fr), and HUDOC free reuse is for private, informational or educational use only.",
    fallback: "Pass a CELEX, EU/ECHR ECLI or HUDOC id directly to fr_get_eu; check fallback_from and source_url on each record.",
};

/// FR-113 : source droit européen coupée (`LF_EU_LAW=off`, valeur invalide, ou mode hors ligne).
const EU_LAW_OFF_GAP: GapText = GapText {
    id: "FR-113",
    fond: None,
    missing: "The EU law source (EUR-Lex, CJEU, ECHR) is turned off (LF_EU_LAW, or offline mode): fr_search_eu and fr_get_eu fail with config_error.",
    fallback: "The operator can set LF_EU_LAW=on; search words are then sent to publications.europa.eu and hudoc.echr.coe.int (no PISTE account needed).",
};

/// FR-005 telle que la surface qui sert les outils de Judilibre la rend (05 §5.8) : les décisions
/// des juges du fond ne sont plus dites hors d'atteinte. Les autres surfaces gardent le texte du
/// catalogue, à l'octet.
const JUDILIBRE_FR005: GapText = GapText {
    id: "FR-005",
    fond: Some(Fond::Juri),
    missing: "Only a selection of courts of appeal and almost no first-instance decisions are on Légifrance (JURI).",
    fallback: "Search them with fr_search_judilibre (Judilibre, open data of the Cour de cassation).",
};

/// FR-005 reformulée pour la surface qui sert les outils de Judilibre : la vue la substitue à
/// celle du catalogue (05 §5.8), que la source soit active ou coupée.
#[must_use]
pub fn judilibre_fr005() -> CoverageGap {
    JUDILIBRE_FR005.to_gap()
}

/// FR-007 : le fond `JORF` n'est pas servi (mode hors ligne DILA ou surfaces antérieures v0.1/v0.2).
#[must_use]
pub fn fr007_jorf_not_served() -> CoverageGap {
    STATIC_GAPS[6].to_gap()
}

/// FR-009 telle que la surface v0.3 la rend (jalons MF et MEU, ADR-0043, 05 §5.8) : elle reprend
/// la reformulation du BOFiP (doctrine fiscale couverte), retire le droit UE/CJUE/CEDH (désormais
/// servi par `fr_search_eu`/`fr_get_eu`) et cite explicitement les décisions des juridictions
/// financières (`JUFI` : Cour des comptes, chambres régionales et territoriales des comptes, Cour
/// d'appel financière) parmi ce qui n'est pas couvert. Les surfaces v0.1 et v0.2 gardent le texte
/// du catalogue, à l'octet (la borne v0.1 de 3 727 caractères n'a que 16 de marge).
const FR009_EXCLUDING_JUFI: GapText = GapText {
    id: "FR-009",
    fond: None,
    missing: "Not covered: financial court decisions (JUFI: Cour des comptes, regional and territorial chambers of accounts, Cour d'appel financière), doctrine other than the tax doctrine (BOFiP), circulars, parliamentary documents.",
    fallback: "Use the relevant official source (Cour des comptes, Assemblée nationale, Sénat, ministère).",
};

/// FR-009 reformulée pour la surface v0.3 : la vue la substitue à celle du catalogue (05 §5.8,
/// jalon MF) pour déclarer l'exclusion des juridictions financières (`JUFI`).
#[must_use]
pub fn fr009_excluding_jufi() -> CoverageGap {
    FR009_EXCLUDING_JUFI.to_gap()
}

/// Les trois lacunes reformulées quand le serveur sert les outils du BOFiP (05 §5.8) : la
/// doctrine fiscale n'est plus dite non couverte (FR-009), et une configuration PISTE absente ou
/// invalide ne fait plus échouer « tous les outils » (FR-102, FR-104), puisque ceux du BOFiP
/// marchent sans elle. Seul `missing` change.
static WITH_DOCTRINE: [GapText; 3] = [
    GapText {
        id: "FR-009",
        fond: None,
        missing: "Not covered: EU law, CJEU and ECHR case law, doctrine other than the tax doctrine (BOFiP), circulars, parliamentary documents.",
        fallback: "Use EUR-Lex, HUDOC or the relevant official source.",
    },
    GapText {
        id: "FR-102",
        fond: None,
        missing: "PISTE credentials are not configured: every tool that reads Légifrance fails with config_error.",
        fallback: "Set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET.",
    },
    GapText {
        id: "FR-104",
        fond: None,
        missing: "The server configuration is invalid (see configuration.problems): every tool that reads Légifrance fails with config_error.",
        fallback: "Fix the variables listed in configuration.problems; run mcp-legifrance check-config.",
    },
];

/// Le texte de `gap` quand le serveur sert les outils du BOFiP : celui de [`WITH_DOCTRINE`] s'il
/// y en a un pour cet identifiant, sinon `gap` lui-même.
fn reworded(gap: &GapText) -> &GapText {
    WITH_DOCTRINE.iter().find(|other| other.id == gap.id).unwrap_or(gap)
}

/// Lacune du BOFiP : celle de `text`, de famille [`DOCTRINE_FAMILY`].
fn doctrine_gap(text: &GapText) -> CoverageGap {
    CoverageGap { family: DOCTRINE_FAMILY.to_owned(), ..text.to_gap() }
}

/// Lacune de Service-Public : celle de `text`, de famille [`GUIDANCE_FAMILY`].
fn guidance_gap(text: &GapText) -> CoverageGap {
    CoverageGap { family: GUIDANCE_FAMILY.to_owned(), ..text.to_gap() }
}

/// Lacune de Judilibre : celle de `text`, de famille [`JUDILIBRE_FAMILY`].
fn judilibre_gap(text: &GapText) -> CoverageGap {
    CoverageGap { family: JUDILIBRE_FAMILY.to_owned(), ..text.to_gap() }
}

/// Lacune du droit européen : celle de `text`, de famille [`EU_LAW_FAMILY`].
fn eu_law_gap(text: &GapText) -> CoverageGap {
    CoverageGap { family: EU_LAW_FAMILY.to_owned(), ..text.to_gap() }
}

/// Famille d'un fond servi : le nom du fond, sans outil (hors du domaine). Interrogée en direct,
/// sauf depuis l'instantané local, qui n'a pas de date de capture rendue.
fn family_of(fond: Fond, local_snapshot: bool) -> CoverageFamily {
    CoverageFamily {
        name: fond.name().to_owned(),
        tool: String::new(),
        source: if local_snapshot { SNAPSHOT_SOURCE } else { SOURCE }.to_owned(),
        captured_at: None,
        live: !local_snapshot,
    }
}

/// Couverture déclarée du connecteur pour un environnement, une configuration et les fonds
/// servis (03 §4.8, 05 §5.8).
///
/// - **Statut** : `Ok` si les identifiants sont présents, qu'aucun problème n'est détecté et que
///   la source est PISTE en direct, `Degraded` sinon (l'instantané local ne couvre que LEGI et
///   peut être périmé) ; `Failed` n'est jamais produit en v0.x. Un hôte personnalisé est un
///   avertissement, pas un problème : il donne FR-103 sans changer le statut.
/// - **Familles** : une par fond de `served`, dans l'ordre reçu, sans doublon. Interrogées en
///   direct (`SOURCE`), sauf depuis l'instantané local (`SNAPSHOT_SOURCE`, `live: false`).
/// - **Note de date** : `AS_OF_NOTE`, ou `SNAPSHOT_AS_OF_NOTE` depuis l'instantané local.
/// - **Lacunes** : le catalogue FR-001 à FR-009, puis les lacunes calculées dans l'ordre FR-101
///   (bac à sable), FR-102 (identifiants absents), FR-103 (hôte personnalisé), FR-104 (problème
///   de configuration), FR-105 (instantané local, LEGI seul), puis celle du BOFiP : FR-106
///   (source active) ou FR-107 (source coupée), puis celle de Service-Public : FR-108 (source
///   active) ou FR-109 (source coupée), puis celle de Judilibre : FR-110 (source active) ou
///   FR-111 (source coupée). Jamais vide.
/// - **BOFiP** ([`ConfigFacts::doctrine`]) : sans effet sur le statut, les familles et la note
///   de date. Quand le serveur sert ses outils, FR-009, FR-102 et FR-104 prennent leur texte
///   reformulé ; sinon, tout est rendu comme avant le jalon MB.
/// - **Service-Public** ([`ConfigFacts::guidance`]) : sa seule lacune, après celle du BOFiP ;
///   rien d'autre ne change.
/// - **Judilibre** ([`ConfigFacts::judilibre`]) : sa seule lacune, après Service-Public ; rien
///   d'autre ne change. FR-005 garde ici le texte du catalogue : la vue la reformule
///   ([`judilibre_fr005`]) à la surface qui sert les outils de Judilibre.
/// - **Droit européen** ([`ConfigFacts::eu_law`], jalon MEU) : ajoute FR-112 (source active) ou
///   FR-113 (source coupée) en dernier ; la vue de la v0.3 ajoute la famille `EU_LAW` et
///   substitue [`fr009_excluding_jufi`] à FR-009 (qui retire l'UE/CJUE/CEDH des exclusions tout
///   en gardant les juridictions financières `JUFI`).
/// - **Juridictions financières** (jalon MF) : FR-009 garde ici le texte du catalogue (ou sa
///   reformulation du BOFiP) ; la vue de la v0.3 lui substitue [`fr009_excluding_jufi`].
#[must_use]
pub fn coverage(env: PisteEnvironment, facts: &ConfigFacts, served: &[Fond]) -> Coverage {
    let healthy = facts.credentials_configured && !facts.has_problems && !facts.local_snapshot;
    let status = if healthy { CoverageStatus::Ok } else { CoverageStatus::Degraded };

    let mut families: Vec<CoverageFamily> = Vec::with_capacity(served.len());
    for &fond in served {
        if families.iter().all(|family| family.name != fond.name()) {
            families.push(family_of(fond, facts.local_snapshot));
        }
    }

    let computed = [
        (env == PisteEnvironment::Sandbox, &SANDBOX_GAP),
        (!facts.credentials_configured, &NO_CREDENTIALS_GAP),
        (facts.custom_host, &CUSTOM_HOST_GAP),
        (facts.has_problems, &INVALID_CONFIG_GAP),
        (facts.local_snapshot, &LOCAL_SNAPSHOT_GAP),
    ];
    let doctrine_served = facts.doctrine != DoctrineSource::NotServed;
    let of_doctrine = match facts.doctrine {
        DoctrineSource::NotServed => None,
        DoctrineSource::Active => Some(&DOCTRINE_IN_FORCE_ONLY_GAP),
        DoctrineSource::Off => Some(&DOCTRINE_OFF_GAP),
    };
    let of_guidance = match facts.guidance {
        GuidanceSource::NotServed => None,
        GuidanceSource::Active => Some(&GUIDANCE_TODAY_ONLY_GAP),
        GuidanceSource::Off => Some(&GUIDANCE_OFF_GAP),
    };
    let of_judilibre = match facts.judilibre {
        JudilibreSource::NotServed => None,
        JudilibreSource::Active => Some(&JUDILIBRE_BETA_GAP),
        JudilibreSource::Off => Some(&JUDILIBRE_OFF_GAP),
    };
    let of_eu_law = match facts.eu_law {
        EuLawSource::NotServed => None,
        EuLawSource::Active => Some(&EU_LAW_ACTIVE_GAP),
        EuLawSource::Off => Some(&EU_LAW_OFF_GAP),
    };
    let jorf_served = served.contains(&Fond::Jorf);
    let known_gaps = STATIC_GAPS
        .iter()
        .filter(|gap| !(jorf_served && gap.id == "FR-007"))
        .chain(computed.into_iter().filter_map(|(active, gap)| active.then_some(gap)))
        .map(|gap| if doctrine_served { reworded(gap) } else { gap })
        .map(GapText::to_gap)
        .chain(of_doctrine.map(doctrine_gap))
        .chain(of_guidance.map(guidance_gap))
        .chain(of_judilibre.map(judilibre_gap))
        .chain(of_eu_law.map(eu_law_gap))
        .collect();

    let as_of_note = if facts.local_snapshot { SNAPSHOT_AS_OF_NOTE } else { AS_OF_NOTE };

    // Construction directe : le catalogue statique n'est jamais vide (test `gaps_never_empty`).
    Coverage { status, as_of_note: as_of_note.to_owned(), families, known_gaps }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn environment_names_are_the_env_values() {
        assert_eq!(PisteEnvironment::Sandbox.name(), "sandbox");
        assert_eq!(PisteEnvironment::Production.name(), "production");
    }

    #[test]
    fn environment_displays_its_name() {
        assert_eq!(PisteEnvironment::Sandbox.to_string(), "sandbox");
        assert_eq!(PisteEnvironment::Production.to_string(), "production");
    }

    #[test]
    fn environment_hashes_by_value() {
        // trois valeurs dont un doublon : l'égalité et l'empreinte vont par valeur
        let set: HashSet<PisteEnvironment> =
            [PisteEnvironment::Sandbox, PisteEnvironment::Production, PisteEnvironment::Sandbox]
                .into_iter()
                .collect();
        assert_eq!(set.len(), 2);
        assert!(set.contains(&PisteEnvironment::Sandbox));
        assert!(set.contains(&PisteEnvironment::Production));
        assert_ne!(PisteEnvironment::Sandbox, PisteEnvironment::Production);
    }

    #[test]
    fn environment_is_copy() {
        let a = PisteEnvironment::Production;
        let b = a; // `a` reste employable : le test cesse de compiler si `Copy` disparaît
        assert_eq!(a, b);
    }

    fn gap() -> CoverageGap {
        CoverageGap {
            id: "FR-001".into(),
            family: "Legislation (LODA, codes)".into(),
            missing: "native ELI".into(),
            fallback: "Cite source_url; never build an /eli/ path.".into(),
        }
    }

    fn family() -> CoverageFamily {
        CoverageFamily {
            name: "Case law (JURI)".into(),
            tool: "fr_get_decision".into(),
            source: "legifrance.gouv.fr via the PISTE API".into(),
            captured_at: None,
            live: true,
        }
    }

    #[test]
    fn config_facts_are_plain_copyable_values() {
        let facts = HEALTHY;
        let copy = facts; // `facts` reste employable : le test cesse de compiler sans `Copy`
        assert_eq!(facts, copy);
        assert_ne!(facts, ConfigFacts { custom_host: true, ..facts });
        assert_ne!(facts, ConfigFacts { local_snapshot: true, ..facts });
        assert!(format!("{facts:?}").contains("credentials_configured: true"));
    }

    /// Configuration saine : identifiants présents, ni hôte personnalisé, ni problème, PISTE en
    /// direct.
    const HEALTHY: ConfigFacts = ConfigFacts {
        credentials_configured: true,
        custom_host: false,
        has_problems: false,
        local_snapshot: false,
        doctrine: DoctrineSource::NotServed,
        guidance: GuidanceSource::NotServed,
        judilibre: JudilibreSource::NotServed,
        eu_law: EuLawSource::NotServed,
    };

    /// Les seize combinaisons de faits de configuration, sans outil du BOFiP servi.
    fn all_facts() -> Vec<ConfigFacts> {
        let flags = [false, true];
        flags
            .into_iter()
            .flat_map(|credentials_configured| {
                flags.into_iter().flat_map(move |custom_host| {
                    flags.into_iter().flat_map(move |has_problems| {
                        flags.into_iter().map(move |local_snapshot| ConfigFacts {
                            credentials_configured,
                            custom_host,
                            has_problems,
                            local_snapshot,
                            doctrine: DoctrineSource::NotServed,
                            guidance: GuidanceSource::NotServed,
                            judilibre: JudilibreSource::NotServed,
                            eu_law: EuLawSource::NotServed,
                        })
                    })
                })
            })
            .collect()
    }

    fn ids(c: &Coverage) -> Vec<&str> {
        c.known_gaps().iter().map(|gap| gap.id.as_str()).collect()
    }

    fn gap_of<'a>(c: &'a Coverage, id: &str) -> &'a CoverageGap {
        c.known_gaps().iter().find(|gap| gap.id == id).unwrap()
    }

    #[test]
    fn coverage_invariants_ported() {
        // Les invariants de la référence (`refuses_empty_gaps` et `exposes_its_parts` ci-dessus,
        // `coverage.py:1-8`) tiennent aussi pour la couverture calculée, quelle que soit l'entrée.
        assert_eq!(
            Coverage::new(CoverageStatus::Ok, "n".into(), vec![family()], vec![]),
            Err(DomainError::EmptyCoverageGaps)
        );
        let served_sets: [&[Fond]; 4] = [&[], &[Fond::Acco], &Fond::ALL, &[Fond::Loda, Fond::Loda]];
        for env in [PisteEnvironment::Sandbox, PisteEnvironment::Production] {
            for facts in all_facts() {
                for served in served_sets {
                    let c = coverage(env, &facts, served);
                    assert!(!c.known_gaps().is_empty(), "{env:?} {facts:?}");
                    let (note, source) = if facts.local_snapshot {
                        (SNAPSHOT_AS_OF_NOTE, SNAPSHOT_SOURCE)
                    } else {
                        (AS_OF_NOTE, SOURCE)
                    };
                    assert_eq!(c.as_of_note(), note);
                    // `Failed` est une énumération de parité, jamais produite en v0.x.
                    assert_ne!(c.status(), CoverageStatus::Failed);
                    // Jamais de date de capture ; en direct, sauf depuis l'instantané local.
                    assert!(c.families().iter().all(|f| f.captured_at.is_none()));
                    assert!(c.families().iter().all(|f| f.live != facts.local_snapshot));
                    assert!(c.families().iter().all(|f| f.source == source));
                    // Les identifiants de lacune sont uniques.
                    let unique: std::collections::HashSet<_> = ids(&c).into_iter().collect();
                    assert_eq!(unique.len(), c.known_gaps().len());
                    // Le résultat respecte le constructeur faillible livré.
                    assert_eq!(
                        Coverage::new(
                            c.status(),
                            c.as_of_note().to_owned(),
                            c.families().to_vec(),
                            c.known_gaps().to_vec()
                        ),
                        Ok(c.clone())
                    );
                }
            }
        }
    }

    #[test]
    fn as_of_note_is_the_reference_text() {
        assert_eq!(AS_OF_NOTE.chars().count(), 202);
        assert!(AS_OF_NOTE.starts_with("Data is queried live against the source"));
        assert!(AS_OF_NOTE.ends_with("is still in force today."));
        assert_eq!(SOURCE, "legifrance.gouv.fr via the PISTE API");
    }

    #[test]
    fn coverage_gaps_fr001_to_fr009() {
        // Sans `Fond::Jorf` (ex. mode hors ligne ou surface antérieure) : tout le catalogue
        // statique FR-001 à FR-009, dans l'ordre.
        let without_jorf: Vec<Fond> = Fond::ALL.into_iter().filter(|&f| f != Fond::Jorf).collect();
        let c = coverage(PisteEnvironment::Production, &HEALTHY, &without_jorf);
        assert_eq!(
            ids(&c),
            [
                "FR-001", "FR-002", "FR-003", "FR-004", "FR-005", "FR-006", "FR-007", "FR-008",
                "FR-009"
            ]
        );
        let table: Vec<(&str, &str, &str, &str)> = c
            .known_gaps()
            .iter()
            .map(|g| (g.id.as_str(), g.family.as_str(), g.missing.as_str(), g.fallback.as_str()))
            .collect();
        assert_eq!(
            table,
            [
                (
                    "FR-001",
                    "",
                    "The API returns no native ELI for legislation.",
                    "Cite source_url; never build an /eli/ path."
                ),
                (
                    "FR-002",
                    "",
                    "Legal force for a given case is not evaluated: texts are returned as published.",
                    "Check etat, validity dates and transitional provisions on the record itself."
                ),
                (
                    "FR-003",
                    "ACCO",
                    "The full text of company agreements is only a .docx attachment and is not returned.",
                    "Send the user to source_url."
                ),
                (
                    "FR-004",
                    "CETAT",
                    "Many CAA and TA decisions have no ECLI, and tribunal decisions are only partly published.",
                    "Cite citation and source_url; never invent an ECLI."
                ),
                (
                    "FR-005",
                    "JURI",
                    "Only a selection of courts of appeal and almost no first-instance decisions are on Légifrance; Judilibre is not integrated.",
                    "Search Judilibre (Cour de cassation open data) for other judicial decisions."
                ),
                (
                    "FR-006",
                    "JURI",
                    "Published decisions are pseudonymised (JURI) and CNIL texts redacted: party names are replaced.",
                    "Do not try to re-identify parties."
                ),
                (
                    "FR-007",
                    "",
                    "The Journal officiel (JORF) fond is not searchable yet.",
                    "Search LODA: consolidated texts carry their JO reference."
                ),
                (
                    "FR-008",
                    "",
                    "Search pages hold at most 100 hits and results beyond 10,000 are not reachable.",
                    "Narrow the query (match=all or exact, date_from/date_to)."
                ),
                (
                    "FR-009",
                    "",
                    "Not covered: EU law, CJEU and ECHR case law, doctrine, circulars, parliamentary documents.",
                    "Use EUR-Lex, HUDOC or the relevant official source."
                ),
            ]
        );
        // Sans JORF, le catalogue statique ne dépend pas des autres fonds servis.
        let nothing_served = coverage(PisteEnvironment::Production, &HEALTHY, &[]);
        assert_eq!(c.known_gaps(), nothing_served.known_gaps());
        assert_eq!(fr007_jorf_not_served(), *gap_of(&c, "FR-007"));
    }

    #[test]
    fn jorf_gap_is_lifted_when_jorf_is_served_and_kept_otherwise() {
        // ADR-0041 : quand `Fond::Jorf` est servi, FR-007 disparaît.
        let with_jorf = coverage(PisteEnvironment::Production, &HEALTHY, &Fond::ALL);
        assert!(with_jorf.known_gaps().iter().all(|g| g.id != "FR-007"));
        assert_eq!(
            ids(&with_jorf),
            ["FR-001", "FR-002", "FR-003", "FR-004", "FR-005", "FR-006", "FR-008", "FR-009"]
        );
        // Sans `Fond::Jorf` (mode hors ligne DILA : LODA + CODE), FR-007 reste présente.
        let offline = coverage(PisteEnvironment::Production, &HEALTHY, &[Fond::Loda, Fond::Code]);
        assert!(gap_of(&offline, "FR-007").missing.contains("Journal officiel"));
    }

    #[test]
    fn coverage_lists_pseudonymisation_gap() {
        let c = coverage(PisteEnvironment::Production, &HEALTHY, &Fond::ALL);
        let gap = gap_of(&c, "FR-006");
        assert!(gap.missing.contains("pseudonymised"));
        assert!(gap.missing.contains("CNIL texts redacted"));
        assert_eq!(gap.fallback, "Do not try to re-identify parties.");
    }

    #[test]
    fn coverage_degraded_without_credentials() {
        let without = ConfigFacts { credentials_configured: false, ..HEALTHY };
        let c = coverage(PisteEnvironment::Production, &without, &Fond::ALL);
        assert_eq!(c.status(), CoverageStatus::Degraded);
        assert_eq!(ids(&c).last(), Some(&"FR-102"));
        assert_eq!(
            gap_of(&c, "FR-102").missing,
            "PISTE credentials are not configured: every tool except fr_coverage fails with config_error."
        );
        assert_eq!(
            gap_of(&c, "FR-102").fallback,
            "Set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET."
        );
        // Avec identifiants et sans problème : `ok`, et FR-102 disparaît.
        let ok = coverage(PisteEnvironment::Production, &HEALTHY, &Fond::ALL);
        assert_eq!(ok.status(), CoverageStatus::Ok);
        assert!(!ids(&ok).contains(&"FR-102"));
    }

    #[test]
    fn coverage_degraded_on_config_problem() {
        // FR-104 : configuration invalide (mode dégradé, `EnvMismatch`), même avec identifiants.
        let facts = ConfigFacts { has_problems: true, ..HEALTHY };
        let c = coverage(PisteEnvironment::Production, &facts, &Fond::ALL);
        assert_eq!(c.status(), CoverageStatus::Degraded);
        assert_eq!(ids(&c).last(), Some(&"FR-104"));
        assert!(!ids(&c).contains(&"FR-102"));
        assert_eq!(
            gap_of(&c, "FR-104").fallback,
            "Fix the variables listed in configuration.problems; run mcp-legifrance check-config."
        );
    }

    #[test]
    fn coverage_custom_host_is_a_gap_not_a_problem() {
        // FR-103 : un avertissement, le statut ne change pas.
        let facts = ConfigFacts { custom_host: true, ..HEALTHY };
        let c = coverage(PisteEnvironment::Production, &facts, &Fond::ALL);
        assert_eq!(c.status(), CoverageStatus::Ok);
        assert_eq!(ids(&c).last(), Some(&"FR-103"));
        assert_eq!(gap_of(&c, "FR-103").fallback, "Remove the override unless it is intended.");
        assert!(gap_of(&c, "FR-103").missing.starts_with("A custom API host is configured"));
    }

    /// FR-105 : depuis l'index local DILA, la couverture ne dit plus « PISTE en direct ». La source
    /// et la note de date parlent d'un instantané, les familles ne sont plus en direct, une lacune
    /// « instantané local, LEGI seul » apparaît et le statut n'est jamais `Ok`.
    #[test]
    fn coverage_from_the_local_snapshot_is_not_presented_as_live() {
        let facts = ConfigFacts { local_snapshot: true, ..HEALTHY };
        let c = coverage(PisteEnvironment::Production, &facts, &[Fond::Loda, Fond::Code]);
        assert_eq!(c.status(), CoverageStatus::Degraded);
        assert_eq!(c.as_of_note(), SNAPSHOT_AS_OF_NOTE);
        assert!(!c.as_of_note().contains("queried live against the source"));
        assert!(c.as_of_note().ends_with("is still in force today."));
        assert_eq!(
            SNAPSHOT_SOURCE,
            "local snapshot of the DILA LEGI dumps (laws, decrees and codes), not queried live"
        );
        assert!(!SNAPSHOT_SOURCE.contains("PISTE"));
        assert!(!SNAPSHOT_AS_OF_NOTE.contains("PISTE"));
        let names: Vec<&str> = c.families().iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["LODA", "CODE"]);
        assert!(c.families().iter().all(|f| !f.live && f.source == SNAPSHOT_SOURCE));
        assert_eq!(ids(&c).last(), Some(&"FR-105"));
        let gap = gap_of(&c, "FR-105");
        assert_eq!(gap.family, "");
        assert!(gap.missing.starts_with("Texts come from a local snapshot of the DILA LEGI dumps"));
        assert!(gap.missing.contains("it may be out of date"));
        assert_eq!(
            gap.fallback,
            "Treat an absence as unproven; unset LF_DILA_DIR to query Légifrance live."
        );
        // Sans instantané local, ni FR-105 ni changement de statut.
        let live = coverage(PisteEnvironment::Production, &HEALTHY, &[Fond::Loda, Fond::Code]);
        assert!(!ids(&live).contains(&"FR-105"));
        assert_eq!(live.status(), CoverageStatus::Ok);
        assert_eq!(live.as_of_note(), AS_OF_NOTE);
    }

    #[test]
    fn coverage_lists_sandbox_gap() {
        // FR-101 : la sandbox est un avertissement (D-18), le statut reste `ok`.
        let sandbox = coverage(PisteEnvironment::Sandbox, &HEALTHY, &Fond::ALL);
        assert_eq!(sandbox.status(), CoverageStatus::Ok);
        assert_eq!(ids(&sandbox).last(), Some(&"FR-101"));
        assert_eq!(ids(&sandbox).len(), 9);
        assert_eq!(
            gap_of(&sandbox, "FR-101").fallback,
            "Set LF_PISTE_ENV=production with production credentials."
        );
        let production = coverage(PisteEnvironment::Production, &HEALTHY, &Fond::ALL);
        assert!(!ids(&production).contains(&"FR-101"));
    }

    #[test]
    fn computed_gaps_follow_the_catalogue_in_id_order() {
        let everything = ConfigFacts {
            credentials_configured: false,
            custom_host: true,
            has_problems: true,
            local_snapshot: true,
            doctrine: DoctrineSource::NotServed,
            guidance: GuidanceSource::NotServed,
            judilibre: JudilibreSource::NotServed,
            eu_law: EuLawSource::NotServed,
        };
        let c = coverage(PisteEnvironment::Sandbox, &everything, &Fond::ALL);
        assert_eq!(&ids(&c)[8..], ["FR-101", "FR-102", "FR-103", "FR-104", "FR-105"]);
        assert_eq!(c.status(), CoverageStatus::Degraded);
    }

    #[test]
    fn every_served_fond_has_a_family() {
        let c = coverage(PisteEnvironment::Production, &HEALTHY, &Fond::ALL);
        let names: Vec<&str> = c.families().iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            ["LODA", "CODE", "JURI", "CONSTIT", "CETAT", "CNIL", "KALI", "ACCO", "JORF"]
        );
        // Le domaine ne nomme pas les outils.
        assert!(c.families().iter().all(|f| f.tool.is_empty()));
        // Une famille par fond servi, dans l'ordre reçu et sans doublon.
        let some =
            coverage(PisteEnvironment::Production, &HEALTHY, &[Fond::Acco, Fond::Loda, Fond::Acco]);
        let names: Vec<&str> = some.families().iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["ACCO", "LODA"]);
        // Aucun fond servi : aucune famille, mais toujours des lacunes.
        let none = coverage(PisteEnvironment::Production, &HEALTHY, &[]);
        assert_eq!(none.families().len(), 0);
    }

    #[test]
    fn gaps_never_empty() {
        for env in [PisteEnvironment::Sandbox, PisteEnvironment::Production] {
            for facts in all_facts() {
                assert!(coverage(env, &facts, &[]).known_gaps().len() >= STATIC_GAPS.len());
            }
        }
        assert_eq!(STATIC_GAPS.len(), 9);
    }

    #[test]
    fn status_follows_credentials_problems_and_the_local_snapshot_only() {
        for env in [PisteEnvironment::Sandbox, PisteEnvironment::Production] {
            for facts in all_facts() {
                let wanted =
                    if facts.credentials_configured && !facts.has_problems && !facts.local_snapshot
                    {
                        CoverageStatus::Ok
                    } else {
                        CoverageStatus::Degraded
                    };
                assert_eq!(coverage(env, &facts, &Fond::ALL).status(), wanted, "{env:?} {facts:?}");
            }
        }
    }

    #[test]
    fn refuses_empty_gaps() {
        assert_eq!(
            Coverage::new(CoverageStatus::Ok, "note".into(), vec![family()], vec![]),
            Err(DomainError::EmptyCoverageGaps)
        );
    }

    #[test]
    fn exposes_its_parts() {
        let c = Coverage::new(CoverageStatus::Degraded, "note".into(), vec![family()], vec![gap()])
            .unwrap();
        assert_eq!(c.status(), CoverageStatus::Degraded);
        assert_eq!(c.as_of_note(), "note");
        assert_eq!(c.families(), [family()]);
        assert_eq!(c.known_gaps(), [gap()]);
    }
    // ---------------------------------------------------------------------------------------
    // BOFiP (jalon MB, 05 §5.8) : l'état de la source de doctrine.
    // ---------------------------------------------------------------------------------------

    const DOCTRINE_STATES: [DoctrineSource; 3] =
        [DoctrineSource::NotServed, DoctrineSource::Active, DoctrineSource::Off];

    /// Identifiant, famille, `missing` et `fallback` de chaque lacune, dans l'ordre.
    fn table(c: &Coverage) -> Vec<(&str, &str, &str, &str)> {
        c.known_gaps()
            .iter()
            .map(|g| (g.id.as_str(), g.family.as_str(), g.missing.as_str(), g.fallback.as_str()))
            .collect()
    }

    #[test]
    fn the_doctrine_source_is_not_served_by_default() {
        assert_eq!(DoctrineSource::default(), DoctrineSource::NotServed);
        assert_eq!(DOCTRINE_FAMILY, "BOFIP");
        // Trois états distincts, comparés et hachés par valeur.
        let set: HashSet<DoctrineSource> = DOCTRINE_STATES.into_iter().collect();
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn bofip_gap_follows_the_source_state() {
        let of = |doctrine| {
            coverage(PisteEnvironment::Production, &ConfigFacts { doctrine, ..HEALTHY }, &Fond::ALL)
        };
        // Aucun outil du BOFiP servi : ni lacune ni famille du BOFiP (8 statiques car JORF servi).
        let not_served = of(DoctrineSource::NotServed);
        assert_eq!(ids(&not_served).len(), 8);
        assert!(not_served.known_gaps().iter().all(|gap| gap.family != DOCTRINE_FAMILY));
        // Source active : FR-106, après le catalogue.
        let active = of(DoctrineSource::Active);
        assert_eq!(&ids(&active)[8..], ["FR-106"]);
        assert_eq!(
            table(&active)[8],
            (
                "FR-106",
                "BOFIP",
                "BOFiP search covers current pages only; publications withdrawn from bofip-vigueur \
                 are not served.",
                "Use fr_get_bofip with version_date for past versions (from 2012-09-12), or check \
                 source_url."
            )
        );
        // Source coupée : FR-107, et jamais FR-106.
        let off = of(DoctrineSource::Off);
        assert_eq!(&ids(&off)[8..], ["FR-107"]);
        assert_eq!(
            table(&off)[8],
            (
                "FR-107",
                "BOFIP",
                "The BOFiP source is turned off (LF_BOFIP, or offline mode): fr_search_bofip and \
                 fr_get_bofip fail with config_error.",
                "The operator can set LF_BOFIP=on; search words are then sent to the DGFiP open \
                 data portal."
            )
        );
        // Le catalogue statique garde neuf lacunes dans les trois états.
        assert_eq!(STATIC_GAPS.len(), 9);
    }

    /// Les trois lacunes reformulées ne le sont que si le serveur sert les outils du BOFiP ; les
    /// autres lacunes, et tous les `fallback`, ne changent jamais.
    #[test]
    fn three_gaps_are_reworded_only_when_the_bofip_tools_are_served() {
        // Tous les faits fâcheux : toutes les lacunes calculées sont présentes.
        let everything = |doctrine| ConfigFacts {
            credentials_configured: false,
            custom_host: true,
            has_problems: true,
            local_snapshot: true,
            doctrine,
            guidance: GuidanceSource::NotServed,
            judilibre: JudilibreSource::NotServed,
            eu_law: EuLawSource::NotServed,
        };
        let of = |doctrine| coverage(PisteEnvironment::Sandbox, &everything(doctrine), &Fond::ALL);
        let before = of(DoctrineSource::NotServed);
        assert_eq!(
            [
                gap_of(&before, "FR-009").missing.as_str(),
                gap_of(&before, "FR-102").missing.as_str(),
                gap_of(&before, "FR-104").missing.as_str(),
            ],
            [
                "Not covered: EU law, CJEU and ECHR case law, doctrine, circulars, parliamentary \
                 documents.",
                "PISTE credentials are not configured: every tool except fr_coverage fails with \
                 config_error.",
                "The server configuration is invalid (see configuration.problems): every tool \
                 except fr_coverage fails with config_error.",
            ]
        );
        for doctrine in [DoctrineSource::Active, DoctrineSource::Off] {
            let served = of(doctrine);
            assert_eq!(
                [
                    gap_of(&served, "FR-009").missing.as_str(),
                    gap_of(&served, "FR-102").missing.as_str(),
                    gap_of(&served, "FR-104").missing.as_str(),
                ],
                [
                    "Not covered: EU law, CJEU and ECHR case law, doctrine other than the tax \
                     doctrine (BOFiP), circulars, parliamentary documents.",
                    "PISTE credentials are not configured: every tool that reads Légifrance fails \
                     with config_error.",
                    "The server configuration is invalid (see configuration.problems): every tool \
                     that reads Légifrance fails with config_error.",
                ],
                "{doctrine:?}"
            );
            // Hors ces trois `missing` et la lacune du BOFiP, tout est rendu comme avant.
            let reworded = ["FR-009", "FR-102", "FR-104"];
            let (served, before) = (table(&served), table(&before));
            assert_eq!(served.len(), before.len() + 1);
            for (now, then) in served.iter().zip(&before) {
                assert_eq!((now.0, now.1, now.3), (then.0, then.1, then.3));
                assert_eq!(now.2 == then.2, !reworded.contains(&now.0), "{}", now.0);
            }
        }
    }

    #[test]
    fn bofip_gaps_never_change_status() {
        for env in [PisteEnvironment::Sandbox, PisteEnvironment::Production] {
            for facts in all_facts() {
                let before = coverage(env, &facts, &Fond::ALL);
                for (doctrine, id) in
                    [(DoctrineSource::Active, "FR-106"), (DoctrineSource::Off, "FR-107")]
                {
                    let with = coverage(env, &ConfigFacts { doctrine, ..facts }, &Fond::ALL);
                    assert_eq!(with.status(), before.status(), "{env:?} {facts:?} {doctrine:?}");
                    // Ni les familles ni la note de date ne dépendent du BOFiP.
                    assert_eq!(with.families(), before.families());
                    assert_eq!(with.as_of_note(), before.as_of_note());
                    // Les mêmes lacunes, dans le même ordre, plus celle du BOFiP en dernier.
                    let mut wanted = ids(&before);
                    wanted.push(id);
                    assert_eq!(ids(&with), wanted);
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Service-Public (jalon MS, 05 §5.8) : l'état de la source des fiches.
    // ---------------------------------------------------------------------------------------

    const GUIDANCE_STATES: [GuidanceSource; 3] =
        [GuidanceSource::NotServed, GuidanceSource::Active, GuidanceSource::Off];

    #[test]
    fn the_guidance_source_is_not_served_by_default() {
        assert_eq!(GuidanceSource::default(), GuidanceSource::NotServed);
        assert_eq!(GUIDANCE_FAMILY, "SERVICE_PUBLIC");
        let set: HashSet<GuidanceSource> = GUIDANCE_STATES.into_iter().collect();
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn service_public_gap_follows_the_source_state() {
        let of = |guidance| {
            coverage(PisteEnvironment::Production, &ConfigFacts { guidance, ..HEALTHY }, &Fond::ALL)
        };
        let not_served = of(GuidanceSource::NotServed);
        assert_eq!(ids(&not_served).len(), 8);
        assert!(not_served.known_gaps().iter().all(|gap| gap.family != GUIDANCE_FAMILY));
        let active = of(GuidanceSource::Active);
        assert_eq!(&ids(&active)[8..], ["FR-108"]);
        assert_eq!(
            table(&active)[8],
            (
                "FR-108",
                "SERVICE_PUBLIC",
                "Service-Public sheets are searched by their titles and summaries, not their full \
                 text, and served as published today, for Particuliers and Entreprendre (not \
                 Associations); the first search downloads the day's archive.",
                "Browse the folders (N... ids) with fr_get_service_public; for the rule at a given \
                 date, read the Légifrance texts listed in legal_references."
            )
        );
        let off = of(GuidanceSource::Off);
        assert_eq!(&ids(&off)[8..], ["FR-109"]);
        assert_eq!(
            table(&off)[8],
            (
                "FR-109",
                "SERVICE_PUBLIC",
                "The Service-Public source is turned off (LF_SERVICE_PUBLIC, or offline mode): \
                 fr_search_service_public and fr_get_service_public fail with config_error.",
                "The operator can set LF_SERVICE_PUBLIC=on; the day's archive is then downloaded \
                 from the DILA server, and neither search words nor sheet numbers are ever sent."
            )
        );
        // Avec le BOFiP servi, la lacune de Service-Public vient après la sienne.
        let both = coverage(
            PisteEnvironment::Production,
            &ConfigFacts {
                doctrine: DoctrineSource::Active,
                guidance: GuidanceSource::Off,
                ..HEALTHY
            },
            &Fond::ALL,
        );
        assert_eq!(&ids(&both)[8..], ["FR-106", "FR-109"]);
    }

    /// Service-Public ne change ni le statut, ni les familles, ni la note de date, ni aucune autre
    /// lacune, quel que soit l'état du BOFiP : il n'ajoute que la sienne, en dernier.
    #[test]
    fn service_public_gaps_never_change_status() {
        for env in [PisteEnvironment::Sandbox, PisteEnvironment::Production] {
            for facts in all_facts() {
                for doctrine in DOCTRINE_STATES {
                    let facts = ConfigFacts { doctrine, ..facts };
                    let before = coverage(env, &facts, &Fond::ALL);
                    for (guidance, id) in
                        [(GuidanceSource::Active, "FR-108"), (GuidanceSource::Off, "FR-109")]
                    {
                        let with = coverage(env, &ConfigFacts { guidance, ..facts }, &Fond::ALL);
                        assert_eq!(
                            with.status(),
                            before.status(),
                            "{env:?} {facts:?} {guidance:?}"
                        );
                        assert_eq!(with.families(), before.families());
                        assert_eq!(with.as_of_note(), before.as_of_note());
                        let mut wanted = table(&before);
                        let last = table(&with).last().copied().unwrap();
                        assert_eq!((last.0, last.1), (id, GUIDANCE_FAMILY));
                        wanted.push(last);
                        assert_eq!(table(&with), wanted);
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Judilibre (jalon MJ, 05 §5.8) : l'état de la source.
    // ---------------------------------------------------------------------------------------

    #[test]
    fn the_judilibre_source_is_not_served_by_default() {
        assert_eq!(JudilibreSource::default(), JudilibreSource::NotServed);
        assert_eq!(JUDILIBRE_FAMILY, "JUDILIBRE");
    }

    #[test]
    fn judilibre_gap_follows_the_source_state() {
        let of = |judilibre| {
            coverage(
                PisteEnvironment::Production,
                &ConfigFacts { judilibre, ..HEALTHY },
                &Fond::ALL,
            )
        };
        let not_served = of(JudilibreSource::NotServed);
        assert_eq!(ids(&not_served).len(), 8);
        let active = of(JudilibreSource::Active);
        assert_eq!(
            table(&active)[8],
            (
                "FR-110",
                "JUDILIBRE",
                "Judilibre is in beta and serves judicial courts only (no administrative courts); \
                 what is published varies by court and period.",
                "Check the court and date of each decision; for administrative case law, search \
                 fond CETAT."
            )
        );
        let off = of(JudilibreSource::Off);
        assert_eq!(
            table(&off)[8],
            (
                "FR-111",
                "JUDILIBRE",
                "The Judilibre source is turned off (LF_JUDILIBRE, or offline mode): \
                 fr_search_judilibre and fr_get_judilibre fail with config_error.",
                "The operator can set LF_JUDILIBRE=on; it needs PISTE credentials and an \
                 application subscribed to the Judilibre API (free)."
            )
        );
        // Après le BOFiP et Service-Public.
        let all = coverage(
            PisteEnvironment::Production,
            &ConfigFacts {
                doctrine: DoctrineSource::Active,
                guidance: GuidanceSource::Active,
                judilibre: JudilibreSource::Off,
                ..HEALTHY
            },
            &Fond::ALL,
        );
        assert_eq!(&ids(&all)[8..], ["FR-106", "FR-108", "FR-111"]);
        // FR-005 garde le texte du catalogue dans le domaine, quel que soit l'état.
        for judilibre in [JudilibreSource::Active, JudilibreSource::Off] {
            assert_eq!(table(&of(judilibre))[4], table(&not_served)[4]);
        }
    }

    /// Judilibre ne change ni le statut, ni les familles, ni la note de date, ni aucune autre
    /// lacune : il n'ajoute que la sienne, en dernier.
    #[test]
    fn judilibre_gaps_never_change_status() {
        for env in [PisteEnvironment::Sandbox, PisteEnvironment::Production] {
            for facts in all_facts() {
                for (doctrine, guidance) in DOCTRINE_STATES
                    .into_iter()
                    .flat_map(|doctrine| GUIDANCE_STATES.map(|guidance| (doctrine, guidance)))
                {
                    let facts = ConfigFacts { doctrine, guidance, ..facts };
                    let before = coverage(env, &facts, &Fond::ALL);
                    for (judilibre, id) in
                        [(JudilibreSource::Active, "FR-110"), (JudilibreSource::Off, "FR-111")]
                    {
                        let with = coverage(env, &ConfigFacts { judilibre, ..facts }, &Fond::ALL);
                        assert_eq!(with.status(), before.status(), "{env:?} {facts:?}");
                        assert_eq!(with.families(), before.families());
                        assert_eq!(with.as_of_note(), before.as_of_note());
                        let mut wanted = table(&before);
                        let last = table(&with).last().copied().unwrap();
                        assert_eq!((last.0, last.1), (id, JUDILIBRE_FAMILY));
                        wanted.push(last);
                        assert_eq!(table(&with), wanted);
                    }
                }
            }
        }
    }

    #[test]
    fn fr005_is_reworded_for_the_judilibre_surface() {
        let gap = judilibre_fr005();
        assert_eq!(
            (gap.id.as_str(), gap.family.as_str(), gap.missing.as_str(), gap.fallback.as_str()),
            (
                "FR-005",
                "JURI",
                "Only a selection of courts of appeal and almost no first-instance decisions are \
                 on Légifrance (JURI).",
                "Search them with fr_search_judilibre (Judilibre, open data of the Cour de \
                 cassation)."
            )
        );
    }

    #[test]
    fn fr009_is_reworded_to_name_financial_courts() {
        let gap = fr009_excluding_jufi();
        assert_eq!(
            (gap.id.as_str(), gap.family.as_str(), gap.missing.as_str(), gap.fallback.as_str()),
            (
                "FR-009",
                "",
                "Not covered: financial court decisions (JUFI: Cour des comptes, regional and \
                 territorial chambers of accounts, Cour d'appel financière), doctrine other than \
                 the tax doctrine (BOFiP), circulars, parliamentary documents.",
                "Use the relevant official source (Cour des comptes, Assemblée nationale, Sénat, \
                 ministère)."
            )
        );
        // Dans le domaine, `coverage()` garde les textes du catalogue (avec et sans BOFiP) :
        // la substitution appartient à la vue v0.3.
        let without_bofip = coverage(PisteEnvironment::Production, &HEALTHY, &Fond::ALL);
        let with_bofip = coverage(
            PisteEnvironment::Production,
            &ConfigFacts { doctrine: DoctrineSource::Active, ..HEALTHY },
            &Fond::ALL,
        );
        assert!(!gap_of(&without_bofip, "FR-009").missing.contains("JUFI"));
        assert!(!gap_of(&with_bofip, "FR-009").missing.contains("JUFI"));
    }

    // ---------------------------------------------------------------------------------------
    // Droit européen (jalon MEU, ADR-0043) : l'état de la source.
    // ---------------------------------------------------------------------------------------

    #[test]
    fn eu_law_gap_follows_the_source_state_and_never_changes_status() {
        assert_eq!(EuLawSource::default(), EuLawSource::NotServed);
        assert_eq!(EU_LAW_FAMILY, "EU_LAW");
        let set: HashSet<EuLawSource> =
            [EuLawSource::NotServed, EuLawSource::Active, EuLawSource::Off].into_iter().collect();
        assert_eq!(set.len(), 3);

        let active = coverage(
            PisteEnvironment::Production,
            &ConfigFacts { eu_law: EuLawSource::Active, ..HEALTHY },
            &Fond::ALL,
        );
        assert_eq!(
            table(&active)[8],
            (
                "FR-112",
                "EU_LAW",
                "EU law search (CELLAR SPARQL) matches titles and metadata with accent-sensitive \
                 words, not full text; some ECHR rulings on HUDOC exist in English only (served \
                 with explicit fallback_from=fr), and HUDOC free reuse is for private, \
                 informational or educational use only.",
                "Pass a CELEX, EU/ECHR ECLI or HUDOC id directly to fr_get_eu; check \
                 fallback_from and source_url on each record."
            )
        );
        let off = coverage(
            PisteEnvironment::Production,
            &ConfigFacts { eu_law: EuLawSource::Off, ..HEALTHY },
            &Fond::ALL,
        );
        assert_eq!(
            table(&off)[8],
            (
                "FR-113",
                "EU_LAW",
                "The EU law source (EUR-Lex, CJEU, ECHR) is turned off (LF_EU_LAW, or offline \
                 mode): fr_search_eu and fr_get_eu fail with config_error.",
                "The operator can set LF_EU_LAW=on; search words are then sent to \
                 publications.europa.eu and hudoc.echr.coe.int (no PISTE account needed)."
            )
        );

        let all = coverage(
            PisteEnvironment::Production,
            &ConfigFacts {
                doctrine: DoctrineSource::Active,
                guidance: GuidanceSource::Active,
                judilibre: JudilibreSource::Active,
                eu_law: EuLawSource::Active,
                ..HEALTHY
            },
            &Fond::ALL,
        );
        assert_eq!(&ids(&all)[8..], ["FR-106", "FR-108", "FR-110", "FR-112"]);

        for env in [PisteEnvironment::Sandbox, PisteEnvironment::Production] {
            for facts in all_facts() {
                let before = coverage(env, &facts, &Fond::ALL);
                for (eu_law, id) in [(EuLawSource::Active, "FR-112"), (EuLawSource::Off, "FR-113")]
                {
                    let with = coverage(env, &ConfigFacts { eu_law, ..facts }, &Fond::ALL);
                    assert_eq!(with.status(), before.status());
                    assert_eq!(with.families(), before.families());
                    assert_eq!(with.as_of_note(), before.as_of_note());
                    let mut wanted = table(&before);
                    let last = table(&with).last().copied().unwrap();
                    assert_eq!((last.0, last.1), (id, EU_LAW_FAMILY));
                    wanted.push(last);
                    assert_eq!(table(&with), wanted);
                }
            }
        }
    }
}
