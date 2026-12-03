//! Service-Public : les valeurs des fiches pratiques de Service-Public.gouv.fr (DILA),
//! l'information administrative rédigée pour le public (ADR-0033).
//!
//! Une fiche n'est pas un texte de Légifrance : elle n'a ni fonds, ni version à une date, ni
//! identifiant de la forme d'un [`Id`](crate::id::Id), et ce n'est pas de la doctrine. Elle a donc
//! ses propres types, tous validés sans réseau : une valeur construite est déjà conforme.
//!
//! - entrées : [`SheetId`], [`Audience`], [`AudienceFilter`], [`GuidanceTerms`], [`ArticleQuery`],
//!   [`GuidanceCriterion`] ;
//! - forme de comparaison d'un mot, commune à la requête et à l'index : [`fold_word`] ;
//! - textes de Légifrance cités par une fiche : [`legal_references`],
//!   [`legal_references_with_complements`] et [`cited_articles_from_references`] (ADR-0033,
//!   ADR-0038) ;
//! - recherche locale : [`GuidanceIndex`] / [`search`] (BM25) et index inverse [`ReverseIndex`] /
//!   [`search_reverse`] (identifiants Légifrance, articles et plages simples Q57, ADR-0038) ;
//! - chemin d'une page dans le site, tiré du menu : [`GuidanceMenu`] (Q41) ;
//! - page lue : [`GuidanceDoc`], son texte rendu à partir de ses [`Block`] ([`render`]), son
//!   adresse publique [`ServicePublicUrl`].

mod audience;
mod blocks;
mod cited;
mod doc;
mod id;
mod index;
mod line;
mod menu;
mod references;
mod reverse;
mod terms;
mod url;

pub use crate::doctrine::{CITED_ARTICLES_MAX, CitedArticles};
pub use audience::{Audience, AudienceFilter};
pub use blocks::{BLOCK_DEPTH_MAX, Block, HeadingLevel, Inline, Label, SheetText, render};
pub use cited::cited_articles_from_references;
pub use doc::{GuidanceContent, GuidanceDoc, GuidanceKind, NavigationEntry};
pub use id::{SHEET_ID_MAX_DIGITS, SheetId};
pub use index::{
    GuidanceHit, GuidanceIndex, GuidancePage, GuidanceQuery, INDEX_POSTINGS_MAX,
    INDEX_TEXT_BYTES_MAX, INDEX_WORD_CHARS_MAX, INDEX_WORDS_MAX, IndexTooLarge, IndexedPage,
    STOP_WORDS, TITLE_WEIGHT, search,
};
pub use line::{LINE_MAX_CHARS, clean_line};
pub use menu::{GuidanceMenu, MENU_DEPTH_MAX, MENU_ENTRIES_MAX, MENU_TITLE_MAX_CHARS, MenuEntry};
pub use references::{
    COMPLEMENT_MAX_CHARS, LEGAL_REFERENCES_MAX, LegalReference, LegalReferences, RawLegalLink,
    legal_references, legal_references_with_complements, legifrance_target_id, source_urls,
};
pub use reverse::{
    ArticleQuery, CITED_ARTICLE_MAX_CHARS, CITED_ARTICLE_MIN_CHARS, GuidanceCriterion,
    LEGIFRANCE_ID_MAX_CHARS, LEGIFRANCE_ID_MIN_CHARS, REVERSE_INDEX_MAX_KEYS,
    REVERSE_INDEX_MAX_POSTINGS, REVERSE_INDEX_MAX_TEXT_BYTES, ReverseIndex, ReverseIndexBuilder,
    ReverseIndexTooLarge, ReverseLink, ReverseMatchKind, ReverseTarget, SIMPLE_RANGE_MAX_SPAN,
    search_reverse,
};
pub use terms::{GuidanceTerms, fold_word};
pub use url::{
    ARCHIVE_NAME, ENTREPRENDRE_ARCHIVE_URL, ENTREPRENDRE_PAGE_BASE, PARTICULIERS_ARCHIVE_URL,
    PARTICULIERS_PAGE_BASE, ServicePublicUrl, archive_url,
};
