//! Textes d'erreur vus par le modèle : source unique de 05 §7.2 à §7.4 (02 §9.3).
//!
//! Chaque fonction est pure. `corpus_error` n'appelle jamais `Display` sur une `CorpusError` :
//! le message est rédigé à partir des seuls champs typés (variante, statut, `AuthOrigin`,
//! `ConfigKind`). Les cas d'usage ne l'appellent pas directement : ils passent par
//! `failure::port_failure`, qui journalise d'abord le `detail` pour l'opérateur.

use std::time::Duration;

use lf_domain::{
    DomainError,
    date::{CivilDate, VersionDate},
    doctrine::{BoiId, PublicationId},
    eu::EuDocId,
    fond::Fond,
    guidance::{Audience, SheetId},
    judilibre::JudilibreId,
    text::is_invisible,
};

use crate::{
    error::{AppError, ErrorCode, UpstreamCause},
    ports::{
        audit::AuditError,
        case_law::CaseLawError,
        corpus::{AuthOrigin, ConfigKind, CorpusError},
        doctrine::{DoctrineError, PortalCode},
        eu_law::EuLawError,
        guidance::GuidanceError,
    },
    tools::ToolName,
};

/// Longueur maximale, en caractères, du détail d'une `InvalidRequest` recopié dans le message
/// (05 §7.2 : le message PISTE nettoyé par l'adapter, 200 caractères au plus).
const INVALID_REQUEST_DETAIL_MAX: usize = 200;

/// Longueur maximale, en caractères, du détail d'un `ConfigKind::Settings` (texte du modèle,
/// 500 caractères comme le champ `error` de l'audit, 00 §7).
const SETTINGS_DETAIL_MAX: usize = 500;

/// Message du `Decode`, repris pour un `TooLarge` hors `fr_get_act` et pour un `NotFound`
/// qu'un outil de recherche ne devrait jamais recevoir (E-21).
const DECODE_MESSAGE: &str = "unexpected response from Legifrance; report it.";

/// Message d'un `TooLarge` sur `fr_get_act` (C2, 04 §7.3) : un code entier, à lire par article.
/// Il ne nomme que des outils exposés (`ToolName::ALL`, I-2) : `fr_get_text` lit un article,
/// `fr_search` sur le fond `CODE` les trouve.
const TOO_LARGE_FOR_GET_ACT: &str = "this text is too large for fr_get_act; read its articles \
                                     with fr_get_text, or find them with fr_search fond=CODE.";

/// Message d'un refus d'identifiants (sans le statut, que `credentials_rejected` ajoute).
const CREDENTIALS_REJECTED_HINT: &str =
    ": check LF_PISTE_CLIENT_ID, LF_PISTE_CLIENT_SECRET and LF_PISTE_ENV.";

/// Message d'une source BOFiP coupée (05 §5.14) : texte fixe, rendu sans aucune E/S. Il ne dit
/// pas laquelle des trois causes joue (`LF_BOFIP=off`, valeur invalide, mode hors ligne) :
/// `check-config` le dit à l'opérateur.
///
/// La coupure peut être voulue (refus d'envoyer des recherches à un tiers, mode hors ligne) : le
/// texte dit comment rouvrir la source et ce que cela envoie, sans y inviter.
pub const DOCTRINE_DISABLED_MESSAGE: &str = "the BOFiP source is turned off (LF_BOFIP is off or \
     invalid, or the server runs offline with LF_DILA_DIR): fr_search_bofip and fr_get_bofip are \
     unavailable. The operator can turn it on with LF_BOFIP=on; search words are then sent to the \
     DGFiP open data portal.";

/// Message d'une réponse du portail du BOFiP illisible ou non conforme, repris pour un
/// `NotFound` qu'une recherche ne devrait jamais recevoir.
const DOCTRINE_DECODE_MESSAGE: &str = "unexpected response from the BOFiP portal; report it.";

/// Message d'une réponse du portail du BOFiP au-delà de la borne de corps.
const DOCTRINE_TOO_LARGE_MESSAGE: &str = "the BOFiP portal answer is too large; report it.";

/// Message d'une source de Service-Public coupée (05 §5.16, 00 §1) : texte fixe, rendu sans
/// aucune E/S. Comme pour le BOFiP, il ne dit pas laquelle des causes joue, et dit ce que rouvrir
/// la source envoie : un téléchargement d'archive, ni mot ni numéro (ADR-0033, décision 3).
pub const GUIDANCE_DISABLED_MESSAGE: &str = "the Service-Public source is turned off \
     (LF_SERVICE_PUBLIC is off or invalid, or the server runs offline with LF_DILA_DIR): \
     fr_search_service_public and fr_get_service_public are unavailable. The operator can turn \
     it on with LF_SERVICE_PUBLIC=on; the day's archive is then downloaded from the DILA server, \
     and neither search words nor sheet numbers are sent.";

/// Message d'un appel qui atteint son échéance pendant le téléchargement de l'archive (05 §5.16).
pub const GUIDANCE_DOWNLOADING_MESSAGE: &str =
    "Service-Public archive is still downloading; retry in a minute.";

/// Message d'une archive ou d'une page refusée par le lecteur, repris pour un `NotFound` qu'une
/// recherche ne devrait jamais recevoir.
const GUIDANCE_DECODE_MESSAGE: &str = "the Service-Public archive could not be read; report it.";

/// Message d'une archive au-delà de 64 Mio.
const GUIDANCE_TOO_LARGE_MESSAGE: &str =
    "the Service-Public archive is too large to load (over 64 MiB); report it.";

/// Message d'une source Judilibre coupée (05 §5.18, ADR-0035 décision 10) : texte fixe, rendu
/// sans aucune E/S. Comme pour le BOFiP, il ne dit pas laquelle des causes joue, et dit ce que
/// rouvrir la source envoie : les mots cherchés, à l'API Judilibre par PISTE.
pub const JUDILIBRE_DISABLED_MESSAGE: &str = "the Judilibre source is turned off (LF_JUDILIBRE is off or invalid, or the server runs offline with LF_DILA_DIR): fr_search_judilibre and fr_get_judilibre are unavailable. The operator can turn it on with LF_JUDILIBRE=on; search words are then sent to the Judilibre API through PISTE.";

/// Message d'un refus 403 de l'API Judilibre (05 §5.18) : l'application PISTE n'y est pas
/// abonnée. Texte fixe de la spécification.
pub const JUDILIBRE_NOT_SUBSCRIBED_MESSAGE: &str = "Your PISTE application is not subscribed to the Judilibre API (free): accept its terms on piste.gouv.fr and tick it in your application.";

/// Message d'une réponse de Judilibre illisible ou non conforme, repris pour un `NotFound`
/// qu'une recherche ne devrait jamais recevoir.
const JUDILIBRE_DECODE_MESSAGE: &str = "unexpected response from Judilibre; report it.";

/// Message d'une réponse de Judilibre au-delà de la borne de corps.
const JUDILIBRE_TOO_LARGE_MESSAGE: &str = "the Judilibre answer is too large; report it.";

/// Message d'une source droit européen coupée (ADR-0043).
pub const EU_LAW_DISABLED_MESSAGE: &str = "the EU law source (EUR-Lex, CJEU, ECHR) is turned off \
     (LF_EU_LAW is off or invalid, or the server runs offline with LF_DILA_DIR): fr_search_eu and \
     fr_get_eu are unavailable. The operator can turn it on with LF_EU_LAW=on; search words are \
     then sent to publications.europa.eu and hudoc.echr.coe.int (no PISTE account needed).";

/// Message d'une réponse CELLAR/HUDOC illisible ou non conforme.
const EU_LAW_DECODE_MESSAGE: &str = "unexpected response from EU law sources; report it.";

/// Message d'une réponse CELLAR/HUDOC au-delà de la borne (1 Mio recherche, 8 Mio lecture).
const EU_LAW_TOO_LARGE_MESSAGE: &str =
    "the European law document or search response is too large; read it at source_url.";

/// Coupe `message` à `max_chars` caractères (points de code), sans jamais scinder un caractère
/// multi-octets. Pas de points de suspension : la coupe est une borne de sûreté, pas un résumé.
#[must_use]
pub fn clip(message: &str, max_chars: usize) -> String {
    message.chars().take(max_chars).collect()
}

/// Secondes arrondies au supérieur : une attente annoncée ne doit jamais être trop courte.
fn ceil_secs(duration: Duration) -> u64 {
    duration.as_secs().saturating_add(u64::from(duration.subsec_nanos() > 0))
}

/// Erreur d'argument : le message est déjà celui du modèle (domaine, 03 §2.7, ou décodage).
#[must_use]
pub fn invalid_argument(message: impl Into<String>) -> AppError {
    AppError::invalid_argument(message)
}

/// Échéance globale dépassée (02 §9.2 ligne 20) ; `budget` est `LF_TOOL_DEADLINE_S`.
#[must_use]
pub fn deadline(budget: Duration) -> AppError {
    AppError::Upstream {
        message: format!(
            "tool deadline of {} s exceeded; retry, or narrow the request (smaller page_size, \
             fewer fonds).",
            ceil_secs(budget)
        ),
        cause: UpstreamCause::Deadline,
    }
}

/// Appel annulé par le client (ligne 21) : sans code, le message va à l'audit (le client a
/// renoncé à la réponse, et rmcp ne l'envoie pas : spike 0A sur 3.5.1, relu sur 3.9.0). Réservé à
/// `Audited`, seul à
/// observer une annulation (m-4).
#[must_use]
pub(crate) fn cancelled() -> AppError {
    AppError::Upstream {
        message: "cancelled by client".to_owned(),
        cause: UpstreamCause::Cancelled,
    }
}

/// Échec d'écriture du journal en mode strict (ligne 22). Le paramètre `_error` n'est volontairement
/// pas lu : son `detail` peut citer un chemin local (00 §5, D-40) ; l'adapter d'audit le journalise
/// lui-même (plan 3c, span `audit_write`, 02 §11.1), `Audited` n'en journalise que le genre, et le
/// modèle ne le voit jamais. Le garder dans la signature interdit d'appeler cette fonction sans
/// échec réel.
#[must_use]
pub fn audit(_error: &AuditError, original: Option<ErrorCode>) -> AppError {
    let mut message = String::from(
        "audit log unavailable; the call was not recorded and its result is withheld (see \
         server logs).",
    );
    if let Some(code) = original {
        message.push_str(" Original error: [");
        message.push_str(code.as_str());
        message.push_str("].");
    }
    AppError::Audit { message, original }
}

/// Traduit une erreur du corpus en `AppError` (02 §9.2, 05 §7.2 à §7.4).
///
/// `subject` est l'identifiant demandé, cité tel quel par les messages `not_found` (vide pour
/// `fr_search`). Les `match` sont exhaustifs, sans bras `_` sur `CorpusError`, `AuthOrigin` ni
/// `ConfigKind` : une variante ajoutée casse la compilation. Le `detail` d'une `CorpusError` n'est
/// recopié que pour `InvalidRequest` (déjà nettoyé par l'adapter, coupé) et `Config { Settings }`
/// (texte rédigé pour être lu) ; aucun `Display` de `CorpusError` n'est appelé (celui de `Config`
/// recopierait le détail, donc l'URL du jeton).
#[must_use]
pub fn corpus_error(tool: ToolName, subject: &str, error: &CorpusError) -> AppError {
    match error {
        CorpusError::NotFound { what: _ } => not_found(tool, subject),
        CorpusError::InvalidRequest { status, detail } => invalid_request(*status, detail),
        CorpusError::Upstream { status, retryable, detail: _ } => {
            upstream(tool, *status, *retryable)
        }
        CorpusError::Timeout => AppError::Upstream {
            message: format!("Legifrance/PISTE did not answer in time{}", retry_suffix(true)),
            cause: UpstreamCause::Timeout,
        },
        CorpusError::RateLimited { retry_after } => rate_limited(*retry_after),
        CorpusError::Auth { origin, status, detail: _ } => auth(*origin, *status),
        CorpusError::Config { kind, detail } => config(*kind, detail),
        CorpusError::Decode { detail: _ } => decode(),
        CorpusError::TooLarge { detail: _ } => match tool {
            ToolName::FR_GET_ACT => AppError::Upstream {
                message: TOO_LARGE_FOR_GET_ACT.to_owned(),
                cause: UpstreamCause::Decode,
            },
            _ => decode(),
        },
    }
}

/// `Decode` (ligne 19) : non réessayable, donc sans invitation à réessayer (00 §8).
fn decode() -> AppError {
    AppError::Upstream { message: DECODE_MESSAGE.to_owned(), cause: UpstreamCause::Decode }
}

/// Message `not_found` de l'outil (05 §7.4). `fr_search` et `fr_coverage` ne peuvent pas le
/// recevoir (04 §11.2) : repli défensif sur le message de `Decode`, jamais une panique.
fn not_found(tool: ToolName, subject: &str) -> AppError {
    let message = match tool {
        ToolName::FR_GET_ACT if subject.starts_with("JORFTEXT") => format!(
            "No Journal officiel text found for {subject}. Check the id, or search with fr_search \
             fond=JORF."
        ),
        ToolName::FR_GET_ACT => format!(
            "No text found for {subject}. Check the id, or search with fr_search fond=LODA or \
             CODE."
        ),
        // Un KALIARTI est un article de convention collective : `fr_get_act` ne le retrouve pas
        // (L4-09, get_text-12).
        ToolName::FR_GET_TEXT if subject.starts_with("KALIARTI") => format!(
            "No article found for {subject}. Check the id, or find the article with \
             fr_get_convention."
        ),
        ToolName::FR_GET_TEXT => format!(
            "No article found for {subject}. Check the id, or find the article with fr_get_act or \
             fr_search."
        ),
        ToolName::FR_GET_DECISION => format!(
            "No {} decision found for {subject}. Check the id, or search with fr_search.",
            decision_fond(subject)
        ),
        ToolName::FR_GET_DELIBERATION => format!(
            "No CNIL deliberation found for {subject}. Check the id, or search with fr_search."
        ),
        ToolName::FR_GET_CONVENTION => format!(
            "No collective agreement text found for {subject}. Check the id, or search with \
             fr_search."
        ),
        ToolName::FR_GET_COMPANY_AGREEMENT => format!(
            "No company agreement found for {subject}. Check the id, or search with fr_search."
        ),
        _ => return decode(),
    };
    AppError::not_found(message)
}

/// Fond nommé d'après le préfixe de l'identifiant (E-15) ; tout autre préfixe, y compris vide,
/// retombe sur `JURI` (identifiant déjà validé par le domaine : ce repli reste défensif).
fn decision_fond(subject: &str) -> &'static str {
    if subject.starts_with("CONSTEXT") {
        "CONSTIT"
    } else if subject.starts_with("CETATEXT") {
        "CETAT"
    } else {
        "JURI"
    }
}

/// `InvalidRequest` (ligne 15) : `Some(s)` cite le statut reçu (400, ou 403 de la passerelle) ;
/// `None` est une garde locale, aucune requête n'est partie, donc pas de « HTTP » (07 T-M2-09).
fn invalid_request(status: Option<u16>, detail: &str) -> AppError {
    let detail = clip(detail, INVALID_REQUEST_DETAIL_MAX);
    match status {
        Some(status) => AppError::Upstream {
            message: format!("Legifrance rejected the request (HTTP {status}): {detail}"),
            cause: UpstreamCause::Status(status),
        },
        None => AppError::Upstream {
            message: format!("the request was not sent to Legifrance ({detail}); report it."),
            cause: UpstreamCause::Decode,
        },
    }
}

/// Suffixe d'un échec amont : l'invitation à réessayer n'apparaît que si `retryable` (00 §8).
const fn retry_suffix(retryable: bool) -> &'static str {
    if retryable { "; retry once, then report it." } else { "; report it." }
}

/// Suffixe d'un 500 ou 503 sur une recherche : le moteur les rend aussi pour une requête qu'il ne
/// sait pas lire (opérateur `AND` en fin de requête, `NOT` seul, guillemets), et la rejouer à
/// l'identique échoue de la même façon : on invite à reformuler, non à réessayer (L4-08, gap5-4).
const REPHRASE_SUFFIX: &str = "; if it repeats, rephrase the query or report it.";

