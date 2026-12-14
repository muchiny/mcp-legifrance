//! Résolution des citations juridiques (M6 et M7, annexe B §6.6) : contrôle, résolution, liens,
//! politique de confiance et notes.
//!
//! Le parseur de citations lui-même vit dans `lf_domain::citation`. Ce module range les types que
//! le contrôle ([`verify`]) et le moteur de résolution ([`resolve`]) partagent avec la sortie de
//! `fr_verify_citations` et, à terme, de `fr_resolve` : statuts, enregistrement résolu, candidats.
//! L'unité V3-05 remplit `verify`, `resolve`, `policy` et `notes` ; V3-06 remplit `related`.

pub mod notes;
pub mod policy;
pub mod related;
pub mod resolve;
pub mod verify;

use lf_domain::{
    citation::{CitationKind, Confidence, Span},
    contract::{Citable, CitationContract},
    date::CivilDate,
    doctrine::{BoiId, DoctrineDoc},
    ecli::Ecli,
    entity::ArticleText,
    eu::{EuDoc, EuDocId},
    id::DocumentId,
    status::LegalStatus,
};

pub use notes::{Field, NotCheckedReason, Note};

/// Verdict sur une citation contrôlée (00 §7, annexe B §6.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CheckStatus {
    /// Enregistrement trouvé, champs cités cohérents.
    Verified,
    /// Citation bien formée, aucun enregistrement, preuve d'absence réunie (production seulement).
    NotFound,
    /// Plusieurs lectures ou plusieurs enregistrements possibles.
    Ambiguous,
    /// Contrôle impossible : hors périmètre, hors couverture, erreur amont, budget, bac à sable.
    Unresolvable,
    /// Syntaxe impossible, ou contradiction avec l'enregistrement officiel.
    Invalid,
}

impl CheckStatus {
    /// Valeur sur le fil.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::NotFound => "not_found",
            Self::Ambiguous => "ambiguous",
            Self::Unresolvable => "unresolvable",
            Self::Invalid => "invalid",
        }
    }
}

/// Verdict sur l'extrait cité qui jouxte une citation (annexe B §7.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuoteCheck {
    /// L'extrait figure dans le texte officiel.
    Match,
    /// L'extrait ne figure pas dans le texte officiel.
    QuoteMismatch,
}

impl QuoteCheck {
    /// Valeur sur le fil.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Match => "match",
            Self::QuoteMismatch => "quote_mismatch",
        }
    }
}

/// Identifiant d'un enregistrement résolu : identifiant Légifrance lu dans le corpus, identifiant
/// BOFiP lu dans le port `TaxDoctrine` (ADR-0042), ou identifiant européen lu dans `EuropeanLaw`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ResolvedId {
    /// Identifiant Légifrance (`LEGIARTI…`, `LEGITEXT…`, `JURITEXT…`…).
    Legifrance(DocumentId),
    /// Identifiant de doctrine fiscale (`BOI-…`, `ACTU-…`).
    Bofip(BoiId),
    /// Identifiant européen (`CELEX:…`, `ECLI:EU:…`, `ECLI:CE:ECHR:…` ou `HUDOC:…`).
    Eu {
        /// Identifiant typé.
        id: EuDocId,
        /// Forme canonique mise en cache pour `as_str()`.
        canonical: String,
    },
}

impl ResolvedId {
    /// Construit l'identifiant résolu d'un document européen.
    #[must_use]
    pub fn eu(id: EuDocId) -> Self {
        let canonical = id.canonical();
        Self::Eu { id, canonical }
    }

    /// Forme textuelle de l'identifiant.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Legifrance(id) => id.as_str(),
            Self::Bofip(id) => id.as_str(),
            Self::Eu { canonical, .. } => canonical.as_str(),
        }
    }
}

impl From<DocumentId> for ResolvedId {
    fn from(id: DocumentId) -> Self {
        Self::Legifrance(id)
    }
}

impl From<BoiId> for ResolvedId {
    fn from(id: BoiId) -> Self {
        Self::Bofip(id)
    }
}

impl From<EuDocId> for ResolvedId {
    fn from(id: EuDocId) -> Self {
        Self::eu(id)
    }
}

impl PartialEq<DocumentId> for ResolvedId {
    fn eq(&self, other: &DocumentId) -> bool {
        matches!(self, Self::Legifrance(id) if id == other)
    }
}

