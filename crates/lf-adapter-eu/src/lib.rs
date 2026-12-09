//! Adapter droit européen : EUR-Lex et CJUE via CELLAR (`publications.europa.eu`), CEDH via
//! HUDOC (`hudoc.echr.coe.int`), 100 % open data sans compte ni clé (ADR-0043, jalon MEU).
//!
//! Seule implémentation du port [`EuropeanLaw`](lf_application::ports::EuropeanLaw) :
//! [`EuLawAdapter`]. Garanties de sécurité et de conformité (G3) :
//!
//! - **hôtes fixés en `https`** : `publications.europa.eu` et `hudoc.echr.coe.int` ; aucune
//!   redirection suivie (`redirect::Policy::none()`), aucun `Referer`, aucune URL RDF suivie
//!   directement (seul le chemin validé [`CellarItemPath`](lf_domain::eu::CellarItemPath) est joint
//!   sur l'origine HTTPS fixée) ;
//! - **requêtes typées anti-injection** : SPARQL et HUDOC construits exclusivement depuis les
//!   constructeurs purs de `lf_domain::eu` ;
//! - **corps plafonnés après décompression** : 1 Mio en recherche, 8 Mio en lecture XHTML/HTML ;
//! - **débit borné** : ≤ 2 req/s, 2 lectures en vol par hôte, 5 000 req/jour/processus partagées,
//!   repos indépendant après un 429, 0 réessai, respect de [`Deadline`](lf_application::deadline::Deadline) ;
//! - **erreurs et journaux muets sur les arguments** : `without_url()` systématique, jamais de
//!   mots de recherche ni d'identifiant demandé dans les journaux ou les erreurs.

mod cellar;
mod eu_law;
mod http;
mod hudoc;
mod pace;
#[cfg(test)]
mod testing;
mod time;

pub use cellar::{CELLAR_RESOURCE_BASE_URL, CELLAR_SPARQL_URL};
pub use eu_law::{EuLawAdapter, EuLawConfig};
pub use hudoc::{HUDOC_BODY_URL, HUDOC_QUERY_URL};