/// `Upstream` (lignes 17 et 18). Sans statut, c'est une erreur réseau : la catégorie reste fixe,
/// `CorpusError::Upstream` ne la porte pas (05 §7.2 cite `TLS error` en exemple).
fn upstream(tool: ToolName, status: Option<u16>, retryable: bool) -> AppError {
    let is_search = matches!(tool, ToolName::FR_SEARCH | ToolName::FR_SEARCH_ALL);
    let suffix = if is_search && matches!(status, Some(500 | 503)) {
        REPHRASE_SUFFIX
    } else {
        retry_suffix(retryable)
    };
    match status {
        Some(status) => AppError::Upstream {
            message: format!("Legifrance/PISTE HTTP {status}{}{suffix}", status_reason(status)),
            cause: UpstreamCause::Status(status),
        },
        None => AppError::Upstream {
            message: format!("could not reach Legifrance/PISTE (connection failed){suffix}"),
            cause: UpstreamCause::Network,
        },
    }
}

/// Nom du statut entre parenthèses, pour les quatre statuts de panne documentés ; vide sinon.
const fn status_reason(status: u16) -> &'static str {
    match status {
        500 => " (internal server error)",
        502 => " (bad gateway)",
        503 => " (service unavailable)",
        504 => " (gateway timeout)",
        _ => "",
    }
}

/// `RateLimited` (ligne 16) : secondes arrondies au supérieur, ou « a few seconds » sans
/// `Retry-After` (V-63).
fn rate_limited(retry_after: Option<Duration>) -> AppError {
    let message = match retry_after {
        Some(delay) if !delay.is_zero() => {
            format!("PISTE quota reached; retry in {} s.", ceil_secs(delay))
        }
        // Un délai nul (`Retry-After: 0`, limiteur local) n'est pas une attente exploitable :
        // même phrase que sans délai (L4-09, errors-10).
        Some(_) | None => "PISTE quota reached; retry in a few seconds.".to_owned(),
    };
    AppError::RateLimited { message, retry_after }
}

/// `Auth` (lignes 7, 11, 12) : seul un 403 de l'API dit « accès refusé » (application non
/// abonnée) ; tout autre refus, jeton compris, dit « identifiants refusés ».
fn auth(origin: AuthOrigin, status: Option<u16>) -> AppError {
    let message = match (origin, status) {
        (AuthOrigin::Api, Some(403)) => "PISTE denied access (HTTP 403): check that the PISTE \
                                         application is subscribed to the Legifrance API."
            .to_owned(),
        (AuthOrigin::Token | AuthOrigin::Api, Some(status)) => {
            format!("PISTE rejected the credentials (HTTP {status}){CREDENTIALS_REJECTED_HINT}")
        }
        (AuthOrigin::Token | AuthOrigin::Api, None) => {
            format!("PISTE rejected the credentials{CREDENTIALS_REJECTED_HINT}")
        }
    };
    AppError::config(message)
}

/// `Config` (lignes 5, 6, 8, 9, 14) : un message fixe par nature. Seul `Settings` recopie son
/// `detail`, texte rédigé pour être lu (`ConfigProblem`, ou erreur de construction du client).
fn config(kind: ConfigKind, detail: &str) -> AppError {
    let message = match kind {
        ConfigKind::CredentialsMissing => {
            "PISTE credentials missing: set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET (from \
             your piste.gouv.fr application, section OAuth Credentials)."
                .to_owned()
        }
        ConfigKind::OAuthResponse => "PISTE OAuth returned no access_token.".to_owned(),
        ConfigKind::ApiEndpoint => {
            "Legifrance endpoint not found: check LF_PISTE_BASE_URL.".to_owned()
        }
        ConfigKind::OAuthEndpoint => {
            "PISTE OAuth endpoint not found: check LF_PISTE_OAUTH_URL.".to_owned()
        }
        ConfigKind::Settings => clip(detail, SETTINGS_DETAIL_MAX),
    };
    AppError::config(message)
}

/// Traduit une erreur du port de doctrine en `AppError` (05 §5.14, §5.15).
///
/// `subject` est l'identifiant demandé, cité par le message `not_found` de `fr_get_bofip` (vide
/// pour `fr_search_bofip`). Le `match` est exhaustif. Aucun `detail` n'est recopié, aucun
/// `Display` de [`DoctrineError`] n'est appelé : le message est bâti sur la variante, le statut
/// et le [`PortalCode`], et il nomme le BOFiP, jamais PISTE ni Légifrance.
#[must_use]
pub fn doctrine_error(tool: ToolName, subject: &str, error: &DoctrineError) -> AppError {
    match error {
        DoctrineError::Disabled => AppError::config(DOCTRINE_DISABLED_MESSAGE),
        DoctrineError::NotFound => doctrine_not_found(tool, subject),
        DoctrineError::RateLimited { retry_after } => doctrine_rate_limited(*retry_after),
        DoctrineError::InvalidRequest { status, code } => doctrine_rejected(*status, code.as_ref()),
        DoctrineError::Upstream { status, retryable, detail: _ } => {
            doctrine_upstream(*status, *retryable)
        }
        DoctrineError::Timeout => AppError::Upstream {
            message: format!("the BOFiP portal did not answer in time{}", retry_suffix(true)),
            cause: UpstreamCause::Timeout,
        },
        DoctrineError::Decode { detail: _ } => doctrine_decode(DOCTRINE_DECODE_MESSAGE),
        DoctrineError::TooLarge { detail: _ } => doctrine_decode(DOCTRINE_TOO_LARGE_MESSAGE),
    }
}

/// Réponse du portail inexploitable : non réessayable, donc sans invitation à réessayer.
fn doctrine_decode(message: &str) -> AppError {
    AppError::Upstream { message: message.to_owned(), cause: UpstreamCause::Decode }
}

/// Message `not_found` de `fr_get_bofip` (05 §5.15). Une recherche ne peut pas le recevoir :
/// repli défensif sur le message de `Decode`.
fn doctrine_not_found(tool: ToolName, subject: &str) -> AppError {
    match tool {
        ToolName::FR_GET_BOFIP => AppError::not_found(format!(
            "No BOFiP publication found for {subject}. Check the id, or search with \
             fr_search_bofip."
        )),
        _ => doctrine_decode(DOCTRINE_DECODE_MESSAGE),
    }
}

/// `publication_id` qui ne désigne aucune des publications de l'identifiant (05 §5.15) : le
/// message nomme le ou les numéros qui existent, dans l'ordre reçu.
#[must_use]
pub fn doctrine_publication_not_found(
    id: &BoiId,
    wanted: PublicationId,
    existing: &[PublicationId],
) -> AppError {
    let numbers = existing.iter().map(ToString::to_string).collect::<Vec<_>>().join(" or ");
    AppError::not_found(format!(
        "No BOFiP publication {wanted} for {id}: publication_id must be {numbers}."
    ))
}

/// Quota du portail, repos de la source ou budget du jour : secondes arrondies au supérieur, ou
/// « later » sans délai exploitable (absent ou nul).
fn doctrine_rate_limited(retry_after: Option<Duration>) -> AppError {
    let message = match retry_after {
        Some(delay) if !delay.is_zero() => {
            format!("BOFiP portal quota reached; retry in {} s.", ceil_secs(delay))
        }
        Some(_) | None => "BOFiP portal quota reached; retry later.".to_owned(),
    };
    AppError::RateLimited { message, retry_after }
}

/// Refus 400 du portail : le statut, et le code d'erreur quand il a la forme attendue.
fn doctrine_rejected(status: u16, code: Option<&PortalCode>) -> AppError {
    let code = code.map_or_else(String::new, |code| format!(", {}", code.as_str()));
    AppError::Upstream {
        message: format!("the BOFiP portal rejected the request (HTTP {status}{code}); report it."),
        cause: UpstreamCause::Status(status),
    }
}

/// Panne du portail. Sans statut, c'est une erreur réseau.
fn doctrine_upstream(status: Option<u16>, retryable: bool) -> AppError {
    let suffix = retry_suffix(retryable);
    match status {
        Some(status) => AppError::Upstream {
            message: format!("BOFiP portal HTTP {status}{}{suffix}", status_reason(status)),
            cause: UpstreamCause::Status(status),
        },
        None => AppError::Upstream {
            message: format!("could not reach the BOFiP portal (connection failed){suffix}"),
            cause: UpstreamCause::Network,
        },
    }
}

/// Message vu par le modèle pour une erreur du port de Service-Public (05 §5.16, §5.17).
///
/// `missing` est la page demandée par une lecture (numéro et public) : un `NotFound` nomme alors
/// l'autre public. Une recherche n'en reçoit jamais : repli sur le message d'une archive
/// illisible. Aucun message ne porte un mot de la recherche.
#[must_use]
pub fn guidance_error(missing: Option<(&SheetId, Audience)>, error: &GuidanceError) -> AppError {
    match error {
        GuidanceError::Disabled => AppError::config(GUIDANCE_DISABLED_MESSAGE),
        GuidanceError::NotFound => missing.map_or_else(
            || guidance_decode(GUIDANCE_DECODE_MESSAGE),
            |(id, audience)| guidance_not_found(id, audience),
        ),
        GuidanceError::RateLimited { retry_after } => guidance_rate_limited(*retry_after),
        GuidanceError::Downloading => AppError::Upstream {
            message: GUIDANCE_DOWNLOADING_MESSAGE.to_owned(),
            cause: UpstreamCause::Deadline,
        },
        GuidanceError::EntryTooLarge { source_url } => AppError::Upstream {
            message: format!(
                "this Service-Public page is too large to read here; read it at {source_url}."
            ),
            cause: UpstreamCause::Decode,
        },
        GuidanceError::Upstream { status, retryable, detail: _ } => {
            guidance_upstream(*status, *retryable)
        }
        GuidanceError::Timeout => AppError::Upstream {
            message: format!(
                "the Service-Public server did not answer in time{}",
                retry_suffix(true)
            ),
            cause: UpstreamCause::Timeout,
        },
        GuidanceError::Decode { detail: _ } => guidance_decode(GUIDANCE_DECODE_MESSAGE),
        GuidanceError::TooLarge { detail: _ } => guidance_decode(GUIDANCE_TOO_LARGE_MESSAGE),
    }
}

/// Numéro absent de l'archive du public demandé (05 §5.17) : le message nomme l'autre public.
#[must_use]
pub fn guidance_not_found(id: &SheetId, audience: Audience) -> AppError {
    AppError::not_found(format!(
        "No Service-Public sheet or folder {id} for {}. Try audience {}, or search with \
         fr_search_service_public.",
        audience.name(),
        audience.other().name()
    ))
}

/// Archive ou page inexploitable : non réessayable, donc sans invitation à réessayer.
fn guidance_decode(message: &str) -> AppError {
    AppError::Upstream { message: message.to_owned(), cause: UpstreamCause::Decode }
}

/// Refus 429 ou repos de la source : secondes arrondies au supérieur, ou « later » sans délai
/// exploitable (absent ou nul).
fn guidance_rate_limited(retry_after: Option<Duration>) -> AppError {
    let message = match retry_after {
        Some(delay) if !delay.is_zero() => {
            format!("Service-Public server quota reached; retry in {} s.", ceil_secs(delay))
        }
        Some(_) | None => "Service-Public server quota reached; retry later.".to_owned(),
    };
    AppError::RateLimited { message, retry_after }
}

/// Panne du serveur de la DILA. Sans statut, c'est une erreur réseau.
fn guidance_upstream(status: Option<u16>, retryable: bool) -> AppError {
    let suffix = retry_suffix(retryable);
    match status {
        Some(status) => AppError::Upstream {
            message: format!(
                "Service-Public server HTTP {status}{}{suffix}",
                status_reason(status)
            ),
            cause: UpstreamCause::Status(status),
        },
        None => AppError::Upstream {
            message: format!(
                "could not reach the Service-Public server (connection failed){suffix}"
            ),
            cause: UpstreamCause::Network,
        },
    }
}

/// Traduit une erreur du port Judilibre en `AppError` (05 §5.18, §5.19 ; ADR-0035 décision 9).
///
/// `missing` est la décision demandée par une lecture, que le message `not_found` cite (`None`
/// pour une recherche). Le `match` est exhaustif. Aucun `detail` n'est recopié, sauf celui d'un
/// `Config { kind: Settings }`, texte de la configuration ; aucun `Display` de [`CaseLawError`]
/// n'est appelé. Aucun message ne porte un mot de la recherche.
#[must_use]
pub fn case_law_error(missing: Option<&JudilibreId>, error: &CaseLawError) -> AppError {
    match error {
        CaseLawError::Disabled => AppError::config(JUDILIBRE_DISABLED_MESSAGE),
        CaseLawError::NotSubscribed
        | CaseLawError::Auth { origin: AuthOrigin::Api, status: Some(403), detail: _ } => {
            AppError::config(JUDILIBRE_NOT_SUBSCRIBED_MESSAGE)
        }
        CaseLawError::NotFound => missing.map_or_else(
            || case_law_decode(JUDILIBRE_DECODE_MESSAGE),
            |id| {
                AppError::not_found(format!(
                    "No Judilibre decision {id}. Search with fr_search_judilibre."
                ))
            },
        ),
        CaseLawError::RateLimited { retry_after } => rate_limited(*retry_after),
        CaseLawError::Rejected { status: Some(status) } => AppError::Upstream {
            message: format!("Judilibre rejected the request (HTTP {status}); report it."),
            cause: UpstreamCause::Status(*status),
        },
        CaseLawError::Rejected { status: None } => {
            case_law_decode("the request was not sent to Judilibre; report it.")
        }
        CaseLawError::Upstream { status, retryable, detail: _ } => {
            case_law_upstream(*status, *retryable)
        }
        CaseLawError::Timeout => AppError::Upstream {
            message: format!("Judilibre/PISTE did not answer in time{}", retry_suffix(true)),
            cause: UpstreamCause::Timeout,
        },
        CaseLawError::Auth { origin, status, detail: _ } => auth(*origin, *status),
        CaseLawError::Config { kind: ConfigKind::ApiEndpoint, detail: _ } => {
            AppError::config("Judilibre endpoint not found: check LF_PISTE_BASE_URL.")
        }
        CaseLawError::Config { kind, detail } => config(*kind, detail),
        CaseLawError::Decode { detail: _ } => case_law_decode(JUDILIBRE_DECODE_MESSAGE),
        CaseLawError::TooLarge { detail: _ } => case_law_decode(JUDILIBRE_TOO_LARGE_MESSAGE),
    }
}

/// Réponse de Judilibre inexploitable : non réessayable, donc sans invitation à réessayer.
fn case_law_decode(message: &str) -> AppError {
    AppError::Upstream { message: message.to_owned(), cause: UpstreamCause::Decode }
}

/// Panne de Judilibre ou de PISTE après les réessais. Sans statut, c'est une erreur réseau.
fn case_law_upstream(status: Option<u16>, retryable: bool) -> AppError {
    let suffix = retry_suffix(retryable);
    match status {
        Some(status) => AppError::Upstream {
            message: format!("Judilibre/PISTE HTTP {status}{}{suffix}", status_reason(status)),
            cause: UpstreamCause::Status(status),
        },
        None => AppError::Upstream {
            message: format!("could not reach Judilibre/PISTE (connection failed){suffix}"),
            cause: UpstreamCause::Network,
        },
    }
}

/// Traduit une erreur du port de droit européen (CELLAR / HUDOC) en `AppError` (ADR-0043).
///
/// Aucun `detail` du port n'est recopié vers le modèle, et aucun message ne cite les mots de la
/// recherche.
#[must_use]
pub fn eu_law_error(missing: Option<&EuDocId>, error: &EuLawError) -> AppError {
    match error {
        EuLawError::Disabled => AppError::config(EU_LAW_DISABLED_MESSAGE),
        EuLawError::NotFound => missing.map_or_else(
            || eu_law_decode(EU_LAW_DECODE_MESSAGE),
            |id| {
                AppError::not_found(format!(
                    "No European document found for {id}. Check the id, try language=\"en\", or \
                     search with fr_search_eu."
                ))
            },
        ),
        EuLawError::RateLimited { retry_after } => eu_law_rate_limited(*retry_after),
        EuLawError::InvalidRequest { status } => AppError::Upstream {
            message: format!("EU law source rejected the request (HTTP {status}); report it."),
            cause: UpstreamCause::Status(*status),
        },
        EuLawError::Upstream { status, retryable, detail: _ } => {
            eu_law_upstream(*status, *retryable)
        }
        EuLawError::Timeout => AppError::Upstream {
            message: format!("EU law sources did not answer in time{}", retry_suffix(true)),
            cause: UpstreamCause::Timeout,
        },
        EuLawError::Decode { detail: _ } => eu_law_decode(EU_LAW_DECODE_MESSAGE),
        EuLawError::TooLarge { detail: _ } => eu_law_decode(EU_LAW_TOO_LARGE_MESSAGE),
    }
}

/// Réponse européenne inexploitable : non réessayable.
fn eu_law_decode(message: &str) -> AppError {
    AppError::Upstream { message: message.to_owned(), cause: UpstreamCause::Decode }
}