/// Enregistrement officiel trouvé pour une citation : son identifiant vient d'une réponse de
/// l'API ou du BOFiP, sa citation et son URL du contrat du document (annexe B §7.1, ADR-0042).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRecord {
    /// Identifiant lu dans la réponse, jamais construit.
    pub id: ResolvedId,
    /// Citation selon l'usage français, calculée par le contrat du document.
    pub citation: String,
    /// Page Légifrance ou BOFiP du document.
    pub source_url: String,
    /// ECLI natif, s'il y en a un.
    pub ecli: Option<Ecli>,
    /// Période de validité de la version lue, pour un article ou une version BOFiP (D-03).
    pub validity: Option<Validity>,
}

/// Période de validité de la version d'un article que la résolution a lue : l'`etat` de l'API et
/// les bornes de la version, telles que l'API les donne (la date sentinelle de fin ouverte est
/// écartée au rendu, pas ici).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validity {
    /// État juridique de la version.
    pub etat: Option<LegalStatus>,
    /// Début de vigueur de la version.
    pub date_debut: Option<CivilDate>,
    /// Fin de vigueur de la version.
    pub date_fin: Option<CivilDate>,
}

impl Validity {
    /// Période de `article`, `None` quand l'API n'en donne rien.
    pub(crate) fn of(article: &ArticleText) -> Option<Self> {
        let ArticleText { etat, date_debut, date_fin, .. } = article;
        if etat.is_none() && date_debut.is_none() && date_fin.is_none() {
            return None;
        }
        Some(Self { etat: etat.clone(), date_debut: *date_debut, date_fin: *date_fin })
    }
}

impl ResolvedRecord {
    /// Enregistrement Légifrance de `entity`, d'identifiant `id`.
    pub(crate) fn of<T: Citable>(id: DocumentId, entity: &T) -> Self {
        let CitationContract { citation, source_url, ecli, eli: _ } = entity.contract();
        Self {
            id: ResolvedId::Legifrance(id),
            citation: citation.as_str().to_owned(),
            source_url: source_url.as_str().to_owned(),
            ecli,
            validity: None,
        }
    }

    /// Enregistrement BOFiP de `doc` (ADR-0042).
    pub(crate) fn of_doctrine(doc: &DoctrineDoc) -> Self {
        let validity = (doc.valid_from.is_some() || doc.valid_to.is_some()).then_some(Validity {
            etat: None,
            date_debut: doc.valid_from,
            date_fin: doc.valid_to,
        });
        Self {
            id: ResolvedId::Bofip(doc.id.clone()),
            citation: doc.citation(),
            source_url: doc.source_url.as_ref().map_or_else(
                || lf_domain::doctrine::BofipUrl::canonical(doc.publication_id).as_str().to_owned(),
                |u| u.as_str().to_owned(),
            ),
            ecli: None,
            validity,
        }
    }

    /// Enregistrement européen de `doc` (EUR-Lex / CJUE / CEDH).
    pub(crate) fn of_eu(doc: &EuDoc) -> Self {
        Self {
            id: ResolvedId::eu(doc.id.clone()),
            citation: doc.citation.clone(),
            source_url: doc.source_url.as_str().to_owned(),
            ecli: None,
            validity: None,
        }
    }
}

/// Famille de document d'un candidat (`kind` de `fr_resolve`, 05 §5.10, ADR-0042).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CandidateKind {
    /// Article de code, de loi ou de convention.
    Article,
    /// Texte LODA (loi, décret, ordonnance).
    Loda,
    /// Code.
    Code,
    /// Décision de l'ordre judiciaire.
    Juri,
    /// Décision du Conseil constitutionnel.
    Constit,
    /// Décision administrative.
    Cetat,
    /// Délibération de la CNIL.
    Cnil,
    /// Convention collective.
    Kali,
    /// Accord d'entreprise.
    Acco,
    /// Publication de doctrine fiscale (BOFiP, ADR-0042).
    Bofip,
    /// Acte ou décision de droit européen (EUR-Lex, CJUE ou CEDH).
    Eu,
}

