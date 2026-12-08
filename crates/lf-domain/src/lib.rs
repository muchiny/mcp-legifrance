//! Cœur pur du serveur MCP Légifrance.
//!
//! Aucune I/O, aucun async : identifiants typés, fonds, dates civiles, ECLI,
//! URL Légifrance, contrat de citation, entités, utilitaires texte, valeurs du BOFiP
//! (doctrine fiscale), de Service-Public (fiches pratiques), de Judilibre et du droit
//! européen (EUR-Lex, CJUE, CEDH).

pub mod authority;
pub mod citation;
pub mod contract;
pub mod coverage;
pub mod date;
pub mod deadline;
pub mod doctrine;
pub mod ecli;
pub mod entity;
pub mod error;
pub mod eu;
pub mod fond;
pub mod guidance;
pub mod id;
pub mod judilibre;
pub mod search;
pub mod status;
pub mod text;
pub mod url;

pub use error::DomainError;