/// Refus 429 ou repos d'un hôte européen.
fn eu_law_rate_limited(retry_after: Option<Duration>) -> AppError {
    let message = match retry_after {
        Some(delay) if !delay.is_zero() => {
            format!("EU law source quota reached; retry in {} s.", ceil_secs(delay))
        }
        Some(_) | None => "EU law source quota reached; retry later.".to_owned(),
    };
    AppError::RateLimited { message, retry_after }
}

/// Panne d'un hôte européen (CELLAR ou HUDOC).
fn eu_law_upstream(status: Option<u16>, retryable: bool) -> AppError {
    let suffix = retry_suffix(retryable);
    match status {
        Some(status) => AppError::Upstream {
            message: format!("EU law source HTTP {status}{}{suffix}", status_reason(status)),
            cause: UpstreamCause::Status(status),
        },
        None => AppError::Upstream {
            message: format!("could not reach EU law sources (connection failed){suffix}"),
            cause: UpstreamCause::Network,
        },
    }
}

/// Longueur maximale, en caractères, d'une valeur de l'utilisateur recopiée dans un message
/// (E-27, 03 §2.7) : au-delà, la valeur est coupée et suivie de `…`.
const SHOWN_MAX_CHARS: usize = 64;

/// Plus grande borne d'un entier : une borne haute à `i64::MAX` s'écrit ouverte, `(1..)`.
const OPEN_ENDED: i64 = i64::MAX;

/// `value` telle que le modèle la lit entre apostrophes : coupée à 64 caractères (`…` ensuite),
/// barre oblique inverse, retours à la ligne, contrôles, séparateurs de ligne Unicode et
/// caractères invisibles (format, bidi, largeur nulle : [`is_invisible`], source unique avec le
/// nettoyage des textes) échappés.
fn shown(value: &str) -> String {
    let mut chars = value.chars();
    let mut out = String::new();
    for c in chars.by_ref().take(SHOWN_MAX_CHARS) {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') || is_invisible(c) => {
                out.extend(c.escape_unicode());
            }
            c => out.push(c),
        }
    }
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

/// Argument absent (`text_id is required.`, parité P-012).
#[must_use]
pub fn required(field: &str) -> AppError {
    AppError::invalid_argument(format!("{field} is required."))
}

/// Entier hors de ses bornes incluses (`page_size=0 out of range (1..100).`, parité P-011).
/// Une borne haute à `i64::MAX` s'écrit ouverte : `page=0 out of range (1..).`
#[must_use]
pub fn out_of_range(field: &'static str, value: i64, min: i64, max: i64) -> AppError {
    let upper = if max == OPEN_ENDED { String::new() } else { max.to_string() };
    AppError::invalid_argument(format!("{field}={value} out of range ({min}..{upper})."))
}

/// Valeur hors d'une liste fermée (`match='or' must be one of ['all', 'any', 'exact'].`). La
/// valeur est recopiée par `shown` ; `allowed` s'écrit tel que donné, dans l'ordre reçu.
#[must_use]
pub fn not_one_of(field: &'static str, value: &str, allowed: &[&str]) -> AppError {
    let list = allowed.iter().map(|item| format!("'{item}'")).collect::<Vec<_>>().join(", ");
    AppError::invalid_argument(format!("{field}='{}' must be one of [{list}].", shown(value)))
}

/// Erreur du domaine rendue au modèle (03 §9, 05 §7.3), pour l'argument par défaut de l'outil :
/// l'identifiant de [`id_field`] et la date `date`. Un cas d'usage qui connaît l'argument fautif
/// (`date_from`, `version_date`...) appelle [`domain_arg`].
#[must_use]
pub fn domain(tool: ToolName, error: &DomainError) -> AppError {
    domain_arg(tool, None, error)
}

/// Comme [`domain`], en nommant l'argument fautif quand l'erreur ne le porte pas (`InvalidDate`,
/// `InvalidEcli`). Pour un identifiant, `arg` remplace le nom de [`id_field`].
///
/// La famille « entrée » de 03 §9 donne `invalid_arg`, avec la phrase d'aide qui cite l'outil à
/// employer. La famille « données amont » (`HitKindMismatch`, `TocTooDeep`, `TextTooLarge`) et
/// l'invariant de construction `EmptyCoverageGaps` ne sont pas une faute de l'utilisateur : ils
/// rendent le message de `Decode` (`upstream_error`). Le `match` est exhaustif : une variante
/// ajoutée au domaine casse la compilation.
#[must_use]
pub fn domain_arg(tool: ToolName, arg: Option<&'static str>, error: &DomainError) -> AppError {
    let id = arg.unwrap_or_else(|| id_field(tool));
    match error {
        DomainError::InvalidId { input, expected, .. } => {
            invalid_argument(invalid_id(id, input, expected))
        }
        DomainError::BadSuffix { input, .. } => invalid_argument(format!(
            "{id}='{}': invalid version suffix (expected _DD-MM-YYYY, e.g. _08-09-2023).",
            shown(input)
        )),
        DomainError::InvalidDate { input, .. } => invalid_date(arg, input),
        DomainError::InvalidEcli { input, .. } => invalid_argument(format!(
            "{}='{}' is not a valid ECLI (expected ECLI:FR:<court>:<year>:<ordinal>).",
            arg.unwrap_or("ecli"),
            shown(input)
        )),
        DomainError::UnknownFond { input, .. } => {
            let mut names = Fond::ALL.map(Fond::name);
            names.sort_unstable();
            not_one_of("fond", input, &names)
        }
        DomainError::EmptyQuery => required("query"),
        DomainError::QueryTooLong { len, max } => invalid_argument(format!(
            "query is too long ({len} characters, max {max}); shorten it."
        )),
        DomainError::FocusTooLong { len, max } => {
            invalid_argument(format!("focus is {len} characters long (max {max}); shorten it."))
        }
        DomainError::UnbalancedQuotes => invalid_argument(
            "query has an unbalanced double quote (\"): close it or remove it.".to_owned(),
        ),
        DomainError::OutOfRange { field, value, min, max } => {
            out_of_range(field, *value, *min, *max)
        }
        DomainError::InvertedDateRange { from, to } => {
            invalid_argument(format!("date_from={from} is after date_to={to}."))
        }
        DomainError::VersionDateNotApplicable { fond: _ } => invalid_argument(
            "version_date only applies to fond LODA or CODE; remove it, or use \
             date_from/date_to."
                .to_owned(),
        ),
        DomainError::DateFilterNotApplicable { fond } => {
            let hint = if fond.needs_version_date() { "; use version_date" } else { "" };
            invalid_argument(format!("date_from/date_to are not supported for fond={fond}{hint}."))
        }
        DomainError::InForceOnlyNotApplicable { fond } => invalid_argument(format!(
            "in_force_only only applies to fond KALI, not {fond}; set fond=KALI or remove it."
        )),
        DomainError::PageBeyondReach { page, page_size, max } => invalid_argument(format!(
            "page={page} with page_size={page_size} goes beyond the {max} reachable results; {}",
            narrow_hint(tool)
        )),
        DomainError::OffsetPastEnd { offset, text_length } => invalid_argument(format!(
            "offset={offset} is at or past the end of the text (text_length={text_length}); restart \
             from offset=0 or omit offset."
        )),
        DomainError::FocusWithoutTerms => invalid_argument(
            "focus contains no searchable word (only stop words or punctuation); give a few \
             meaningful words or omit focus."
                .to_owned(),
        ),
        DomainError::TocOffsetPastEnd { offset, total } => invalid_argument(format!(
            "toc_offset={offset} is past the end of the table of contents (toc_total={total}); \
             restart from toc_offset=0."
        )),
        DomainError::NumberKindNotApplicable { fond, kind } => {
            invalid_argument(format!("{kind} is not a number kind of fond {fond}."))
        }
        DomainError::InvalidBoiId { input, .. } => invalid_boi_id(id, input),
        DomainError::InvalidSerie { input, .. } => invalid_serie(input),
        DomainError::InvalidSheetId { input, .. } => invalid_sheet_id(id, input),
        DomainError::InvalidJudilibreId { input, .. } => invalid_judilibre_id(id, input),
        DomainError::InvalidCitedArticle { input, .. } => invalid_cited_article(input),
        DomainError::QueryWithoutWords => invalid_argument(QUERY_WITHOUT_WORDS),
        DomainError::DeadlineOutOfRange { field, min_year, max_year } => {
            invalid_deadline_range(field, *min_year, *max_year)
        }
        DomainError::DeadlineUnitNotApplicable { mode, unit } => {
            invalid_deadline_unit(*mode, *unit)
        }
        DomainError::FiscalYearEndExtensionNotApplicable => {
            invalid_argument(FISCAL_YEAR_END_EXTENSION_MESSAGE)
        }
        DomainError::InvalidEuId { input, .. } => invalid_eu_id(id, input),
        DomainError::InvalidEuSource { input, .. } => {
            not_one_of("source", input, &["all", "eurlex", "cjue", "cedh"])
        }
        DomainError::InvalidEuLanguage { input, .. } => {
            not_one_of("language", input, &["fr", "en"])
        }
        DomainError::HitKindMismatch { .. }
        | DomainError::TocTooDeep { .. }
        | DomainError::TextTooLarge { .. }
        | DomainError::EmptyCoverageGaps => decode(),
    }
}

/// Message d'une requête du BOFiP sans lettre ni chiffre (05 §5.14).
const QUERY_WITHOUT_WORDS: &str = "query contains no searchable word (only punctuation or symbols); \
                                   give a few plain words.";

/// Identifiant qui n'a pas la forme d'un identifiant du BOFiP (05 §5.15) : l'argument `id` est
/// nommé, la valeur recopiée sous forme sûre, et le message dit où en trouver un.
fn invalid_boi_id(id: &str, input: &str) -> AppError {
    invalid_argument(format!(
        "{id}='{}' is not a BOFiP identifier (letters, digits and hyphens, e.g. \
         BOI-ENR-DMTG-10-50-20); find one with fr_search_bofip.",
        shown(input)
    ))
}

/// Numéro qui n'a pas la forme d'un numéro de Service-Public (05 §5.17) : l'argument est nommé,
/// la valeur recopiée sous forme sûre, et le message dit où en trouver un.
fn invalid_sheet_id(id: &str, input: &str) -> AppError {
    invalid_argument(format!(
        "{id}='{}' is not a Service-Public id (F for a sheet or N for a folder, then 1 to 7 \
         digits, e.g. F1437); find one with fr_search_service_public.",
        shown(input)
    ))
}

/// Identifiant qui n'a pas la forme d'un identifiant de Judilibre (05 §5.19) : l'argument est
/// nommé, la valeur recopiée sous forme sûre, et le message dit où en trouver un.
fn invalid_judilibre_id(id: &str, input: &str) -> AppError {
    invalid_argument(format!(
        "{id}='{}' is not a Judilibre id (24 hexadecimal characters, e.g. \
         5fca624b7eeb384a40cafb85); find one with fr_search_judilibre.",
        shown(input)
    ))
}

/// Identifiant qui n'a pas la forme d'un identifiant européen (CELEX, ECLI UE/CEDH, HUDOC).
fn invalid_eu_id(id: &str, input: &str) -> AppError {
    invalid_argument(format!(
        "{id}='{}' is not a European document id (CELEX like 32016R0679, EU/ECHR ECLI like \
         ECLI:EU:C:2020:559, or HUDOC:001-145240); find one with fr_search_eu.",
        shown(input)
    ))
}

/// Citation d'article de code mal formée pour la recherche inverse Service-Public (ADR-0038).
fn invalid_cited_article(input: &str) -> AppError {
    invalid_argument(format!(
        "cited_article='{}' must name one code article from a known French code (for example \
         \"Code civil, art. 1240\" or \"Code du travail, art. L1234-1\").",
        shown(input)
    ))
}

/// Date mal formée ou hors plage `VersionDate` (L4-09, protocol-6).
fn invalid_date(arg: Option<&'static str>, input: &str) -> AppError {
    let field = arg.unwrap_or("date");
    if CivilDate::is_iso(input) {
        invalid_argument(format!(
            "{field}='{}' is outside the supported range ({}..{}).",
            shown(input),
            VersionDate::MIN,
            VersionDate::MAX
        ))
    } else {
        invalid_argument(format!(
            "{field}='{}' is not a valid date (expected YYYY-MM-DD, e.g. 2026-10-15).",
            shown(input)
        ))
    }
}

/// Refus d'`extend_if_non_working=true` sur `fiscal_year_end` (ADR-0040, arbitrage A1).
const FISCAL_YEAR_END_EXTENSION_MESSAGE: &str = "extend_if_non_working=true is not supported for \
    mode='fiscal_year_end' (year-end fiscal deadlines expire on 31 December; omit it or pass \
    false).";

/// Date hors de la plage calendaire du moteur de délais (`1900..=2199`, ADR-0040).
fn invalid_deadline_range(field: &'static str, min_year: u16, max_year: u16) -> AppError {
    invalid_argument(format!(
        "{field} is outside the supported calendar range ({min_year}-01-01..{max_year}-12-31)."
    ))
}

/// Unité incompatible avec le mode de calcul de délai demandé (ADR-0040, arbitrage A4).
fn invalid_deadline_unit(
    mode: lf_domain::deadline::DeadlineMode,
    unit: lf_domain::deadline::DeadlineUnit,
) -> AppError {
    invalid_argument(format!(
        "unit='{unit}' is not supported for mode='{mode}' (expected {}).",
        mode.allowed_units_label()
    ))
}

/// Code de série mal formé (05 §5.14). Un code bien formé mais inconnu n'est pas une erreur : la
/// recherche rend alors zéro résultat.
fn invalid_serie(input: &str) -> AppError {
    invalid_argument(format!(
        "serie='{}' is not a BOFiP serie code (1 to 16 letters or digits, e.g. ENR, IR, RFPI); \
         omit it to search every serie.",
        shown(input)
    ))
}

/// Comment resserrer une recherche dont la page sort de la fenêtre atteignable : chaque moteur a
/// ses filtres, et celui du BOFiP n'a ni mode de correspondance ni période.
fn narrow_hint(tool: ToolName) -> &'static str {
    match tool {
        ToolName::FR_SEARCH_BOFIP => "narrow the query with more words or with serie.",
        ToolName::FR_SEARCH_JUDILIBRE => {
            "narrow the query with match, courts, part or date_from/date_to."
        }
        ToolName::FR_SEARCH_EU => "narrow the query with more words, source or date_from/date_to.",
        _ => "narrow the query with match or date_from/date_to.",
    }
}

/// Nom de l'argument identifiant de l'outil (`text_id` pour `fr_get_act`...), `id` par défaut.
/// Les resources reprennent le nom de la variable de leur gabarit (05 §8.2).
#[must_use]
pub fn id_field(tool: ToolName) -> &'static str {
    match tool {
        ToolName::FR_GET_ACT | ToolName::RESOURCE_ACT => "text_id",
        ToolName::FR_GET_TEXT
        | ToolName::FR_DIFF_ARTICLE
        | ToolName::RESOURCE_ARTICLE
        | ToolName::RESOURCE_CODE_ARTICLE => "article_id",
        ToolName::FR_GET_DECISION | ToolName::RESOURCE_DECISION => "decision_id",
        ToolName::FR_GET_DELIBERATION => "deliberation_id",
        ToolName::FR_GET_CONVENTION => "convention_id",
        ToolName::FR_GET_COMPANY_AGREEMENT => "agreement_id",
        _ => "id",
    }
}

/// Ce que désigne un préfixe d'identifiant et l'outil qui le lit (table d'aide de 03 §2.7).
const PREFIX_HELP: [(&str, &str, &str); 10] = [
    ("LEGITEXT", "a whole text", ToolName::FR_GET_ACT.as_str()),
    ("JORFTEXT", "a Journal officiel text", ToolName::FR_GET_ACT.as_str()),
    ("LEGIARTI", "an article", ToolName::FR_GET_TEXT.as_str()),
    ("KALIARTI", "an article", ToolName::FR_GET_TEXT.as_str()),
    ("JURITEXT", "a court decision", ToolName::FR_GET_DECISION.as_str()),
    ("CONSTEXT", "a court decision", ToolName::FR_GET_DECISION.as_str()),
    ("CETATEXT", "a court decision", ToolName::FR_GET_DECISION.as_str()),
    ("CNILTEXT", "a CNIL deliberation", ToolName::FR_GET_DELIBERATION.as_str()),
    ("KALITEXT", "a collective agreement", ToolName::FR_GET_CONVENTION.as_str()),
    ("ACCOTEXT", "a company agreement", ToolName::FR_GET_COMPANY_AGREEMENT.as_str()),
];