impl CandidateKind {
    /// Valeur sur le fil.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Article => "article",
            Self::Loda => "loda",
            Self::Code => "code",
            Self::Juri => "juri",
            Self::Constit => "constit",
            Self::Cetat => "cetat",
            Self::Cnil => "cnil",
            Self::Kali => "kali",
            Self::Acco => "acco",
            Self::Bofip => "bofip",
            Self::Eu => "eu",
        }
    }

    /// Famille du document d'identifiant `id`, d'après son préfixe. Un texte du Journal officiel
    /// n'a pas de famille propre en v0.2 : il se range avec les textes LODA.
    #[must_use]
    pub const fn of(id: &DocumentId) -> Self {
        match id {
            DocumentId::LegiArti(_) | DocumentId::KaliArti(_) => Self::Article,
            DocumentId::LegiText(_) | DocumentId::JorfText(_) => Self::Loda,
            DocumentId::KaliText(_) => Self::Kali,
            DocumentId::JuriText(_) => Self::Juri,
            DocumentId::ConsText(_) => Self::Constit,
            DocumentId::CetaText(_) => Self::Cetat,
            DocumentId::CnilText(_) => Self::Cnil,
            DocumentId::AccoText(_) => Self::Acco,
        }
    }

    /// Famille d'un identifiant résolu (Légifrance, BOFiP ou droit européen).
    #[must_use]
    pub const fn of_resolved(id: &ResolvedId) -> Self {
        match id {
            ResolvedId::Legifrance(doc) => Self::of(doc),
            ResolvedId::Bofip(_) => Self::Bofip,
            ResolvedId::Eu { .. } => Self::Eu,
        }
    }
}

/// Un enregistrement qui pourrait être celui que la citation désigne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// L'enregistrement.
    pub record: ResolvedRecord,
    /// Sa famille.
    pub kind: CandidateKind,
    /// Confiance dans la correspondance (annexe B §7.8).
    pub confidence: Confidence,
}

