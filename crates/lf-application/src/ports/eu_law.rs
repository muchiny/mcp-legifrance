//! Port sortant vers le droit européen (EUR-Lex, CJUE via CELLAR ; CEDH via HUDOC — ADR-0043).
//!
//! Port distinct de [`LegalCorpus`](super::LegalCorpus) : 100 % open data, aucun compte ni secret
//! PISTE, deux hôtes publics fixés dans l'adapter (`publications.europa.eu` et
//! `hudoc.echr.coe.int`). Deux méthodes : [`EuropeanLaw::search`] et [`EuropeanLaw::get`].
//!
//! Aucune variante de [`EuLawError`] ne porte l'adresse de la requête, ses mots ni un extrait de
//! corps : les `detail` sont des textes fixes de l'adapter, pour les journaux d'opérateur seuls.

use std::{future::ready, time::Duration};

use lf_domain::eu::{EuDoc, EuDocId, EuLanguage, EuSearchPage, EuSearchQuery};
use thiserror::Error;

/// Port sortant vers les sources de droit européen (CELLAR et HUDOC).
///
/// Aucune méthode par défaut. Les futurs sont `+ Send` ; le dispatch est statique, jamais `dyn`
/// (ADR-0012).
pub trait EuropeanLaw: Send + Sync + 'static {
    /// Recherche d'actes UE, arrêts CJUE ou décisions CEDH ; jamais le texte intégral.
    fn search(
        &self,
        query: &EuSearchQuery,
    ) -> impl Future<Output = Result<EuSearchPage, EuLawError>> + Send;

    /// Lecture d'un document par identifiant CELEX, ECLI (UE ou CEDH) ou HUDOC, dans `language`
    /// (avec repli explicite sur `en` pour HUDOC lorsque la version française manque).
    fn get(
        &self,
        id: &EuDocId,
        language: EuLanguage,
    ) -> impl Future<Output = Result<EuDoc, EuLawError>> + Send;
}

/// Erreurs du port de droit européen.
///
/// Le message vu par le modèle est rédigé par `messages::eu_law_error` à partir des seuls champs
/// typés ; les `detail` ne vont qu'aux journaux d'opérateur, par `failure::eu_law_failure`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EuLawError {
    /// Source coupée (`LF_EU_LAW=off`, valeur invalide, mode hors ligne) : aucune E/S n'est faite.
    #[error("EU law source is turned off")]
    Disabled,
    /// Aucun document ne correspond à l'identifiant demandé dans la langue demandée.
    #[error("not found")]
    NotFound,
    /// Quota : refus 429, repos de l'hôte après un refus, ou budget du jour épuisé. Jamais réessayé.
    #[error("rate limited")]
    RateLimited {
        /// Attente annoncée (`Retry-After`) ou calculée par le limiteur local.
        retry_after: Option<Duration>,
    },
    /// Requête refusée (400 / 422). Jamais réessayée.
    #[error("request rejected by EU law source")]
    InvalidRequest {
        /// Statut HTTP reçu.
        status: u16,
    },
    /// Erreur amont ; `status` vaut `None` pour une erreur réseau ou redirection refusée.
    #[error("upstream error")]
    Upstream {
        /// Statut HTTP, s'il y en a un.
        status: Option<u16>,
        /// Vrai si une nouvelle tentative du modèle a des chances d'aboutir.
        retryable: bool,
        /// Détail fixe pour les journaux, jamais vu par le modèle.
        detail: String,
    },
    /// Délai de la requête dépassé, ou échéance de l'appel atteinte en attendant son tour.
    #[error("upstream timeout")]
    Timeout,
    /// Réponse illisible ou non conforme : JSON invalide, URI CELLAR hors origine, trop de hits.
    #[error("undecodable upstream response: {detail}")]
    Decode {
        /// Détail fixe pour les journaux, jamais vu par le modèle.
        detail: String,
    },
    /// Corps de réponse au-delà de la borne (1 Mio recherche, 8 Mio lecture), après décompression.
    #[error("response too large")]
    TooLarge {
        /// Borne dépassée, pour les journaux.
        detail: String,
    },
}

/// Source de droit européen coupée : un [`EuropeanLaw`] qui rend toujours [`EuLawError::Disabled`],
/// sans aucune E/S.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoEuropeanLaw;

impl EuropeanLaw for NoEuropeanLaw {
    fn search(
        &self,
        _query: &EuSearchQuery,
    ) -> impl Future<Output = Result<EuSearchPage, EuLawError>> + Send {
        ready(Err(EuLawError::Disabled))
    }

    fn get(
        &self,
        _id: &EuDocId,
        _language: EuLanguage,
    ) -> impl Future<Output = Result<EuDoc, EuLawError>> + Send {
        ready(Err(EuLawError::Disabled))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::testing::fixtures::eu;

    #[tokio::test]
    async fn a_source_turned_off_refuses_every_call() {
        assert_eq!(NoEuropeanLaw.search(&eu::query()).await, Err(EuLawError::Disabled));
        assert_eq!(
            NoEuropeanLaw.get(&eu::celex_id(), EuLanguage::Fr).await,
            Err(EuLawError::Disabled)
        );
    }

    #[test]
    fn errors_display_without_any_request_detail() {
        let cases = [
            (EuLawError::Disabled, "EU law source is turned off"),
            (EuLawError::NotFound, "not found"),
            (EuLawError::RateLimited { retry_after: None }, "rate limited"),
            (EuLawError::InvalidRequest { status: 400 }, "request rejected by EU law source"),
            (
                EuLawError::Upstream { status: Some(503), retryable: true, detail: "d".into() },
                "upstream error",
            ),
            (EuLawError::Timeout, "upstream timeout"),
            (
                EuLawError::Decode { detail: "cellar json".into() },
                "undecodable upstream response: cellar json",
            ),
            (EuLawError::TooLarge { detail: "8 MiB".into() }, "response too large"),
        ];
        for (error, text) in cases {
            assert_eq!(error.to_string(), text);
        }
    }
}