/// Identifiant bien formé d'un exemple, par préfixe (`e.g.` des messages de chiffres).
const EXAMPLE_IDS: [(&str, &str); 8] = [
    ("LEGITEXT", "LEGITEXT000006070721"),
    ("JORFTEXT", "JORFTEXT000054341315"),
    ("LEGIARTI", "LEGIARTI000006419288"),
    ("JURITEXT", "JURITEXT000037999394"),
    ("CNILTEXT", "CNILTEXT000053352643"),
    ("KALITEXT", "KALITEXT000005652329"),
    ("ACCOTEXT", "ACCOTEXT000037731479"),
    ("KALIARTI", "KALIARTI000049886059"),
];

/// Préfixes admis lus dans `expected` (`LEGITEXT`, `LEGIARTI or KALIARTI`, `JURITEXT, CONSTEXT or
/// CETATEXT`) ; vide quand `expected` n'en liste pas (`8 letters`).
fn expected_prefixes(expected: &str) -> Vec<&str> {
    expected
        .split([',', ' '])
        .filter(|word| word.len() == 8 && word.bytes().all(|b| b.is_ascii_uppercase()))
        .collect()
}

/// L'entrée (rendue par [`shown`]) d'un identifiant dont **aucun préfixe** n'est connu du
/// domaine, `None` pour toute autre erreur, y compris un préfixe connu suivi de chiffres faux
/// (L4-10). L'erreur du domaine liste alors les dix familles ; un outil qui n'en lit que
/// quelques-unes rédige sa propre phrase.
#[must_use]
pub(crate) fn unknown_id_family(error: &DomainError) -> Option<String> {
    match error {
        DomainError::InvalidId { input, expected, .. } if expected_prefixes(expected).len() > 1 => {
            Some(shown(input))
        }
        _ => None,
    }
}