/// Résultat du contrôle d'une citation, dans l'ordre du texte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitationCheck {
    /// Position dans le texte reçu, en **points de code Unicode**, intervalle semi-ouvert.
    pub span: Span,
    /// Extrait d'origine.
    pub raw: String,
    /// Famille de la citation reconnue.
    pub kind: CitationKind,
    /// Verdict.
    pub status: CheckStatus,
    /// Enregistrement officiel trouvé, y compris quand il contredit la citation.
    pub resolved: Option<ResolvedRecord>,
    /// Verdict sur l'extrait cité adjacent, quand le texte officiel a été lu.
    pub quote: Option<QuoteCheck>,
    /// Explication actionnable.
    pub note: Option<Note>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf_domain::{
        entity::{ArticleText, SearchHit},
        fond::Fond,
        id::ArticleId,
        text::LongText,
    };
    use pretty_assertions::assert_eq;

    #[test]
    fn wire_names_are_snake_case() {
        let statuses = [
            (CheckStatus::Verified, "verified"),
            (CheckStatus::NotFound, "not_found"),
            (CheckStatus::Ambiguous, "ambiguous"),
            (CheckStatus::Unresolvable, "unresolvable"),
            (CheckStatus::Invalid, "invalid"),
        ];
        for (status, name) in statuses {
            assert_eq!(status.as_str(), name);
        }
        assert_eq!(QuoteCheck::Match.as_str(), "match");
        assert_eq!(QuoteCheck::QuoteMismatch.as_str(), "quote_mismatch");
        let kinds = [
            (CandidateKind::Article, "article"),
            (CandidateKind::Loda, "loda"),
            (CandidateKind::Code, "code"),
            (CandidateKind::Juri, "juri"),
            (CandidateKind::Constit, "constit"),
            (CandidateKind::Cetat, "cetat"),
            (CandidateKind::Cnil, "cnil"),
            (CandidateKind::Kali, "kali"),
            (CandidateKind::Acco, "acco"),
            (CandidateKind::Bofip, "bofip"),
            (CandidateKind::Eu, "eu"),
        ];
        for (kind, name) in kinds {
            assert_eq!(kind.as_str(), name);
        }
    }

    #[test]
    fn candidate_kind_follows_the_identifier_prefix() {
        let expected = [
            ("LEGIARTI000006419288", CandidateKind::Article),
            ("KALIARTI000005635096", CandidateKind::Article),
            ("LEGITEXT000006070721", CandidateKind::Loda),
            ("JORFTEXT000033202746", CandidateKind::Loda),
            ("KALITEXT000005635096", CandidateKind::Kali),
            ("JURITEXT000051743650", CandidateKind::Juri),
            ("CONSTEXT000052555275", CandidateKind::Constit),
            ("CETATEXT000054178503", CandidateKind::Cetat),
            ("CNILTEXT000053352643", CandidateKind::Cnil),
            ("ACCOTEXT000045000001", CandidateKind::Acco),
        ];
        for (id, kind) in expected {
            let doc_id = DocumentId::parse(id).unwrap();
            assert_eq!(CandidateKind::of(&doc_id), kind, "{id}");
            let resolved = ResolvedId::from(doc_id.clone());
            assert_eq!(CandidateKind::of_resolved(&resolved), kind, "{id}");
            assert_eq!(resolved.as_str(), id);
            assert_eq!(resolved, doc_id);
        }
        let boi = BoiId::parse("BOI-ENR-DMTG-10-50-20").unwrap();
        let resolved_boi = ResolvedId::from(boi.clone());
        assert_eq!(CandidateKind::of_resolved(&resolved_boi), CandidateKind::Bofip);
        assert_eq!(resolved_boi.as_str(), "BOI-ENR-DMTG-10-50-20");
        assert_ne!(resolved_boi, DocumentId::parse("LEGIARTI000006419288").unwrap());

        let doc = crate::testing::fixtures::bofip::doc(3369, "Texte.");
        let rec = ResolvedRecord::of_doctrine(&doc);
        assert_eq!(rec.id, resolved_boi);
        assert!(rec.source_url.starts_with("https://bofip.impots.gouv.fr/"));
        assert_eq!(
            rec.validity,
            Some(Validity { etat: None, date_debut: CivilDate::new(2023, 5, 24), date_fin: None })
        );
        let undated = DoctrineDoc { valid_from: None, valid_to: None, source_url: None, ..doc };
        let rec_undated = ResolvedRecord::of_doctrine(&undated);
        assert_eq!(rec_undated.validity, None);
        assert_eq!(rec_undated.source_url, "https://bofip.impots.gouv.fr/bofip/3369-PGP.html");

        let eu_id = EuDocId::parse("CELEX:32016R0679").unwrap();
        let resolved_eu = ResolvedId::from(eu_id);
        assert_eq!(CandidateKind::of_resolved(&resolved_eu), CandidateKind::Eu);
        assert_eq!(resolved_eu.as_str(), "CELEX:32016R0679");
        assert_ne!(resolved_eu, DocumentId::parse("LEGIARTI000006419288").unwrap());
        let eu_doc = crate::testing::fixtures::eu::doc("Article 1er.");
        let rec_eu = ResolvedRecord::of_eu(&eu_doc);
        assert_eq!(rec_eu.id, resolved_eu);
        assert_eq!(rec_eu.citation, eu_doc.citation);
        assert_eq!(rec_eu.source_url, eu_doc.source_url.as_str());
        assert_eq!(rec_eu.ecli, None);
        assert_eq!(rec_eu.validity, None);
    }

    #[test]
    fn a_record_carries_the_contract_of_its_document() {
        let article = ArticleText {
            article_id: ArticleId::parse("LEGIARTI000006419288").unwrap(),
            num: Some("9".to_owned()),
            etat: None,
            code_title: Some("Code civil".to_owned()),
            parent: None,
            path: vec![],
            full_sections_titre: None,
            date_debut: None,
            date_fin: None,
            text: LongText::default(),
            nota: None,
        };
        let id = DocumentId::parse("LEGIARTI000006419288").unwrap();
        let record = ResolvedRecord::of(id.clone(), &article);
        assert_eq!(record.id, id);
        assert_eq!(record.citation, "Code civil, art. 9");
        assert_eq!(
            record.source_url,
            "https://www.legifrance.gouv.fr/codes/article_lc/LEGIARTI000006419288"
        );
        assert_eq!(record.ecli, None);
        // Un résultat de recherche se cite aussi.
        let hit =
            SearchHit::new(Fond::Cnil, DocumentId::parse("CNILTEXT000053352643").unwrap(), None)
                .unwrap();
        let record = ResolvedRecord::of(hit.id.clone(), &hit);
        assert_eq!(record.citation, "Légifrance CNILTEXT000053352643");
    }
}
