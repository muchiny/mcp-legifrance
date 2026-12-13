//! Sortie de `fr_get_act` (v0.1) : `GetActOutput` et sa métrique d'audit.
//!
//! [`TocLine`] est aussi la ligne de table des matières de `fr_get_convention` : les deux outils
//! rendent la même table (05 §5.0.4).

use lf_domain::{
    date::VersionDate,
    entity::{Act, JorfAct},
    id::ArticleId,
    status::LegalStatus,
};

use crate::audited::AuditMetric;

/// Une entrée de la table des matières rendue, en préordre : une section titrée ou un article.
/// Une section sans titre n'est pas une entrée (le domaine l'écarte à l'aplatissement) ; ses
/// enfants gardent leur profondeur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TocLine {
    /// Section titrée.
    Section {
        /// Profondeur, 1 au premier niveau.
        depth: u16,
        /// Titre nettoyé, non vide.
        title: String,
    },
    /// Article, lisible par `fr_get_text`.
    Article {
        /// Profondeur, 1 au premier niveau.
        depth: u16,
        /// Identifiant de l'article.
        article_id: ArticleId,
        /// Numéro affiché.
        num: Option<String>,
        /// État de l'article ; la vue l'omet quand il égale celui du texte.
        etat: Option<LegalStatus>,
    },
}

/// Document lu par `fr_get_act` : texte consolidé (`LEGITEXT`) ou publication initiale du Journal
/// officiel (`JORFTEXT`, ADR-0041).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActDocument {
    /// Texte consolidé (`LEGITEXT`). Sa table des matières est vidée : la page rendue est dans
    /// [`GetActOutput::toc`].
    Consolidated(Act),
    /// Texte initial du Journal officiel (`JORFTEXT`). Ses articles sont vidés : la page rendue
    /// est dans [`GetActOutput::text`], sauf accès restreint (`inap`/`dereferenced`).
    Jorf(JorfAct),
}

/// Ce que `fr_get_act` rend à l'adapter : les métadonnées du texte, la page de table des matières
/// (pour `LEGITEXT`) ou le texte initial paginé (pour `JORFTEXT`), et la note éventuelle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetActOutput {
    /// Le texte lu (`LEGITEXT` consolidé ou `JORFTEXT` initial).
    pub document: ActDocument,
    /// Version servie (`LEGITEXT`) : `date`, sinon le suffixe de `text_id`, sinon aujourd'hui à
    /// Paris. Pour `JORFTEXT` : date de parution au JO si dans `VersionDate`, sinon aujourd'hui à
    /// Paris.
    pub date: VersionDate,
    /// Entrées de la page de table des matières (`LEGITEXT`), après raccourcissement sous la cible
    /// du budget ; vide pour `JORFTEXT`.
    pub toc: Vec<TocLine>,
    /// Nombre d'entrées de la table entière (`LEGITEXT`) ou nombre d'articles du texte initial
    /// (`JORFTEXT`, 0 si accès restreint).
    pub toc_total: u32,
    /// Début de la page suivante (`next_toc_offset`), absent en fin de table ou d'articles.
    pub next_toc_offset: Option<u32>,
    /// Texte initial rendu pour un `JORFTEXT` (paginé par `toc_offset`/`toc_limit`) ; absent pour
    /// `LEGITEXT`, texte vide ou texte protégé (`restricted_access`).
    pub text: Option<String>,
    /// Vrai si le texte JORF est protégé contre l'indexation / la reproduction (`inap` ou
    /// `dereferenced`, CRPA art. R. 221-15 / R. 221-16).
    pub restricted_access: bool,
    /// Remarque sur la réponse : code entier, version passée, texte initial JORF ou accès restreint.
    pub note: Option<&'static str>,
}

impl AuditMetric for GetActOutput {
    /// Entrées de table des matières (`LEGITEXT`) ou caractères de texte initial (`JORFTEXT`).
    fn output_count_or_size(&self) -> u64 {
        match &self.document {
            ActDocument::Consolidated(_) => u64::try_from(self.toc.len()).unwrap_or(u64::MAX),
            ActDocument::Jorf(_) => {
                u64::try_from(self.text.as_deref().map_or(0, |text| text.chars().count()))
                    .unwrap_or(u64::MAX)
            }
        }
    }
}