/// Message d'un identifiant refusé (03 §2.7) : mauvaise famille, préfixe inconnu ou chiffres.
fn invalid_id(field: &str, input: &str, expected: &str) -> String {
    let prefixes = expected_prefixes(expected);
    let value = shown(input);
    let head: String = input.trim_start().chars().take(8).collect::<String>().to_ascii_uppercase();
    // Le bon préfixe suivi d'un reste qui n'est pas 12 chiffres.
    if prefixes.contains(&head.as_str()) {
        let example = prefixes.first().map_or_else(String::new, |prefix| {
            EXAMPLE_IDS.iter().find(|(known, _)| known == prefix).map_or_else(
                || format!("{prefix}000000000001"),
                |(_, example)| (*example).to_owned(),
            )
        });
        return format!(
            "{field}='{value}' must be {expected} followed by exactly 12 digits (e.g. {example})."
        );
    }
    let wanted = match prefixes.as_slice() {
        [] => {
            return format!(
                "{field}='{value}' must be a Legifrance identifier ({expected} followed by 12 \
                 digits)."
            );
        }
        [_, _, _, ..] => format!(
            "start with one of ({})",
            prefixes.iter().map(|p| format!("'{p}'")).collect::<Vec<_>>().join(", ")
        ),
        [one] => format!("be a Legifrance {one}... identifier"),
        [first, second] => format!("be a Legifrance {first}... or {second}... identifier"),
    };
    let help = PREFIX_HELP
        .iter()
        .find(|(prefix, ..)| *prefix == head)
        .map(|(_, what, tool)| {
            let then = if head == "LEGITEXT" && field == "article_id" {
                ", then pick an article_id from its table of contents"
            } else {
                ""
            };
            format!(" {head}... identifies {what}: use {tool}{then}.")
        })
        .unwrap_or_default();
    format!("{field}='{value}' must {wanted}.{help}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::audit::AuditErrorKind;
    use pretty_assertions::assert_eq;

    const ID: &str = "LEGITEXT000006070721";
    /// Détail factice portant une URL, un en-tête et un secret client : aucun ne doit atteindre
    /// le modèle (hors `ConfigKind::Settings` et `InvalidRequest`, dont le détail est rédigé
    /// pour être lu).
    const SENTINEL: &str = "GET https://example.invalid/oauth/token Bearer abc client_secret=x";

    /// Code, cause et message d'une `AppError` : la forme de la table de 02 §9.2.
    fn view(error: &AppError) -> (Option<ErrorCode>, Option<UpstreamCause>, &str) {
        (error.code(), error.cause(), error.message())
    }

    fn upstream(status: Option<u16>, retryable: bool) -> CorpusError {
        CorpusError::Upstream { status, retryable, detail: SENTINEL.to_owned() }
    }

    fn auth(origin: AuthOrigin, status: Option<u16>) -> CorpusError {
        CorpusError::Auth { origin, status, detail: SENTINEL.to_owned() }
    }

    fn config(kind: ConfigKind) -> CorpusError {
        CorpusError::Config { kind, detail: SENTINEL.to_owned() }
    }

    fn expected_upstream(cause: UpstreamCause, message: &str) -> AppError {
        AppError::Upstream { cause, message: message.to_owned() }
    }

    /// Une ligne de la table 02 §9.2 : erreur du corpus, code, cause, message.
    type Row = (CorpusError, Option<ErrorCode>, Option<UpstreamCause>, &'static str);

    /// Lignes 13, 13 bis et 15 : ressource absente et requête refusée.
    fn rows_request() -> Vec<Row> {
        use ErrorCode::{NotFound, UpstreamError};
        vec![
            // 02 §9.2 ligne 13 et 13 bis.
            (
                CorpusError::NotFound { what: ID.to_owned() },
                Some(NotFound),
                None,
                "No article found for LEGITEXT000006070721. Check the id, or find the article \
                 with fr_get_act or fr_search.",
            ),
            // Ligne 15 : 400 puis page de la passerelle (403), puis garde locale.
            (
                CorpusError::InvalidRequest { status: Some(400), detail: "bad facet".to_owned() },
                Some(UpstreamError),
                Some(UpstreamCause::Status(400)),
                "Legifrance rejected the request (HTTP 400): bad facet",
            ),
            (
                CorpusError::InvalidRequest { status: Some(403), detail: "gateway".to_owned() },
                Some(UpstreamError),
                Some(UpstreamCause::Status(403)),
                "Legifrance rejected the request (HTTP 403): gateway",
            ),
            (
                CorpusError::InvalidRequest { status: None, detail: "empty text".to_owned() },
                Some(UpstreamError),
                Some(UpstreamCause::Decode),
                "the request was not sent to Legifrance (empty text); report it.",
            ),
        ]
    }

    /// Lignes 16, 17 et 18 : quota, statuts HTTP, réseau et délai de requête.
    fn rows_upstream() -> Vec<Row> {
        use ErrorCode::{RateLimited, UpstreamError};
        vec![
            // Ligne 17 : réessayable puis non réessayable ; ligne 18 : réseau.
            (
                upstream(Some(503), true),
                Some(UpstreamError),
                Some(UpstreamCause::Status(503)),
                "Legifrance/PISTE HTTP 503 (service unavailable); retry once, then report it.",
            ),
            (
                upstream(Some(500), false),
                Some(UpstreamError),
                Some(UpstreamCause::Status(500)),
                "Legifrance/PISTE HTTP 500 (internal server error); report it.",
            ),
            (
                upstream(None, true),
                Some(UpstreamError),
                Some(UpstreamCause::Network),
                "could not reach Legifrance/PISTE (connection failed); retry once, then report it.",
            ),
            // Ligne 18 : délai de requête.
            (
                CorpusError::Timeout,
                Some(UpstreamError),
                Some(UpstreamCause::Timeout),
                "Legifrance/PISTE did not answer in time; retry once, then report it.",
            ),
            // Ligne 16.
            (
                CorpusError::RateLimited { retry_after: Some(Duration::from_secs(12)) },
                Some(RateLimited),
                None,
                "PISTE quota reached; retry in 12 s.",
            ),
        ]
    }

    /// Lignes 5 à 9, 11, 12, 14 et 19 : identifiants, configuration et corps illisible.
    fn rows_config() -> Vec<Row> {
        use ErrorCode::{ConfigError, UpstreamError};
        let rejected = "PISTE rejected the credentials (HTTP 401): check LF_PISTE_CLIENT_ID, \
                        LF_PISTE_CLIENT_SECRET and LF_PISTE_ENV.";
        vec![
            // Lignes 7, 11 et 12.
            (auth(AuthOrigin::Token, Some(401)), Some(ConfigError), None, rejected),
            (
                auth(AuthOrigin::Api, Some(403)),
                Some(ConfigError),
                None,
                "PISTE denied access (HTTP 403): check that the PISTE application is subscribed \
                 to the Legifrance API.",
            ),
            // Lignes 5, 6, 8, 9 et 14.
            (
                config(ConfigKind::CredentialsMissing),
                Some(ConfigError),
                None,
                "PISTE credentials missing: set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET \
                 (from your piste.gouv.fr application, section OAuth Credentials).",
            ),
            (
                config(ConfigKind::OAuthResponse),
                Some(ConfigError),
                None,
                "PISTE OAuth returned no access_token.",
            ),
            (
                config(ConfigKind::ApiEndpoint),
                Some(ConfigError),
                None,
                "Legifrance endpoint not found: check LF_PISTE_BASE_URL.",
            ),
            (
                config(ConfigKind::OAuthEndpoint),
                Some(ConfigError),
                None,
                "PISTE OAuth endpoint not found: check LF_PISTE_OAUTH_URL.",
            ),
            (
                CorpusError::Config {
                    kind: ConfigKind::Settings,
                    detail: "LF_PISTE_ENV='prod' is invalid: expected sandbox or production."
                        .to_owned(),
                },
                Some(ConfigError),
                None,
                "LF_PISTE_ENV='prod' is invalid: expected sandbox or production.",
            ),
            // Ligne 19.
            (
                CorpusError::Decode { detail: SENTINEL.to_owned() },
                Some(UpstreamError),
                Some(UpstreamCause::Decode),
                "unexpected response from Legifrance; report it.",
            ),
            (
                CorpusError::TooLarge { detail: SENTINEL.to_owned() },
                Some(UpstreamError),
                Some(UpstreamCause::Decode),
                "unexpected response from Legifrance; report it.",
            ),
        ]
    }

    #[test]
    fn corpus_error_maps_to_app_error_table() {
        use ErrorCode::UpstreamError;
        let tool = ToolName::FR_GET_TEXT;
        let rows = [rows_request(), rows_upstream(), rows_config()].concat();
        for (error, code, cause, message) in rows {
            let app = corpus_error(tool, ID, &error);
            assert_eq!(view(&app), (code, cause, message), "{error:?}");
        }
        // TooLarge sur fr_get_act : la consigne propre à C2 (04 §7.3), qui ne nomme que des
        // outils exposés (I-2).
        let too_large = CorpusError::TooLarge { detail: SENTINEL.to_owned() };
        let app = corpus_error(ToolName::FR_GET_ACT, ID, &too_large);
        assert_eq!(
            view(&app),
            (
                Some(UpstreamError),
                Some(UpstreamCause::Decode),
                "this text is too large for fr_get_act; read its articles with fr_get_text, or \
                 find them with fr_search fond=CODE."
            )
        );
    }

    #[test]
    fn too_large_hint_names_only_exposed_tools() {
        // Tout mot `fr_…` de la consigne est un outil de `ToolName::ALL` : le modèle ne doit
        // jamais être orienté vers un outil qui n'existe pas.
        let too_large = CorpusError::TooLarge { detail: String::new() };
        let app = corpus_error(ToolName::FR_GET_ACT, ID, &too_large);
        let named: Vec<&str> = app
            .message()
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|word| word.starts_with("fr_"))
            .collect();
        assert_eq!(named, ["fr_get_act", "fr_get_text", "fr_search"]);
        let exposed: Vec<&str> = ToolName::ALL.iter().map(|tool| tool.as_str()).collect();
        assert!(named.iter().all(|word| exposed.contains(word)), "{named:?}");
    }

    #[test]
    fn auth_message_depends_on_origin_and_status_only() {
        let rejected = |status: &str| {
            format!(
                "PISTE rejected the credentials{status}: check LF_PISTE_CLIENT_ID, \
                 LF_PISTE_CLIENT_SECRET and LF_PISTE_ENV."
            )
        };
        let denied = "PISTE denied access (HTTP 403): check that the PISTE application is \
                      subscribed to the Legifrance API.";
        let rows = [
            (AuthOrigin::Token, Some(400), rejected(" (HTTP 400)")),
            (AuthOrigin::Token, Some(401), rejected(" (HTTP 401)")),
            // Un 403 de l'endpoint du jeton est un refus d'identifiants, pas d'abonnement.
            (AuthOrigin::Token, Some(403), rejected(" (HTTP 403)")),
            (AuthOrigin::Token, None, rejected("")),
            (AuthOrigin::Api, Some(401), rejected(" (HTTP 401)")),
            (AuthOrigin::Api, Some(403), denied.to_owned()),
            (AuthOrigin::Api, None, rejected("")),
        ];
        for (origin, status, message) in rows {
            let app = corpus_error(ToolName::FR_SEARCH, "", &auth(origin, status));
            assert_eq!(view(&app), (Some(ErrorCode::ConfigError), None, message.as_str()));
        }
    }

    #[test]
    fn not_found_messages_match_reference() {
        let rows = [
            (
                ToolName::FR_GET_ACT,
                "LEGITEXT000006070721",
                "No text found for LEGITEXT000006070721. Check the id, or search with fr_search \
                 fond=LODA or CODE.",
            ),
            (
                ToolName::FR_GET_TEXT,
                "LEGIARTI000006419999",
                "No article found for LEGIARTI000006419999. Check the id, or find the article \
                 with fr_get_act or fr_search.",
            ),
            // L4-09 : un KALIARTI se lit avec fr_get_convention, pas avec fr_get_act.
            (
                ToolName::FR_GET_TEXT,
                "KALIARTI000099999999",
                "No article found for KALIARTI000099999999. Check the id, or find the article \
                 with fr_get_convention.",
            ),
            (
                ToolName::FR_GET_DECISION,
                "JURITEXT000007000001",
                "No JURI decision found for JURITEXT000007000001. Check the id, or search with \
                 fr_search.",
            ),
            (
                ToolName::FR_GET_DECISION,
                "CONSTEXT000017665001",
                "No CONSTIT decision found for CONSTEXT000017665001. Check the id, or search \
                 with fr_search.",
            ),
            (
                ToolName::FR_GET_DECISION,
                "CETATEXT000008000001",
                "No CETAT decision found for CETATEXT000008000001. Check the id, or search with \
                 fr_search.",
            ),
            (
                ToolName::FR_GET_DELIBERATION,
                "CNILTEXT000017653001",
                "No CNIL deliberation found for CNILTEXT000017653001. Check the id, or search \
                 with fr_search.",
            ),
            (
                ToolName::FR_GET_CONVENTION,
                "KALITEXT000005635001",
                "No collective agreement text found for KALITEXT000005635001. Check the id, or \
                 search with fr_search.",
            ),
            (
                ToolName::FR_GET_COMPANY_AGREEMENT,
                "ACCOTEXT000030000001",
                "No company agreement found for ACCOTEXT000030000001. Check the id, or search \
                 with fr_search.",
            ),
        ];
        for (tool, id, message) in rows {
            // Les trois origines de l'adapter (404 de ressource, 200 vide, 400 « valider est
            // fausse ») arrivent en `NotFound` : le `what` varie, le message non.
            for what in [id, "empty response", "valider est fausse"] {
                let error = CorpusError::NotFound { what: what.to_owned() };
                let app = corpus_error(tool, id, &error);
                assert_eq!(view(&app), (Some(ErrorCode::NotFound), None, message), "{tool:?}");
            }
        }
        // La table couvre les six outils de lecture de la v0.1. Les sept autres n'y ont pas de
        // ligne : `fr_search`, `fr_coverage` et `fr_search_all` ne reçoivent jamais `NotFound`
        // (04 §11.2, test à part), et `fr_verify_citations`, `fr_resolve`, `fr_get_related` et
        // `fr_diff_article` écrivent leur propre `not_found` dans leur cas d'usage (05 §7.4).
        let covered: Vec<ToolName> = rows.iter().map(|row| row.0).collect();
        let elsewhere = [
            ToolName::FR_SEARCH,
            ToolName::FR_COVERAGE,
            ToolName::FR_SEARCH_ALL,
            ToolName::FR_VERIFY_CITATIONS,
            ToolName::FR_RESOLVE,
            ToolName::FR_GET_RELATED,
            ToolName::FR_DIFF_ARTICLE,
            // BOFiP : `CorpusError` ne les atteint jamais, leurs erreurs viennent de
            // `DoctrineError` (`doctrine_error`, test `doctrine_errors_map_to_the_six_codes`).
            ToolName::FR_SEARCH_BOFIP,
            ToolName::FR_GET_BOFIP,
            // Service-Public : de même, leurs erreurs viennent de `GuidanceError`
            // (`guidance_error`), dont le `not_found` nomme l'autre public.
            ToolName::FR_SEARCH_SERVICE_PUBLIC,
            ToolName::FR_GET_SERVICE_PUBLIC,
            // Judilibre : leurs erreurs viennent de `CaseLawError` (`case_law_error`).
            ToolName::FR_SEARCH_JUDILIBRE,
            ToolName::FR_GET_JUDILIBRE,
            // Calcul des délais : outil local pur, aucune erreur de corpus.
            ToolName::FR_COMPUTE_DEADLINE,
            // Droit européen : leurs erreurs viennent de `EuLawError` (`eu_law_error`).
            ToolName::FR_SEARCH_EU,
            ToolName::FR_GET_EU,
        ];
        for tool in ToolName::ALL {
            assert!(
                covered.contains(&tool) || elsewhere.contains(&tool),
                "{tool:?} sans message not_found"
            );
        }
    }

    #[test]
    fn search_and_coverage_never_receive_not_found_and_fall_back_to_decode() {
        for tool in [ToolName::FR_SEARCH, ToolName::FR_COVERAGE] {
            let error = CorpusError::NotFound { what: "x".to_owned() };
            let app = corpus_error(tool, "", &error);
            assert_eq!(
                app,
                expected_upstream(
                    UpstreamCause::Decode,
                    "unexpected response from Legifrance; report it."
                )
            );
        }
    }

    #[test]
    fn decision_fond_follows_prefix_and_never_panics() {
        let rows = [
            ("JURITEXT000007000001", "JURI"),
            ("CONSTEXT000017665001", "CONSTIT"),
            ("CETATEXT000008000001", "CETAT"),
            // Préfixe inconnu, vide, ou sensible à la casse : JURI, sans panique.
            ("CNILTEXT000017653001", "JURI"),
            ("", "JURI"),
            ("juritext", "JURI"),
            ("é", "JURI"),
        ];
        for (subject, fond) in rows {
            let error = CorpusError::NotFound { what: String::new() };
            let app = corpus_error(ToolName::FR_GET_DECISION, subject, &error);
            let expected = format!(
                "No {fond} decision found for {subject}. Check the id, or search with fr_search."
            );
            assert_eq!(app, AppError::not_found(expected));
        }
    }

    /// Texte d'un refus d'identifiants (S8, S12).
    fn rejected(status: u16) -> String {
        format!(
            "PISTE rejected the credentials (HTTP {status}): check LF_PISTE_CLIENT_ID, \
             LF_PISTE_CLIENT_SECRET and LF_PISTE_ENV."
        )
    }

    fn config_error(message: &str) -> AppError {
        AppError::config(message)
    }

    /// S6 à S9 : identifiants, OAuth, 404.
    fn matrix_s6_to_s9() {
        let act = ToolName::FR_GET_ACT;
        let uri = ID;
        // S6 : identifiants absents.
        assert_eq!(
            corpus_error(act, uri, &config(ConfigKind::CredentialsMissing)),
            config_error(
                "PISTE credentials missing: set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET \
                 (from your piste.gouv.fr application, section OAuth Credentials)."
            )
        );
        // S7 : OAuth 200 sans access_token.
        assert_eq!(
            corpus_error(act, uri, &config(ConfigKind::OAuthResponse)),
            config_error("PISTE OAuth returned no access_token.")
        );
        // S8 : OAuth 4xx, puis OAuth 404.
        assert_eq!(
            corpus_error(act, uri, &auth(AuthOrigin::Token, Some(401))),
            AppError::config(rejected(401))
        );
        assert_eq!(
            corpus_error(act, uri, &config(ConfigKind::OAuthEndpoint)),
            config_error("PISTE OAuth endpoint not found: check LF_PISTE_OAUTH_URL.")
        );
        // S9 : API 404 de ressource, puis 404 de routage.
        assert_eq!(
            corpus_error(act, uri, &CorpusError::NotFound { what: uri.to_owned() }),
            AppError::not_found(
                "No text found for LEGITEXT000006070721. Check the id, or search with fr_search \
                 fond=LODA or CODE."
            )
        );
        assert_eq!(
            corpus_error(act, uri, &config(ConfigKind::ApiEndpoint)),
            config_error("Legifrance endpoint not found: check LF_PISTE_BASE_URL.")
        );
    }

    /// S10 à S12 : 400, 403, 429, 5xx, 401.
    fn matrix_s10_to_s12() {
        use UpstreamCause::Status;
        let act = ToolName::FR_GET_ACT;
        let uri = ID;
        // S10 : 400 d'une recherche, 400 d'une consultation, 403 d'accès.
        let search_400 =
            CorpusError::InvalidRequest { status: Some(400), detail: "HTTP 400 on /search".into() };
        assert_eq!(
            corpus_error(ToolName::FR_SEARCH, "", &search_400),
            expected_upstream(
                Status(400),
                "Legifrance rejected the request (HTTP 400): HTTP 400 on /search"
            )
        );
        let consult_400 = CorpusError::InvalidRequest {
            status: Some(400),
            detail: "HTTP 400 on /consult/lawDecree".into(),
        };
        assert_eq!(
            corpus_error(act, uri, &consult_400),
            expected_upstream(
                Status(400),
                "Legifrance rejected the request (HTTP 400): HTTP 400 on /consult/lawDecree"
            )
        );
        assert_eq!(
            corpus_error(act, uri, &auth(AuthOrigin::Api, Some(403))),
            config_error(
                "PISTE denied access (HTTP 403): check that the PISTE application is subscribed \
                 to the Legifrance API."
            )
        );
        // S11 : 502/503/504 puis 500 puis 429.
        assert_eq!(
            corpus_error(act, uri, &upstream(Some(503), true)),
            expected_upstream(
                Status(503),
                "Legifrance/PISTE HTTP 503 (service unavailable); retry once, then report it."
            )
        );
        assert_eq!(
            corpus_error(act, uri, &upstream(Some(500), false)),
            expected_upstream(
                Status(500),
                "Legifrance/PISTE HTTP 500 (internal server error); report it."
            )
        );
        assert_eq!(
            corpus_error(
                act,
                uri,
                &CorpusError::RateLimited { retry_after: Some(Duration::from_secs(12)) }
            ),
            AppError::RateLimited {
                message: "PISTE quota reached; retry in 12 s.".to_owned(),
                retry_after: Some(Duration::from_secs(12)),
            }
        );
        // S12 : API 401 deux fois.
        assert_eq!(
            corpus_error(act, uri, &auth(AuthOrigin::Api, Some(401))),
            AppError::config(rejected(401))
        );
    }

    /// S13 à S15 et S17 : réseau, délai, corps illisible, charge vide, audit.
    fn matrix_s13_to_s17() {
        use UpstreamCause::{Decode, Network};
        let act = ToolName::FR_GET_ACT;
        let uri = ID;
        // S13 : réseau, délai de requête, délai global.
        assert_eq!(
            corpus_error(act, uri, &upstream(None, true)),
            expected_upstream(
                Network,
                "could not reach Legifrance/PISTE (connection failed); retry once, then report it."
            )
        );
        assert_eq!(
            corpus_error(act, uri, &CorpusError::Timeout),
            expected_upstream(
                UpstreamCause::Timeout,
                "Legifrance/PISTE did not answer in time; retry once, then report it."
            )
        );
        assert_eq!(
            deadline(Duration::from_secs(60)),
            expected_upstream(
                UpstreamCause::Deadline,
                "tool deadline of 60 s exceeded; retry, or narrow the request (smaller \
                 page_size, fewer fonds)."
            )
        );
        // S14 : 200 à corps non JSON, puis corps au-delà de la borne sur fr_get_act (C2).
        assert_eq!(
            corpus_error(act, uri, &CorpusError::Decode { detail: "expected value".into() }),
            expected_upstream(Decode, "unexpected response from Legifrance; report it.")
        );
        assert_eq!(
            corpus_error(act, uri, &CorpusError::TooLarge { detail: "> 16 MiB".into() }),
            expected_upstream(
                Decode,
                "this text is too large for fr_get_act; read its articles with fr_get_text, or \
                 find them with fr_search fond=CODE."
            )
        );
        // S15 : 200 à charge vide ⇒ première phrase de la référence, puis l'aide.
        let empty = CorpusError::NotFound { what: "empty payload".into() };
        assert_eq!(
            corpus_error(act, uri, &empty),
            AppError::not_found(
                "No text found for LEGITEXT000006070721. Check the id, or search with fr_search \
                 fond=LODA or CODE."
            )
        );
        // S17 : audit, sans puis avec code d'origine.
        let failure = AuditError { kind: AuditErrorKind::PermissionDenied, detail: "/x".into() };
        assert_eq!(
            audit(&failure, None),
            AppError::Audit {
                message: "audit log unavailable; the call was not recorded and its result is \
                          withheld (see server logs)."
                    .to_owned(),
                original: None,
            }
        );
        assert_eq!(
            audit(&failure, Some(ErrorCode::UpstreamError)),
            AppError::Audit {
                message: "audit log unavailable; the call was not recorded and its result is \
                          withheld (see server logs). Original error: [upstream_error]."
                    .to_owned(),
                original: Some(ErrorCode::UpstreamError),
            }
        );
    }

    #[test]
    fn error_matrix_s1_to_s17() {
        // S1 à S5 (validation) appartiennent à 3b ; S16 est la ligne 12 de `audited.rs`.
        matrix_s6_to_s9();
        matrix_s10_to_s12();
        matrix_s13_to_s17();
    }

    #[test]
    fn retry_hint_only_for_retryable_failures() {
        let hint = "retry once, then report it.";
        let cases = [
            (upstream(Some(502), true), true),
            (upstream(Some(504), true), true),
            (upstream(None, true), true),
            (CorpusError::Timeout, true),
            (upstream(Some(500), false), false),
            (upstream(Some(418), false), false),
            (upstream(None, false), false),
            (CorpusError::Decode { detail: String::new() }, false),
            (CorpusError::TooLarge { detail: String::new() }, false),
            (CorpusError::InvalidRequest { status: Some(400), detail: String::new() }, false),
            (CorpusError::InvalidRequest { status: None, detail: String::new() }, false),
        ];
        for (error, retryable) in cases {
            let app = corpus_error(ToolName::FR_GET_TEXT, ID, &error);
            assert_eq!(app.message().contains(hint), retryable, "{error:?}");
        }
    }

    #[test]
    fn a_500_or_503_on_a_search_asks_to_rephrase_instead_of_retrying() {
        // E2E search_all-1 et gap5-4 : « travail AND », « NOT », un guillemet orphelin.
        for tool in [ToolName::FR_SEARCH, ToolName::FR_SEARCH_ALL] {
            let app = corpus_error(tool, "", &upstream(Some(503), true));
            assert_eq!(
                app,
                expected_upstream(
                    UpstreamCause::Status(503),
                    "Legifrance/PISTE HTTP 503 (service unavailable); if it repeats, rephrase \
                     the query or report it."
                )
            );
            let app = corpus_error(tool, "", &upstream(Some(500), false));
            assert_eq!(
                app,
                expected_upstream(
                    UpstreamCause::Status(500),
                    "Legifrance/PISTE HTTP 500 (internal server error); if it repeats, \
                     rephrase the query or report it."
                )
            );
        }
    }

    #[test]
    fn other_search_failures_and_other_tools_keep_their_usual_suffix() {
        // Jumeau : seuls 500 et 503 d'une recherche changent.
        for (status, message) in [
            (502, "Legifrance/PISTE HTTP 502 (bad gateway); retry once, then report it."),
            (504, "Legifrance/PISTE HTTP 504 (gateway timeout); retry once, then report it."),
        ] {
            let app = corpus_error(ToolName::FR_SEARCH, "", &upstream(Some(status), true));
            assert_eq!(app.message(), message);
        }
        let timeout = corpus_error(ToolName::FR_SEARCH_ALL, "", &CorpusError::Timeout);
        assert_eq!(
            timeout.message(),
            "Legifrance/PISTE did not answer in time; retry once, then report it."
        );
        let network = corpus_error(ToolName::FR_SEARCH, "", &upstream(None, true));
        assert!(network.message().ends_with("; retry once, then report it."));
        let consult = corpus_error(ToolName::FR_GET_TEXT, ID, &upstream(Some(503), true));
        assert_eq!(
            consult.message(),
            "Legifrance/PISTE HTTP 503 (service unavailable); retry once, then report it."
        );
    }

    #[test]
    fn upstream_reason_phrases_cover_the_documented_statuses_only() {
        let rows = [
            (500, "Legifrance/PISTE HTTP 500 (internal server error); report it."),
            (502, "Legifrance/PISTE HTTP 502 (bad gateway); report it."),
            (503, "Legifrance/PISTE HTTP 503 (service unavailable); report it."),
            (504, "Legifrance/PISTE HTTP 504 (gateway timeout); report it."),
            (418, "Legifrance/PISTE HTTP 418; report it."),
        ];
        for (status, message) in rows {
            let app = corpus_error(ToolName::FR_GET_ACT, ID, &upstream(Some(status), false));
            assert_eq!(app.message(), message);
            assert_eq!(app.cause(), Some(UpstreamCause::Status(status)));
        }
    }

    #[test]
    fn rate_limited_message_with_and_without_retry_after() {
        let rows = [
            (Some(Duration::from_secs(12)), "PISTE quota reached; retry in 12 s."),
            // Arrondi au supérieur : 1,2 s se lit « 2 s », jamais une attente trop courte.
            (Some(Duration::from_millis(1200)), "PISTE quota reached; retry in 2 s."),
            (Some(Duration::from_millis(1)), "PISTE quota reached; retry in 1 s."),
            (Some(Duration::ZERO), "PISTE quota reached; retry in a few seconds."),
            (None, "PISTE quota reached; retry in a few seconds."),
        ];
        for (retry_after, message) in rows {
            let app =
                corpus_error(ToolName::FR_SEARCH, "", &CorpusError::RateLimited { retry_after });
            assert_eq!(app, AppError::RateLimited { message: message.to_owned(), retry_after });
        }
    }

    #[test]
    fn messages_never_echo_corpus_detail() {
        let sentinels = ["Bearer abc", "client_secret=x", "example.invalid", "oauth/token"];
        let kinds = [
            ConfigKind::CredentialsMissing,
            ConfigKind::OAuthResponse,
            ConfigKind::ApiEndpoint,
            ConfigKind::OAuthEndpoint,
        ];
        let mut errors: Vec<CorpusError> = kinds.into_iter().map(config).collect();
        for origin in [AuthOrigin::Token, AuthOrigin::Api] {
            for status in [None, Some(400), Some(401), Some(403)] {
                errors.push(auth(origin, status));
            }
        }
        errors.push(CorpusError::NotFound { what: SENTINEL.to_owned() });
        errors.push(CorpusError::TooLarge { detail: SENTINEL.to_owned() });
        errors.push(CorpusError::Decode { detail: SENTINEL.to_owned() });
        for status in [None, Some(500), Some(503)] {
            for retryable in [false, true] {
                errors.push(upstream(status, retryable));
            }
        }
        // `InvalidRequest` est exclu à dessein : son détail est le message PISTE déjà nettoyé
        // par l'adapter (05 §7.2), recopié, coupé à 200 caractères.
        for tool in ToolName::ALL {
            for error in &errors {
                let app = corpus_error(tool, ID, error);
                let message = app.message();
                for sentinel in sentinels {
                    assert!(
                        !message.contains(sentinel),
                        "{tool:?} {error:?} echoes {sentinel}: {message}"
                    );
                }
            }
        }
    }

    #[test]
    fn invalid_request_detail_is_clipped_to_200_chars() {
        let long = "é".repeat(250);
        for status in [Some(400), None] {
            let error = CorpusError::InvalidRequest { status, detail: long.clone() };
            let app = corpus_error(ToolName::FR_GET_ACT, ID, &error);
            let kept = "é".repeat(200);
            assert!(app.message().contains(&kept), "{status:?}");
            assert!(!app.message().contains(&"é".repeat(201)), "{status:?}");
        }
        // Un détail de 200 caractères pile passe entier.
        let exact = "x".repeat(200);
        let error = CorpusError::InvalidRequest { status: Some(400), detail: exact.clone() };
        let app = corpus_error(ToolName::FR_GET_ACT, ID, &error);
        assert_eq!(app.message(), format!("Legifrance rejected the request (HTTP 400): {exact}"));
    }

    #[test]
    fn config_settings_detail_is_clipped_to_500_chars() {
        let long = "é".repeat(600);
        let error = CorpusError::Config { kind: ConfigKind::Settings, detail: long };
        let app = corpus_error(ToolName::FR_GET_ACT, ID, &error);
        assert_eq!(app, AppError::config("é".repeat(500)));
        let exact = "x".repeat(500);
        let error = CorpusError::Config { kind: ConfigKind::Settings, detail: exact.clone() };
        assert_eq!(corpus_error(ToolName::FR_GET_ACT, ID, &error), AppError::config(exact));
    }

    #[test]
    fn audit_message_names_no_path() {
        let failure = AuditError {
            kind: AuditErrorKind::DiskFull,
            detail: "write /var/log/lf/audit.jsonl: no space left on device".to_owned(),
        };
        for original in [None, Some(ErrorCode::NotFound)] {
            let app = audit(&failure, original);
            for leaked in ["/var/log", "audit.jsonl", "no space", "DiskFull"] {
                let message = app.message();
                assert!(!message.contains(leaked), "{leaked} in {message}");
            }
        }
    }

    #[test]
    fn audit_message_cites_original_code() {
        let failure = AuditError { kind: AuditErrorKind::Io, detail: String::new() };
        for code in ErrorCode::ALL {
            let app = audit(&failure, Some(code));
            let expected = format!(
                "audit log unavailable; the call was not recorded and its result is withheld \
                 (see server logs). Original error: [{}].",
                code.as_str()
            );
            assert_eq!(app.message(), expected);
            assert_eq!(app.code(), Some(ErrorCode::AuditError));
        }
    }

    #[test]
    fn deadline_rounds_up_seconds() {
        let rows = [
            (Duration::from_secs(60), 60),
            (Duration::from_millis(59_200), 60),
            (Duration::from_millis(59_001), 60),
            (Duration::from_millis(1), 1),
            (Duration::from_secs(600), 600),
        ];
        for (budget, seconds) in rows {
            let expected = format!(
                "tool deadline of {seconds} s exceeded; retry, or narrow the request (smaller \
                 page_size, fewer fonds)."
            );
            assert_eq!(deadline(budget), expected_upstream(UpstreamCause::Deadline, &expected));
        }
    }

    #[test]
    fn cancelled_has_no_code_and_a_fixed_message() {
        let app = cancelled();
        assert_eq!(app, expected_upstream(UpstreamCause::Cancelled, "cancelled by client"));
        assert_eq!(app.code(), None);
    }

    #[test]
    fn invalid_argument_keeps_the_given_text() {
        let app = invalid_argument("page=0 out of range (1..).");
        assert_eq!(app, AppError::invalid_argument("page=0 out of range (1..)."));
        assert_eq!(invalid_argument(String::from("a")).message(), "a");
    }

    #[test]
    fn clip_does_not_split_code_points() {
        assert_eq!(clip("abcdef", 3), "abc");
        assert_eq!(clip("abc", 3), "abc");
        assert_eq!(clip("abc", 10), "abc");
        assert_eq!(clip("", 3), "");
        assert_eq!(clip("abc", 0), "");
        // Accents (2 octets), emoji (4 octets), caractère combinant : on compte des points de code.
        assert_eq!(clip("éàü", 2), "éà");
        assert_eq!(clip("a😀b😀", 3), "a😀b");
        assert_eq!(clip("e\u{301}x", 2), "e\u{301}");
    }

    // ---- aides d'argument et erreurs du domaine (vague 0, unité 0C) ----

    use lf_domain::{
        date::VersionDate,
        ecli::Ecli,
        entity::SearchHit,
        id::{AnyId, ArticleId, DecisionId, DocumentId, KaliTextId, LegiTextId},
    };

    fn invalid(message: &str) -> AppError {
        AppError::invalid_argument(message)
    }

    /// Message rendu par `domain` pour l'outil `tool`.
    fn domain_text(tool: ToolName, error: &DomainError) -> String {
        let app = domain(tool, error);
        assert_eq!(app.code(), Some(ErrorCode::InvalidArg), "{error}");
        app.message().to_owned()
    }

    #[test]
    fn required_names_the_argument() {
        assert_eq!(required("text_id"), invalid("text_id is required."));
    }

    #[test]
    fn out_of_range_matches_the_reference_wording() {
        assert_eq!(
            out_of_range("page_size", 0, 1, 100),
            invalid("page_size=0 out of range (1..100).")
        );
        assert_eq!(
            out_of_range("max_chars", -5, 500, 40_000),
            invalid("max_chars=-5 out of range (500..40000).")
        );
        // Borne haute ouverte : `(1..)`.
        assert_eq!(out_of_range("page", 0, 1, i64::MAX), invalid("page=0 out of range (1..)."));
    }

    #[test]
    fn not_one_of_lists_the_allowed_values_in_the_given_order() {
        assert_eq!(
            not_one_of("match", "or", &["all", "any", "exact"]),
            invalid("match='or' must be one of ['all', 'any', 'exact'].")
        );
        assert_eq!(
            not_one_of("detail", "long", &["full", "summary"]).message(),
            "detail='long' must be one of ['full', 'summary']."
        );
    }

    #[test]
    fn unknown_id_family_tells_an_unknown_prefix_from_wrong_digits() {
        // L4-10 : seul un préfixe inconnu (liste des dix familles) donne l'entrée échappée.
        let unknown = DocumentId::parse("foo\u{202e}").unwrap_err();
        assert_eq!(unknown_id_family(&unknown).as_deref(), Some(r"foo\u{202e}"));
        // Un préfixe connu aux chiffres faux, une autre erreur du domaine : `None`.
        let digits = DocumentId::parse("LEGIARTI123").unwrap_err();
        assert_eq!(unknown_id_family(&digits), None);
        assert_eq!(unknown_id_family(&DomainError::EmptyQuery), None);
    }

    #[test]
    fn shown_escapes_controls_and_cuts_at_64_characters() {
        assert_eq!(shown("a\nb\tc\rd"), r"a\nb\tc\rd");
        assert_eq!(shown("a\\b"), r"a\\b");
        assert_eq!(shown("a\u{1b}\u{0}b"), r"a\u{1b}\u{0}b");
        // Séparateurs de ligne et de paragraphe Unicode : échappés aussi.
        assert_eq!(shown("a\u{2028}b\u{2029}"), r"a\u{2028}b\u{2029}");
        // Accents et emoji passent tels quels.
        assert_eq!(shown("é😀"), "é😀");
        // 64 caractères : intacts ; 65 : coupés et suivis de `…`.
        assert_eq!(shown(&"x".repeat(64)), "x".repeat(64));
        assert_eq!(shown(&"x".repeat(65)), format!("{}…", "x".repeat(64)));
        assert_eq!(shown(""), "");
        // La coupe précède l'échappement : 64 caractères d'entrée, quel que soit le rendu.
        assert_eq!(shown(&"\n".repeat(65)), format!("{}…", r"\n".repeat(64)));
        assert!(!not_one_of("fond", "x\ny", &["A"]).message().contains('\n'));
    }

    #[test]
    fn shown_escapes_format_characters_and_keeps_letters() {
        // L4-09 (protocol-13) : les caractères de catégorie Cf (bidi, largeur nulle, BOM) sont
        // échappés, comme les contrôles.
        assert_eq!(shown("LEGIARTI0000320415\u{202e}71"), r"LEGIARTI0000320415\u{202e}71");
        for c in
            ['\u{200b}', '\u{200f}', '\u{202a}', '\u{2060}', '\u{2066}', '\u{2069}', '\u{feff}']
        {
            let expected = format!("a{}b", c.escape_unicode());
            assert_eq!(shown(&format!("a{c}b")), expected, "{c:?}");
        }
        // Jumeau : lettres accentuées, œ, € et emoji restent tels quels.
        assert_eq!(shown("éàçœŒ€ñ😀"), "éàçœŒ€ñ😀");
    }

    #[test]
    fn shown_escapes_exactly_the_invisible_set_of_the_domain() {
        // Dérive : `shown` et `is_invisible` du domaine partagent une seule définition. La table
        // reprend les 21 plages de la spécification 03 §7.3 (`SPEC_INVISIBLE` de `clean.rs`, privée
        // à ses tests : une table d'une autre caisse ne s'importe pas). Chaque point de code Unicode
        // est contrôlé : `is_invisible` vaut la table, et `shown` échappe exactement la table, les
        // contrôles et les séparateurs U+2028 et U+2029 (les lettres, symboles et emoji restent
        // tels quels). `\t`, `\n`, `\r` et `\` ont leur propre échappement, vérifié ailleurs.
        let ranges: [(u32, u32); 21] = [
            (0x0, 0x8),
            (0xb, 0xc),
            (0xe, 0x1f),
            (0x7f, 0x9f),
            (0xad, 0xad),
            (0x34f, 0x34f),
            (0x61c, 0x61c),
            (0x115f, 0x1160),
            (0x17b4, 0x17b5),
            (0x180b, 0x180f),
            (0x200b, 0x200f),
            (0x202a, 0x202e),
            (0x2060, 0x206f),
            (0x3164, 0x3164),
            (0xfe00, 0xfe0f),
            (0xfeff, 0xfeff),
            (0xffa0, 0xffa0),
            (0xfff0, 0xfff8),
            (0x1bca0, 0x1bca3),
            (0x1d173, 0x1d17a),
            (0xe0000, 0xe0fff),
        ];
        for code in 0..=0x0010_ffff_u32 {
            let Some(c) = char::from_u32(code) else { continue };
            if matches!(c, '\t' | '\n' | '\r' | '\\') {
                continue;
            }
            let in_spec = ranges.iter().any(|&(first, last)| (first..=last).contains(&code));
            assert_eq!(lf_domain::text::is_invisible(c), in_spec, "{c:?}");
            let escaped = shown(&c.to_string()) == c.escape_unicode().to_string();
            let expected = in_spec || c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
            assert_eq!(escaped, expected, "{c:?}");
            if !expected {
                assert_eq!(shown(&c.to_string()), c.to_string(), "{c:?}");
            }
        }
    }

    #[test]
    fn a_well_formed_date_out_of_range_says_so_and_a_malformed_one_does_not() {
        // L4-09 (protocol-6) : 2999-01-01 est une date valide, hors de 1500-01-01..2221-12-31.
        let range = "is outside the supported range (1500-01-01..2221-12-31).";
        for (input, arg) in [
            ("2999-01-01", None),
            ("2500-01-01", None),
            ("1000-01-01", None),
            ("0001-01-01", None),
            ("2222-01-01", Some("version_date")),
            ("1499-12-31", Some("date_a")),
        ] {
            let error = VersionDate::parse(input).unwrap_err();
            let name = arg.unwrap_or("date");
            assert_eq!(
                domain_arg(ToolName::FR_GET_ACT, arg, &error).message(),
                format!("{name}='{input}' {range}"),
            );
        }
        // Jumeau : date mal formée, impossible ou espacée gardent « not a valid date ».
        for input in
            ["2016-13-45", "2016-02-30", "07/10/2016", " 2016-10-07", "2016-1-07", "hier", ""]
        {
            let error = VersionDate::parse(input).unwrap_err();
            let message = domain_arg(ToolName::FR_GET_ACT, None, &error).message().to_owned();
            assert!(message.contains("is not a valid date (expected YYYY-MM-DD"), "{message}");
            assert!(!message.contains("supported range"), "{message}");
        }
        // Les bornes incluses restent acceptées.
        assert!(
            VersionDate::parse("1500-01-01").is_ok() && VersionDate::parse("2221-12-31").is_ok()
        );
        // Une date civile convertie hors plage (resolve) est dite hors plage, elle aussi.
        let civil = lf_domain::date::CivilDate::parse("2999-01-01").unwrap();
        let error = VersionDate::try_from(civil).unwrap_err();
        assert_eq!(domain_text(ToolName::FR_RESOLVE, &error), format!("date='2999-01-01' {range}"));
    }

    #[test]
    fn id_errors_follow_the_table_of_03_section_2_7() {
        let act = ToolName::FR_GET_ACT;
        // Mauvaise famille, avec l'outil à employer.
        let wrong_family = LegiTextId::parse("JURITEXT000051743650").unwrap_err();
        assert_eq!(
            domain_text(act, &wrong_family),
            "text_id='JURITEXT000051743650' must be a Legifrance LEGITEXT... identifier. \
             JURITEXT... identifies a court decision: use fr_get_decision."
        );
        let whole_text = ArticleId::parse("LEGITEXT000006070721").unwrap_err();
        assert_eq!(
            domain_text(ToolName::FR_GET_TEXT, &whole_text),
            "article_id='LEGITEXT000006070721' must be a Legifrance LEGIARTI... or KALIARTI... \
             identifier. LEGITEXT... identifies a whole text: use fr_get_act, then pick an \
             article_id from its table of contents."
        );
        // Le renvoi vers la table des matières ne vaut que pour `article_id`.
        assert_eq!(
            domain_text(ToolName::FR_GET_RELATED, &AnyId::parse("x").unwrap_err()),
            "id='x' must be a Legifrance identifier (8 letters followed by 12 digits)."
        );
        let deliberation = DecisionId::parse("CNILTEXT000053352643").unwrap_err();
        assert_eq!(
            domain_text(ToolName::FR_GET_DECISION, &deliberation),
            "decision_id='CNILTEXT000053352643' must start with one of ('JURITEXT', \
             'CONSTEXT', 'CETATEXT'). CNILTEXT... identifies a CNIL deliberation: use \
             fr_get_deliberation."
        );
        let convention = KaliTextId::parse("LEGITEXT000006070721").unwrap_err();
        assert_eq!(
            domain_text(ToolName::FR_GET_CONVENTION, &convention),
            "convention_id='LEGITEXT000006070721' must be a Legifrance KALITEXT... identifier. \
             LEGITEXT... identifies a whole text: use fr_get_act."
        );
        // Préfixe inconnu : pas de phrase d'aide.
        let unknown = KaliTextId::parse("KALICONT000005635096").unwrap_err();
        assert_eq!(
            domain_text(ToolName::FR_GET_CONVENTION, &unknown),
            "convention_id='KALICONT000005635096' must be a Legifrance KALITEXT... identifier."
        );
        // Journal officiel : lu par fr_get_act (ADR-0041).
        let jorf = LegiTextId::parse("JORFTEXT000033202746").unwrap_err();
        assert_eq!(
            domain_text(act, &jorf),
            "text_id='JORFTEXT000033202746' must be a Legifrance LEGITEXT... identifier. \
             JORFTEXT... identifies a Journal officiel text: use fr_get_act."
        );
        // NotFound sur un JORFTEXT oriente vers fond=JORF.
        assert_eq!(
            corpus_error(
                ToolName::FR_GET_ACT,
                "JORFTEXT000054341315",
                &CorpusError::NotFound { what: "/consult/jorf".into() }
            ),
            AppError::not_found(
                "No Journal officiel text found for JORFTEXT000054341315. Check the id, or \
                 search with fr_search fond=JORF."
            )
        );
    }

    #[test]
    fn id_errors_with_the_right_prefix_ask_for_twelve_digits() {
        let cases = [
            (
                ToolName::FR_GET_ACT,
                LegiTextId::parse("LEGITEXT0001").unwrap_err(),
                "text_id='LEGITEXT0001' must be LEGITEXT followed by exactly 12 digits (e.g. \
              LEGITEXT000006070721).",
            ),
            (
                ToolName::FR_GET_TEXT,
                ArticleId::parse("legiarti0001").unwrap_err(),
                "article_id='legiarti0001' must be LEGIARTI or KALIARTI followed by exactly 12 \
              digits (e.g. LEGIARTI000006419288).",
            ),
            (
                ToolName::FR_GET_DECISION,
                DecisionId::parse("CETATEXT12").unwrap_err(),
                "decision_id='CETATEXT12' must be JURITEXT, CONSTEXT or CETATEXT followed by exactly \
              12 digits (e.g. JURITEXT000037999394).",
            ),
            (
                ToolName::FR_GET_COMPANY_AGREEMENT,
                lf_domain::id::AccoTextId::parse("ACCOTEXT1").unwrap_err(),
                "agreement_id='ACCOTEXT1' must be ACCOTEXT followed by exactly 12 digits (e.g. \
              ACCOTEXT000037731479).",
            ),
        ];
        for (tool, error, expected) in cases {
            assert_eq!(domain_text(tool, &error), expected);
        }
    }

    #[test]
    fn long_prefix_lists_and_unknown_letters_are_rendered_without_help() {
        let foo = DocumentId::parse("FOOTEXT000000000001").unwrap_err();
        let message = domain_text(ToolName::FR_GET_RELATED, &foo);
        assert!(
            message.starts_with(
                "id='FOOTEXT000000000001' must start with one of ('LEGITEXT', 'LEGIARTI', "
            ),
            "{message}"
        );
        assert!(message.ends_with("')."), "{message}");
        // Une liste de deux préfixes sans exemple connu : l'exemple est fabriqué à partir du premier.
        let scta = lf_domain::id::SectionId::parse("LEGISCTA1").unwrap_err();
        assert_eq!(
            domain_text(ToolName::FR_GET_ACT, &scta),
            "text_id='LEGISCTA1' must be LEGISCTA or KALISCTA followed by exactly 12 digits (e.g. \
             LEGISCTA000000000001)."
        );
    }

    #[test]
    fn bad_suffix_cites_the_whole_identifier() {
        let error = LegiTextId::parse("LEGITEXT000033205014_31-02-2023").unwrap_err();
        assert_eq!(
            domain_text(ToolName::FR_GET_ACT, &error),
            "text_id='LEGITEXT000033205014_31-02-2023': invalid version suffix (expected \
             _DD-MM-YYYY, e.g. _08-09-2023)."
        );
    }

    #[test]
    fn argument_names_follow_the_tool_or_the_caller() {
        let date = VersionDate::parse("2016-13-45").unwrap_err();
        assert_eq!(
            domain_text(ToolName::FR_GET_ACT, &date),
            "date='2016-13-45' is not a valid date (expected YYYY-MM-DD, e.g. 2026-10-15)."
        );
        let named = domain_arg(ToolName::FR_SEARCH, Some("date_from"), &date);
        assert_eq!(
            named.message(),
            "date_from='2016-13-45' is not a valid date (expected YYYY-MM-DD, e.g. 2026-10-15)."
        );
        let ecli = Ecli::parse("x").unwrap_err();
        assert_eq!(
            domain_text(ToolName::FR_RESOLVE, &ecli),
            "ecli='x' is not a valid ECLI (expected ECLI:FR:<court>:<year>:<ordinal>)."
        );
        assert_eq!(
            domain_arg(ToolName::FR_RESOLVE, Some("citation"), &ecli).message(),
            "citation='x' is not a valid ECLI (expected ECLI:FR:<court>:<year>:<ordinal>)."
        );
        // Pour un identifiant, l'argument de l'appelant remplace celui de l'outil.
        let id = LegiTextId::parse("LEGITEXT0001").unwrap_err();
        assert!(
            domain_arg(ToolName::FR_DIFF_ARTICLE, Some("id"), &id).message().starts_with("id='")
        );
        assert!(domain(ToolName::FR_DIFF_ARTICLE, &id).message().starts_with("article_id='"));
    }

    #[test]
    fn id_field_names_the_identifier_argument_of_each_tool() {
        let rows = [
            (ToolName::FR_GET_ACT, "text_id"),
            (ToolName::FR_GET_TEXT, "article_id"),
            (ToolName::FR_GET_DECISION, "decision_id"),
            (ToolName::FR_GET_DELIBERATION, "deliberation_id"),
            (ToolName::FR_GET_CONVENTION, "convention_id"),
            (ToolName::FR_GET_COMPANY_AGREEMENT, "agreement_id"),
            (ToolName::FR_GET_RELATED, "id"),
            (ToolName::FR_DIFF_ARTICLE, "article_id"),
            (ToolName::RESOURCE_ARTICLE, "article_id"),
            (ToolName::RESOURCE_CODE_ARTICLE, "article_id"),
            (ToolName::RESOURCE_DECISION, "decision_id"),
            (ToolName::RESOURCE_ACT, "text_id"),
            (ToolName::FR_SEARCH, "id"),
            (ToolName::FR_COVERAGE, "id"),
            (ToolName::RESOURCE_COVERAGE, "id"),
        ];
        for (tool, field) in rows {
            assert_eq!((tool.as_str(), id_field(tool)), (tool.as_str(), field));
        }
    }

    #[test]
    fn input_family_domain_errors_have_the_texts_of_05_section_7_3() {
        let tool = ToolName::FR_SEARCH;
        let from = VersionDate::parse("2026-01-01").unwrap();
        let to = VersionDate::parse("2025-01-01").unwrap();
        let rows = [
            (
                Fond::parse("XYZ").unwrap_err(),
                "fond='XYZ' must be one of ['ACCO', 'CETAT', 'CNIL', 'CODE', 'CONSTIT', 'JORF', \
                 'JURI', 'KALI', 'LODA'].",
            ),
            (DomainError::EmptyQuery, "query is required."),
            (
                DomainError::UnbalancedQuotes,
                "query has an unbalanced double quote (\"): close it or remove it.",
            ),
            (
                DomainError::QueryTooLong { len: 612, max: 450 },
                "query is too long (612 characters, max 450); shorten it.",
            ),
            (
                DomainError::OutOfRange { field: "page_size", value: 0, min: 1, max: 100 },
                "page_size=0 out of range (1..100).",
            ),
            (
                DomainError::InvertedDateRange { from, to },
                "date_from=2026-01-01 is after date_to=2025-01-01.",
            ),
            (
                DomainError::VersionDateNotApplicable { fond: Fond::Juri },
                "version_date only applies to fond LODA or CODE; remove it, or use \
                 date_from/date_to.",
            ),
            (
                DomainError::DateFilterNotApplicable { fond: Fond::Code },
                "date_from/date_to are not supported for fond=CODE; use version_date.",
            ),
            (
                DomainError::DateFilterNotApplicable { fond: Fond::Juri },
                "date_from/date_to are not supported for fond=JURI.",
            ),
            (
                DomainError::InForceOnlyNotApplicable { fond: Fond::Loda },
                "in_force_only only applies to fond KALI, not LODA; set fond=KALI or remove it.",
            ),
            (
                DomainError::PageBeyondReach { page: 200, page_size: 100, max: 10_000 },
                "page=200 with page_size=100 goes beyond the 10000 reachable results; narrow the \
                 query with match or date_from/date_to.",
            ),
            (
                DomainError::OffsetPastEnd { offset: 20_000, text_length: 14_332 },
                "offset=20000 is at or past the end of the text (text_length=14332); restart \
                 from offset=0 or omit offset.",
            ),
            (
                DomainError::FocusTooLong { len: 501, max: 500 },
                "focus is 501 characters long (max 500); shorten it.",
            ),
            (
                DomainError::FocusWithoutTerms,
                "focus contains no searchable word (only stop words or punctuation); give a few \
                 meaningful words or omit focus.",
            ),
            (
                DomainError::TocOffsetPastEnd { offset: 300, total: 88 },
                "toc_offset=300 is past the end of the table of contents (toc_total=88); \
                 restart from toc_offset=0.",
            ),
            (
                DomainError::NumberKindNotApplicable { fond: Fond::Cnil, kind: "ecli" },
                "ecli is not a number kind of fond CNIL.",
            ),
            (
                DomainError::DeadlineOutOfRange {
                    field: "start_date",
                    min_year: 1900,
                    max_year: 2199,
                },
                "start_date is outside the supported calendar range (1900-01-01..2199-12-31).",
            ),
            (
                DomainError::DeadlineUnitNotApplicable {
                    mode: lf_domain::deadline::DeadlineMode::WorkingDays6,
                    unit: lf_domain::deadline::DeadlineUnit::Months,
                },
                "unit='months' is not supported for mode='working_days_6' (expected days).",
            ),
            (DomainError::FiscalYearEndExtensionNotApplicable, FISCAL_YEAR_END_EXTENSION_MESSAGE),
        ];
        for (error, expected) in rows {
            assert_eq!(domain_text(tool, &error), expected);
        }
    }

    #[test]
    fn upstream_family_domain_errors_are_decode_failures() {
        // `HitKindMismatch` ne se construit pas hors du domaine : on le provoque.
        let mismatch =
            SearchHit::new(Fond::Juri, DocumentId::parse("LEGITEXT000006070721").unwrap(), None)
                .unwrap_err();
        assert!(
            mismatch
                .to_string()
                .starts_with("hit identifier \"LEGITEXT000006070721\" does not belong")
        );
        for error in [
            mismatch,
            DomainError::TocTooDeep { max: 64 },
            DomainError::TextTooLarge { chars: 16_000_001 },
            DomainError::EmptyCoverageGaps,
        ] {
            let app = domain(ToolName::FR_GET_ACT, &error);
            assert_eq!(
                view(&app),
                (
                    Some(ErrorCode::UpstreamError),
                    Some(UpstreamCause::Decode),
                    "unexpected response from Legifrance; report it."
                ),
                "{error}"
            );
        }
    }
    // ---------------------------------------------------------------------------------------
    // BOFiP (jalon MB) : erreurs du port de doctrine et erreurs du domaine propres au BOFiP.
    // ---------------------------------------------------------------------------------------

    const BOI: &str = "BOI-ENR-DMTG-10-50-20";

    /// Chaque variante du port de doctrine, avec le code, la cause et le message attendus pour
    /// `fr_get_bofip`.
    fn doctrine_rows() -> Vec<(DoctrineError, ErrorCode, Option<UpstreamCause>, String)> {
        let upstream = |status, retryable| DoctrineError::Upstream {
            status,
            retryable,
            detail: SENTINEL.to_owned(),
        };
        vec![
            (
                DoctrineError::Disabled,
                ErrorCode::ConfigError,
                None,
                "the BOFiP source is turned off (LF_BOFIP is off or invalid, or the server runs \
                 offline with LF_DILA_DIR): fr_search_bofip and fr_get_bofip are unavailable. The \
                 operator can turn it on with LF_BOFIP=on; search words are then sent to the \
                 DGFiP open data portal."
                    .to_owned(),
            ),
            (
                DoctrineError::NotFound,
                ErrorCode::NotFound,
                None,
                format!(
                    "No BOFiP publication found for {BOI}. Check the id, or search with \
                     fr_search_bofip."
                ),
            ),
            (
                DoctrineError::RateLimited { retry_after: Some(Duration::from_millis(1_500)) },
                ErrorCode::RateLimited,
                None,
                "BOFiP portal quota reached; retry in 2 s.".to_owned(),
            ),
            (
                DoctrineError::RateLimited { retry_after: Some(Duration::ZERO) },
                ErrorCode::RateLimited,
                None,
                "BOFiP portal quota reached; retry later.".to_owned(),
            ),
            (
                DoctrineError::RateLimited { retry_after: None },
                ErrorCode::RateLimited,
                None,
                "BOFiP portal quota reached; retry later.".to_owned(),
            ),
            (
                DoctrineError::InvalidRequest {
                    status: 400,
                    code: PortalCode::parse("ODSQLSyntaxError"),
                },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(400)),
                "the BOFiP portal rejected the request (HTTP 400, ODSQLSyntaxError); report it."
                    .to_owned(),
            ),
            (
                DoctrineError::InvalidRequest { status: 400, code: None },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(400)),
                "the BOFiP portal rejected the request (HTTP 400); report it.".to_owned(),
            ),
            (
                upstream(Some(503), true),
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(503)),
                "BOFiP portal HTTP 503 (service unavailable); retry once, then report it."
                    .to_owned(),
            ),
            (
                upstream(Some(404), false),
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(404)),
                "BOFiP portal HTTP 404; report it.".to_owned(),
            ),
            (
                upstream(None, true),
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Network),
                "could not reach the BOFiP portal (connection failed); retry once, then report it."
                    .to_owned(),
            ),
            (
                DoctrineError::Timeout,
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Timeout),
                "the BOFiP portal did not answer in time; retry once, then report it.".to_owned(),
            ),
            (
                DoctrineError::Decode { detail: SENTINEL.to_owned() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                "unexpected response from the BOFiP portal; report it.".to_owned(),
            ),
            (
                DoctrineError::TooLarge { detail: SENTINEL.to_owned() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                "the BOFiP portal answer is too large; report it.".to_owned(),
            ),
        ]
    }

    /// Les deux outils du BOFiP rendent les six codes de 02 §9, et eux seuls : quatre viennent du
    /// port de doctrine, `invalid_arg` de la validation du domaine, `audit_error` du journal.
    #[test]
    fn doctrine_errors_map_to_the_six_codes() {
        let mut codes = Vec::new();
        for (error, code, cause, message) in doctrine_rows() {
            let app = doctrine_error(ToolName::FR_GET_BOFIP, BOI, &error);
            assert_eq!(view(&app), (Some(code), cause, message.as_str()));
            codes.push(code);
        }
        let invalid = domain(ToolName::FR_GET_BOFIP, &BoiId::parse("?").unwrap_err());
        codes.extend(invalid.code());
        let failure = AuditError { kind: AuditErrorKind::Io, detail: String::new() };
        codes.extend(audit(&failure, None).code());
        codes.sort_by_key(|code| code.as_str());
        codes.dedup();
        let mut all = ErrorCode::ALL;
        all.sort_by_key(|code| code.as_str());
        assert_eq!(codes, all);
    }

    /// Aucun message du BOFiP ne nomme PISTE ni Légifrance, ne recopie un `detail` du port, ni ne
    /// change selon l'outil, hors le `not_found` de `fr_get_bofip`.
    #[test]
    fn doctrine_messages_name_the_portal_and_never_echo_a_detail() {
        for (error, _, _, message) in doctrine_rows() {
            for tool in [ToolName::FR_SEARCH_BOFIP, ToolName::FR_GET_BOFIP] {
                let app = doctrine_error(tool, BOI, &error);
                let text = app.message();
                assert!(text.contains("BOFiP"), "{text}");
                for word in
                    ["PISTE", "Legifrance", "Légifrance", "example.invalid", "client_secret"]
                {
                    assert!(!text.contains(word), "{text}");
                }
                assert!(text.chars().count() <= 300, "{text}");
            }
            if error != DoctrineError::NotFound {
                assert_eq!(
                    doctrine_error(ToolName::FR_SEARCH_BOFIP, "", &error).message(),
                    message
                );
            }
        }
    }

    #[test]
    fn a_search_never_receives_a_doctrine_not_found_and_falls_back_to_decode() {
        for tool in [ToolName::FR_SEARCH_BOFIP, ToolName::FR_SEARCH, ToolName::FR_COVERAGE] {
            assert_eq!(
                doctrine_error(tool, "", &DoctrineError::NotFound),
                expected_upstream(
                    UpstreamCause::Decode,
                    "unexpected response from the BOFiP portal; report it."
                )
            );
        }
    }

    #[test]
    fn doctrine_rate_limit_keeps_the_announced_delay() {
        let delay = Some(Duration::from_secs(900));
        assert_eq!(
            doctrine_error(
                ToolName::FR_SEARCH_BOFIP,
                "",
                &DoctrineError::RateLimited { retry_after: delay }
            ),
            AppError::RateLimited {
                message: "BOFiP portal quota reached; retry in 900 s.".to_owned(),
                retry_after: delay,
            }
        );
    }

    #[test]
    fn a_wrong_publication_id_names_the_numbers_that_exist() {
        let id = BoiId::parse(BOI).unwrap();
        let number = |value| PublicationId::new(value).unwrap();
        assert_eq!(
            doctrine_publication_not_found(&id, number(9), &[number(3350)]),
            AppError::not_found(format!(
                "No BOFiP publication 9 for {BOI}: publication_id must be 3350."
            ))
        );
        assert_eq!(
            doctrine_publication_not_found(&id, number(9), &[number(3350), number(12_001)]),
            AppError::not_found(format!(
                "No BOFiP publication 9 for {BOI}: publication_id must be 3350 or 12001."
            ))
        );
    }

    #[test]
    fn bofip_input_errors_have_their_own_texts() {
        use lf_domain::doctrine::{DoctrineTerms, Serie};
        let rows = [
            (
                ToolName::FR_GET_BOFIP,
                BoiId::parse("LEGIARTI 000006419288").unwrap_err(),
                "id='LEGIARTI 000006419288' is not a BOFiP identifier (letters, digits and \
                 hyphens, e.g. BOI-ENR-DMTG-10-50-20); find one with fr_search_bofip.",
            ),
            (
                ToolName::FR_SEARCH_BOFIP,
                Serie::parse("EN R\n").unwrap_err(),
                "serie='EN R\\n' is not a BOFiP serie code (1 to 16 letters or digits, e.g. ENR, \
                 IR, RFPI); omit it to search every serie.",
            ),
            (
                ToolName::FR_SEARCH_BOFIP,
                DoctrineTerms::parse("« … »").unwrap_err(),
                "query contains no searchable word (only punctuation or symbols); give a few \
                 plain words.",
            ),
            (
                ToolName::FR_SEARCH_BOFIP,
                DomainError::PageBeyondReach { page: 101, page_size: 100, max: 10_000 },
                "page=101 with page_size=100 goes beyond the 10000 reachable results; narrow the \
                 query with more words or with serie.",
            ),
            (
                ToolName::FR_SEARCH_BOFIP,
                PublicationId::new(0).unwrap_err(),
                "publication_id=0 out of range (1..9999999).",
            ),
        ];
        for (tool, error, text) in rows {
            assert_eq!(domain(tool, &error), invalid(text), "{error}");
        }
        // `domain_arg` nomme l'argument de l'identifiant quand l'appelant le donne.
        assert_eq!(
            domain_arg(
                ToolName::FR_GET_BOFIP,
                Some("id"),
                &lf_domain::guidance::SheetId::parse("R42\n").unwrap_err()
            ),
            invalid(
                "id='R42\\n' is not a Service-Public id (F for a sheet or N for a folder, then 1 \
                 to 7 digits, e.g. F1437); find one with fr_search_service_public."
            )
        );
        assert_eq!(
            domain_arg(ToolName::FR_GET_BOFIP, Some("boi"), &BoiId::parse("").unwrap_err()),
            invalid(
                "boi='' is not a BOFiP identifier (letters, digits and hyphens, e.g. \
                 BOI-ENR-DMTG-10-50-20); find one with fr_search_bofip."
            )
        );
    }

    /// Les autres recherches gardent leur consigne : seule celle du BOFiP parle de `serie`.
    #[test]
    fn page_beyond_reach_hint_depends_on_the_search_engine() {
        let error = DomainError::PageBeyondReach { page: 200, page_size: 100, max: 10_000 };
        for tool in [ToolName::FR_SEARCH, ToolName::FR_SEARCH_ALL, ToolName::FR_GET_BOFIP] {
            assert_eq!(
                domain(tool, &error),
                invalid(
                    "page=200 with page_size=100 goes beyond the 10000 reachable results; narrow \
                     the query with match or date_from/date_to."
                )
            );
        }
        assert_eq!(
            domain(ToolName::FR_SEARCH_JUDILIBRE, &error),
            invalid(
                "page=200 with page_size=100 goes beyond the 10000 reachable results; narrow the \
                 query with match, courts, part or date_from/date_to."
            )
        );
    }

    #[test]
    fn an_invalid_judilibre_id_names_the_argument_and_the_search_tool() {
        let error = lf_domain::judilibre::JudilibreId::parse("JURITEXT000045653019\n").unwrap_err();
        assert_eq!(
            domain(ToolName::FR_GET_JUDILIBRE, &error),
            invalid(
                "id='JURITEXT000045653019\\n' is not a Judilibre id (24 hexadecimal characters, \
                 e.g. 5fca624b7eeb384a40cafb85); find one with fr_search_judilibre."
            )
        );
    }

    #[test]
    fn an_invalid_cited_article_escapes_and_gives_examples() {
        let error = lf_domain::guidance::ArticleQuery::parse("art. 9\n").unwrap_err();
        assert_eq!(
            domain(ToolName::FR_SEARCH_SERVICE_PUBLIC, &error),
            invalid(
                "cited_article='art. 9\\n' must name one code article from a known French code \
                 (for example \"Code civil, art. 1240\" or \"Code du travail, art. L1234-1\")."
            )
        );
    }

    /// Les neuf variantes du port de Service-Public, avec le code, la cause et le message
    /// attendus pour une lecture de F37096 sous Particuliers.
    fn guidance_rows() -> Vec<(GuidanceError, ErrorCode, Option<UpstreamCause>, String)> {
        let id = SheetId::parse("F37096").unwrap();
        let url = lf_domain::guidance::ServicePublicUrl::read(None, Audience::Particuliers, &id);
        vec![
            (
                GuidanceError::Disabled,
                ErrorCode::ConfigError,
                None,
                GUIDANCE_DISABLED_MESSAGE.to_owned(),
            ),
            (
                GuidanceError::NotFound,
                ErrorCode::NotFound,
                None,
                "No Service-Public sheet or folder F37096 for particuliers. Try audience \
                 entreprendre, or search with fr_search_service_public."
                    .to_owned(),
            ),
            (
                GuidanceError::RateLimited { retry_after: Some(Duration::from_millis(1_500)) },
                ErrorCode::RateLimited,
                None,
                "Service-Public server quota reached; retry in 2 s.".to_owned(),
            ),
            (
                GuidanceError::Downloading,
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Deadline),
                "Service-Public archive is still downloading; retry in a minute.".to_owned(),
            ),
            (
                GuidanceError::EntryTooLarge { source_url: url },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                "this Service-Public page is too large to read here; read it at \
                 https://www.service-public.gouv.fr/particuliers/vosdroits/F37096."
                    .to_owned(),
            ),
            (
                GuidanceError::Upstream {
                    status: Some(503),
                    retryable: true,
                    detail: SENTINEL.to_owned(),
                },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(503)),
                format!(
                    "Service-Public server HTTP 503{}{}",
                    status_reason(503),
                    retry_suffix(true)
                ),
            ),
            (
                GuidanceError::Upstream {
                    status: None,
                    retryable: false,
                    detail: SENTINEL.to_owned(),
                },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Network),
                format!(
                    "could not reach the Service-Public server (connection failed){}",
                    retry_suffix(false)
                ),
            ),
            (
                GuidanceError::Timeout,
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Timeout),
                format!("the Service-Public server did not answer in time{}", retry_suffix(true)),
            ),
            (
                GuidanceError::Decode { detail: SENTINEL.to_owned() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                "the Service-Public archive could not be read; report it.".to_owned(),
            ),
            (
                GuidanceError::TooLarge { detail: SENTINEL.to_owned() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                "the Service-Public archive is too large to load (over 64 MiB); report it."
                    .to_owned(),
            ),
        ]
    }

    #[test]
    fn guidance_errors_map_to_their_codes_and_texts() {
        let id = SheetId::parse("F37096").unwrap();
        for (error, code, cause, message) in guidance_rows() {
            let app = guidance_error(Some((&id, Audience::Particuliers)), &error);
            assert_eq!(view(&app), (Some(code), cause, message.as_str()));
        }
    }

    /// Aucun message de Service-Public ne nomme PISTE ni Légifrance, ni ne recopie un `detail` du
    /// port ; tous nomment Service-Public.
    #[test]
    fn guidance_messages_name_service_public_and_never_echo_a_detail() {
        let id = SheetId::parse("F37096").unwrap();
        for (error, _, _, _) in guidance_rows() {
            for missing in [None, Some((&id, Audience::Entreprendre))] {
                let app = guidance_error(missing, &error);
                let text = app.message();
                assert!(text.contains("Service-Public"), "{text}");
                for word in
                    ["PISTE", "Legifrance", "Légifrance", "example.invalid", "client_secret"]
                {
                    assert!(!text.contains(word), "{text}");
                }
                assert!(text.chars().count() <= 400, "{text}");
            }
        }
    }

    #[test]
    fn a_missing_page_names_the_other_audience() {
        let id = SheetId::parse("F2408").unwrap();
        assert_eq!(
            guidance_not_found(&id, Audience::Entreprendre),
            AppError::not_found(
                "No Service-Public sheet or folder F2408 for entreprendre. Try audience \
                 particuliers, or search with fr_search_service_public."
            )
        );
    }

    #[test]
    fn a_search_never_receives_a_guidance_not_found_and_falls_back_to_decode() {
        assert_eq!(
            guidance_error(None, &GuidanceError::NotFound),
            expected_upstream(
                UpstreamCause::Decode,
                "the Service-Public archive could not be read; report it."
            )
        );
    }

    #[test]
    fn guidance_rate_limit_without_a_usable_delay_says_later() {
        for retry_after in [None, Some(Duration::ZERO)] {
            assert_eq!(
                guidance_error(None, &GuidanceError::RateLimited { retry_after }),
                AppError::RateLimited {
                    message: "Service-Public server quota reached; retry later.".to_owned(),
                    retry_after,
                }
            );
        }
    }

    /// Les variantes du port Judilibre, avec le code, la cause et le message attendus pour une
    /// lecture de 5fca624b7eeb384a40cafb85.
    fn case_law_rows() -> Vec<(CaseLawError, ErrorCode, Option<UpstreamCause>, String)> {
        let detail = || SENTINEL.to_owned();
        let mut rows = vec![
            (
                CaseLawError::Disabled,
                ErrorCode::ConfigError,
                None,
                JUDILIBRE_DISABLED_MESSAGE.to_owned(),
            ),
            (
                CaseLawError::NotSubscribed,
                ErrorCode::ConfigError,
                None,
                "Your PISTE application is not subscribed to the Judilibre API (free): accept its \
                 terms on piste.gouv.fr and tick it in your application."
                    .to_owned(),
            ),
            (
                CaseLawError::Auth { origin: AuthOrigin::Api, status: Some(403), detail: detail() },
                ErrorCode::ConfigError,
                None,
                JUDILIBRE_NOT_SUBSCRIBED_MESSAGE.to_owned(),
            ),
            (
                CaseLawError::NotFound,
                ErrorCode::NotFound,
                None,
                "No Judilibre decision 5fca624b7eeb384a40cafb85. Search with fr_search_judilibre."
                    .to_owned(),
            ),
        ];
        rows.extend(case_law_upstream_rows());
        rows
    }

    /// Suite de [`case_law_rows`] : quota, refus, pannes et réponses illisibles.
    fn case_law_upstream_rows() -> Vec<(CaseLawError, ErrorCode, Option<UpstreamCause>, String)> {
        let detail = || SENTINEL.to_owned();
        vec![
            (
                CaseLawError::RateLimited { retry_after: Some(Duration::from_millis(1_500)) },
                ErrorCode::RateLimited,
                None,
                "PISTE quota reached; retry in 2 s.".to_owned(),
            ),
            (
                CaseLawError::Rejected { status: Some(423) },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(423)),
                "Judilibre rejected the request (HTTP 423); report it.".to_owned(),
            ),
            (
                CaseLawError::Rejected { status: None },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                "the request was not sent to Judilibre; report it.".to_owned(),
            ),
            (
                CaseLawError::Upstream { status: Some(503), retryable: true, detail: detail() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(503)),
                "Judilibre/PISTE HTTP 503 (service unavailable); retry once, then report it."
                    .to_owned(),
            ),
            (
                CaseLawError::Upstream { status: None, retryable: false, detail: detail() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Network),
                "could not reach Judilibre/PISTE (connection failed); report it.".to_owned(),
            ),
            (
                CaseLawError::Timeout,
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Timeout),
                "Judilibre/PISTE did not answer in time; retry once, then report it.".to_owned(),
            ),
            (
                CaseLawError::Auth {
                    origin: AuthOrigin::Token,
                    status: Some(401),
                    detail: detail(),
                },
                ErrorCode::ConfigError,
                None,
                "PISTE rejected the credentials (HTTP 401): check LF_PISTE_CLIENT_ID, \
                 LF_PISTE_CLIENT_SECRET and LF_PISTE_ENV."
                    .to_owned(),
            ),
            (
                CaseLawError::Config { kind: ConfigKind::ApiEndpoint, detail: detail() },
                ErrorCode::ConfigError,
                None,
                "Judilibre endpoint not found: check LF_PISTE_BASE_URL.".to_owned(),
            ),
            (
                CaseLawError::Config { kind: ConfigKind::CredentialsMissing, detail: detail() },
                ErrorCode::ConfigError,
                None,
                "PISTE credentials missing: set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET \
                 (from your piste.gouv.fr application, section OAuth Credentials)."
                    .to_owned(),
            ),
            (
                CaseLawError::Decode { detail: detail() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                "unexpected response from Judilibre; report it.".to_owned(),
            ),
            (
                CaseLawError::TooLarge { detail: detail() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                "the Judilibre answer is too large; report it.".to_owned(),
            ),
        ]
    }

    #[test]
    fn case_law_errors_map_to_their_codes_and_texts() {
        let id = JudilibreId::parse("5fca624b7eeb384a40cafb85").unwrap();
        for (error, code, cause, message) in case_law_rows() {
            let app = case_law_error(Some(&id), &error);
            assert_eq!(view(&app), (Some(code), cause, message.as_str()), "{error:?}");
        }
    }

    /// Aucun message de Judilibre ne nomme Légifrance ni ne recopie un `detail` du port.
    #[test]
    fn case_law_messages_never_echo_a_detail_nor_name_legifrance() {
        let id = JudilibreId::parse("63c8eefddc5b777c90992fd8").unwrap();
        for (error, _, _, _) in case_law_rows() {
            for missing in [None, Some(&id)] {
                let app = case_law_error(missing, &error);
                let text = app.message();
                for word in
                    ["Legifrance", "Légifrance", "example.invalid", "client_secret", "Bearer"]
                {
                    assert!(!text.contains(word), "{text}");
                }
                assert!(text.chars().count() <= 400, "{text}");
            }
        }
    }

    #[test]
    fn a_search_never_receives_a_case_law_not_found_and_falls_back_to_decode() {
        assert_eq!(
            case_law_error(None, &CaseLawError::NotFound),
            expected_upstream(
                UpstreamCause::Decode,
                "unexpected response from Judilibre; report it."
            )
        );
    }

    #[test]
    fn eu_law_errors_and_domain_errors_map_without_leaking_details() {
        let id = EuDocId::parse("32016R0679").unwrap();
        let rows = [
            (
                EuLawError::Disabled,
                ErrorCode::ConfigError,
                None,
                EU_LAW_DISABLED_MESSAGE.to_owned(),
            ),
            (
                EuLawError::NotFound,
                ErrorCode::NotFound,
                None,
                "No European document found for CELEX:32016R0679. Check the id, try \
                 language=\"en\", or search with fr_search_eu."
                    .to_owned(),
            ),
            (
                EuLawError::RateLimited { retry_after: Some(Duration::from_millis(1_100)) },
                ErrorCode::RateLimited,
                None,
                "EU law source quota reached; retry in 2 s.".to_owned(),
            ),
            (
                EuLawError::RateLimited { retry_after: Some(Duration::ZERO) },
                ErrorCode::RateLimited,
                None,
                "EU law source quota reached; retry later.".to_owned(),
            ),
            (
                EuLawError::RateLimited { retry_after: None },
                ErrorCode::RateLimited,
                None,
                "EU law source quota reached; retry later.".to_owned(),
            ),
            (
                EuLawError::InvalidRequest { status: 400 },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(400)),
                "EU law source rejected the request (HTTP 400); report it.".to_owned(),
            ),
            (
                EuLawError::Upstream {
                    status: Some(503),
                    retryable: true,
                    detail: "secret".into(),
                },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Status(503)),
                "EU law source HTTP 503 (service unavailable); retry once, then report it."
                    .to_owned(),
            ),
            (
                EuLawError::Upstream { status: None, retryable: false, detail: "secret".into() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Network),
                "could not reach EU law sources (connection failed); report it.".to_owned(),
            ),
            (
                EuLawError::Timeout,
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Timeout),
                "EU law sources did not answer in time; retry once, then report it.".to_owned(),
            ),
            (
                EuLawError::Decode { detail: "secret".into() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                EU_LAW_DECODE_MESSAGE.to_owned(),
            ),
            (
                EuLawError::TooLarge { detail: "secret".into() },
                ErrorCode::UpstreamError,
                Some(UpstreamCause::Decode),
                EU_LAW_TOO_LARGE_MESSAGE.to_owned(),
            ),
        ];
        for (error, code, cause, message) in rows {
            let app = eu_law_error(Some(&id), &error);
            assert_eq!(view(&app), (Some(code), cause, message.as_str()), "{error:?}");
            assert!(!app.message().contains("secret"));
        }
        assert_eq!(
            eu_law_error(None, &EuLawError::NotFound),
            expected_upstream(UpstreamCause::Decode, EU_LAW_DECODE_MESSAGE)
        );
    }

    #[test]
    fn eu_domain_errors_map_clearly() {
        let bad_id = EuDocId::parse("BAD").unwrap_err();
        assert!(domain(ToolName::FR_GET_EU, &bad_id).message().contains("fr_search_eu"));
        let bad_src = lf_domain::eu::EuSourceFilter::parse("bad").unwrap_err();
        assert_eq!(
            domain(ToolName::FR_SEARCH_EU, &bad_src).message(),
            "source='bad' must be one of ['all', 'eurlex', 'cjue', 'cedh']."
        );
        let bad_lang = lf_domain::eu::EuLanguage::parse("de").unwrap_err();
        assert_eq!(
            domain(ToolName::FR_SEARCH_EU, &bad_lang).message(),
            "language='de' must be one of ['fr', 'en']."
        );
        let beyond = DomainError::PageBeyondReach { page: 11, page_size: 50, max: 500 };
        assert!(
            domain(ToolName::FR_SEARCH_EU, &beyond)
                .message()
                .contains("source or date_from/date_to")
        );
    }
}
