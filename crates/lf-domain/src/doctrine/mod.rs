//! Doctrine fiscale : les valeurs du BOFiP (Bulletin officiel des finances publiques, impôts),
//! la doctrine publiée de l'administration fiscale (ADR-0028, ADR-0029, ADR-0030).
//!
//! Le BOFiP n'est pas un fond de Légifrance : ses identifiants (`BOI-…`, `ACTU-…`) n'ont ni la
//! forme ni le sens d'un [`Id`](crate::id::Id), ses adresses ne sont pas sous
//! [`WEB_BASE`](crate::url::WEB_BASE), et sa recherche n'a ni opérateur ni phrase exacte : des
//! mots, cherchés tels quels ou à peu près ([`DoctrineMatch`], ADR-0031).
//! Il a donc ses propres types, tous validés sans réseau : une valeur construite est déjà
//! conforme, et l'adapter n'écrit dans la requête amont que des valeurs typées ici (ADR-0029,
//! décision 3).
//!
//! - entrées : [`BoiId`], [`PublicationId`], [`Serie`], [`KindFilter`], [`DoctrineTerms`],
//!   réunies dans [`DoctrineQuery`] pour une recherche ;
//! - sorties : [`DoctrineHit`], [`DoctrinePage`], [`DoctrineDoc`], de nature [`DoctrineKind`] ;
//! - données du portail rendues sûres : [`publication_text`] pour le texte d'une publication
//!   (son champ HTML, et [`clean_text`] pour son champ brut, en secours), [`clean_line`] pour un
//!   champ court,
//!   [`Permalink`] et [`BofipUrl`] pour l'adresse, [`doctrine_citation`] pour la citation.
//! - articles de code cités par une publication lue : [`cited_articles`] (ADR-0032).

mod cited;
mod entity;
mod history;
mod id;
mod kind;
mod query;
mod terms;
mod text;
mod url;

pub(crate) use cited::code_articles;
pub use cited::{CITED_ARTICLES_MAX, CITED_TEXT_MAX_CHARS, CitedArticles, cited_articles};
pub use entity::{DoctrineDoc, DoctrineHit, DoctrinePage, doctrine_citation};
pub use history::{
    BOFIP_EPOCH_ISO, DoctrineVersion, HistoricalPage, VERSIONS_MAX, is_before_bofip_epoch,
    parse_historical_page, parse_version_list, select_version,
};
pub use id::{BOI_ID_MAX_BYTES, BoiId, PublicationId, SERIE_MAX_BYTES, Serie};
pub use kind::{DoctrineKind, KindFilter};
pub use query::{DoctrineMatch, DoctrineQuery};
pub use terms::DoctrineTerms;
pub(crate) use terms::{plain_words, search_words};
pub use text::{LINE_MAX_CHARS, PublicationText, clean_line, clean_text, publication_text};
pub use url::{BOFIP_PAGE_BASE, BOFIP_URL_MAX_BYTES, BofipUrl, Permalink};
