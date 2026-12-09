//! Types purs du droit européen : EUR-Lex, CJUE (CELLAR) et CEDH (HUDOC) (ADR-0043, jalon MEU).
//!
//! Aucune E/S ni réseau : identifiants typés ([`EuDocId`]), sources ([`EuSource`],
//! [`EuSourceFilter`]), langues ([`EuLanguage`]), adresses validées ([`EuSourceUrl`],
//! [`CellarItemPath`]), constructeurs sûrs de requêtes SPARQL/HUDOC ([`EuTerms`],
//! [`EuSearchQuery`]), et entités ([`EuResourceKind`], [`EuSearchHit`], [`EuSearchPage`],
//! [`EuDoc`]).

mod entity;
mod id;
mod language;
mod query;
mod source;
mod url;

pub use entity::{
    EU_ARTICLE_MAX_CHARS, EU_CITATION_TITLE_MAX_CHARS, EU_MAX_ARTICLES, EU_RESPONDENT_MAX_CHARS,
    EU_TITLE_MAX_CHARS, EuDoc, EuResourceKind, EuSearchHit, EuSearchPage, clean_eu_meta,
    clean_eu_title, eu_citation, truncate_eu_chars,
};
pub use id::{
    CELEX_MAX_BYTES, CelexId, EU_ECLI_MAX_BYTES, EuDocId, EuEcli, HUDOC_ID_MAX_BYTES, HudocId,
};
pub use language::EuLanguage;
pub use query::{
    EU_OFFSET_MAX, EU_PAGE_SIZE_MAX, EU_QUERY_MAX_CHARS, EU_QUERY_MAX_WORDS, EuSearchQuery,
    EuTerms, build_cellar_get_sparql, build_cellar_search_sparql, build_hudoc_get_query,
    build_hudoc_search_query,
};
pub use source::{EuSource, EuSourceFilter};
pub use url::{CellarItemPath, EuSourceUrl};
