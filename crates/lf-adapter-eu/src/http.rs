//! Transport HTTP durci : `https` seul en production, zéro redirection suivie, corps plafonnés
//! après décompression (1 Mio recherche, 8 Mio lecture), erreurs sans URL ni corps (ADR-0043, G3).

use std::{fmt, time::Duration};

use lf_application::ports::{Clock, EuLawError};
use reqwest::{
    Client, Response, Url,
    header::{ACCEPT, ACCEPT_LANGUAGE, RETRY_AFTER},
    redirect,
};

use crate::{pace::Pace, time::Timer};

/// En-tête `Accept` pour CELLAR SPARQL JSON.
pub(crate) const ACCEPT_SPARQL_JSON: &str = "application/sparql-results+json";

/// En-tête `Accept` pour HUDOC JSON.
pub(crate) const ACCEPT_JSON: &str = "application/json";

/// En-tête `Accept` pour les documents XHTML/HTML CELLAR et HTML HUDOC.
pub(crate) const ACCEPT_HTML: &str = "application/xhtml+xml, text/html";

/// Plafond de recherche après décompression : 1 Mio.
pub(crate) const SEARCH_MAX_BYTES: u64 = 1024 * 1024;

/// Plafond de lecture XHTML/HTML après décompression : 8 Mio (RGPD 877 Kio, TVA consolidée 1,93 Mio).
pub(crate) const GET_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Plafond ignoré des corps de refus (jamais lu ni rendu).
const REFUSAL_MAX_BYTES: u64 = 64 * 1024;

/// Délai de connexion TCP/TLS.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Réponse HTTP brute, sans corps dans son `Debug`.
#[derive(PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) retry_after: Option<String>,
    pub(crate) body: Vec<u8>,
}

impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reply")
            .field("status", &self.status)
            .field("retry_after", &self.retry_after)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// Construit le client HTTP : `https_only(!plain_http)`, zéro redirection, zéro `Referer`, gzip.
pub(crate) fn build_client(
    user_agent: &str,
    request_timeout: Duration,
    plain_http: bool,
) -> Result<Client, EuLawError> {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(request_timeout)
        .user_agent(user_agent)
        .gzip(true)
        .redirect(redirect::Policy::none())
        .referer(false)
        .https_only(!plain_http)
        .build()
        .map_err(|_| EuLawError::Upstream {
            status: None,
            retryable: false,
            detail: "could not build the HTTP client".to_owned(),
        })
}

/// Un seul `GET` vers `url`, sans réessai ni redirection.
pub(crate) async fn send_once(
    client: &Client,
    url: Url,
    accept: &'static str,
    accept_language: Option<&'static str>,
    timeout: Duration,
    limit: u64,
) -> Result<Reply, EuLawError> {
    let mut req = client.get(url).header(ACCEPT, accept).timeout(timeout);
    if let Some(lang) = accept_language {
        req = req.header(ACCEPT_LANGUAGE, lang);
    }
    let response = req.send().await.map_err(classify)?;
    let status = response.status().as_u16();
    let retry_after =
        response.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let body = if status == 200 {
        read_body(response, limit).await?
    } else {
        read_body(response, REFUSAL_MAX_BYTES).await.unwrap_or_default()
    };
    Ok(Reply { status, retry_after, body })
}

/// Interprète le statut HTTP d'une réponse ; ouvre un repos sur 429 ; rejette toute redirection.
pub(crate) fn check_status<W: Clock, T: Timer>(
    host: &'static str,
    reply: Reply,
    pace: &Pace<W, T>,
) -> Result<Vec<u8>, EuLawError> {
    match reply.status {
        200 => Ok(reply.body),
        404 => Err(EuLawError::NotFound),
        429 => {
            let rest = pace.rest(parse_retry_after(reply.retry_after.as_deref()));
            Err(EuLawError::RateLimited { retry_after: Some(rest) })
        }
        400 | 422 => Err(EuLawError::InvalidRequest { status: reply.status }),
        500..=599 => Err(EuLawError::Upstream {
            status: Some(reply.status),
            retryable: true,
            detail: format!("HTTP {} on {host}", reply.status),
        }),
        status => Err(EuLawError::Upstream {
            status: Some(status),
            retryable: false,
            detail: format!("unexpected HTTP {status} on {host}"),
        }),
    }
}

/// Lit le corps décompressé en refusant de dépasser `limit` octets.
async fn read_body(mut response: Response, limit: u64) -> Result<Vec<u8>, EuLawError> {
    if response.content_length().is_some_and(|length| length > limit) {
        return Err(too_large(limit));
    }
    let mut body = Vec::new();
    let mut received: u64 = 0;
    while let Some(chunk) = response.chunk().await.map_err(classify)? {
        received = received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if received > limit {
            return Err(too_large(limit));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn too_large(limit: u64) -> EuLawError {
    EuLawError::TooLarge { detail: format!("response body over {limit} bytes") }
}

fn classify(error: reqwest::Error) -> EuLawError {
    let error = error.without_url();
    classify_parts(error.is_timeout(), error.is_connect(), error.is_body() || error.is_decode())
}

fn classify_parts(timeout: bool, connect: bool, body: bool) -> EuLawError {
    if timeout {
        return EuLawError::Timeout;
    }
    let kind = if connect {
        "connect"
    } else if body {
        "body"
    } else {
        "request"
    };
    EuLawError::Upstream {
        status: None,
        retryable: true,
        detail: format!("network error ({kind})"),
    }
}

/// Parse un en-tête `Retry-After` en secondes entières.
pub(crate) fn parse_retry_after(raw: Option<&str>) -> Option<Duration> {
    raw?.trim().parse::<u64>().ok().map(Duration::from_secs)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pretty_assertions::assert_eq;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path},
    };

    use super::*;
    use crate::{
        pace::DailyBudget,
        testing::{ClosedPort, MIDDAY, TestWall, gzip, raw_server},
        time::ManualTimer,
    };

    const AGENT: &str = "mcp-legifrance-tests/0";
    const LONG: Duration = Duration::from_secs(20);

    fn client() -> Client {
        build_client(AGENT, LONG, true).unwrap()
    }

    fn url(base: &str, tail: &str) -> Url {
        Url::parse(&format!("{base}{tail}")).unwrap()
    }

    #[tokio::test]
    async fn production_client_refuses_http_and_never_follows_redirects() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"ok".to_vec()))
            .mount(&server)
            .await;

        let prod = build_client(AGENT, LONG, false).unwrap();
        let err = send_once(&prod, url(&server.uri(), "/sparql"), ACCEPT_JSON, None, LONG, 100)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            EuLawError::Upstream {
                status: None,
                retryable: true,
                detail: "network error (request)".to_owned(),
            }
        );
        assert_eq!(server.received_requests().await.unwrap().len(), 0);

        let redir_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/go"))
            .respond_with(
                ResponseTemplate::new(303)
                    .insert_header("location", format!("{}/sparql", server.uri()).as_str()),
            )
            .mount(&redir_server)
            .await;
        let reply = send_once(
            &client(),
            url(&redir_server.uri(), "/go"),
            ACCEPT_HTML,
            Some("fra"),
            LONG,
            100,
        )
        .await
        .unwrap();
        assert_eq!(reply.status, 303);
        assert_eq!(server.received_requests().await.unwrap().len(), 0);

        // Réponse 429 avec en-tête Retry-After lu sur le fil.
        Mock::given(method("GET"))
            .and(path("/limited"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "60"))
            .mount(&redir_server)
            .await;
        let limited = send_once(
            &client(),
            url(&redir_server.uri(), "/limited"),
            ACCEPT_JSON,
            None,
            LONG,
            100,
        )
        .await
        .unwrap();
        assert_eq!((limited.status, limited.retry_after.as_deref()), (429, Some("60")));
    }

    #[tokio::test]
    async fn gzip_bomb_and_exact_size_caps_are_enforced_after_decompression() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/ok"))
            .and(header("accept-language", "fra"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'a'; 100]))
            .mount(&server)
            .await;
        assert_eq!(
            send_once(&client(), url(&server.uri(), "/ok"), ACCEPT_HTML, Some("fra"), LONG, 100)
                .await
                .unwrap()
                .body
                .len(),
            100
        );
        assert_eq!(
            send_once(&client(), url(&server.uri(), "/ok"), ACCEPT_HTML, Some("fra"), LONG, 99)
                .await,
            Err(EuLawError::TooLarge { detail: "response body over 99 bytes".to_owned() })
        );

        let bomb = gzip(&vec![0_u8; 2 * 1024 * 1024]);
        Mock::given(method("GET"))
            .and(path("/bomb"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-encoding", "gzip")
                    .set_body_bytes(bomb),
            )
            .mount(&server)
            .await;
        assert_eq!(
            send_once(
                &client(),
                url(&server.uri(), "/bomb"),
                ACCEPT_SPARQL_JSON,
                None,
                LONG,
                SEARCH_MAX_BYTES,
            )
            .await,
            Err(EuLawError::TooLarge {
                detail: format!("response body over {SEARCH_MAX_BYTES} bytes"),
            })
        );
    }

    #[tokio::test]
    async fn status_classification_errors_timeouts_and_debug_hide_bodies() {
        assert_eq!(
            (SEARCH_MAX_BYTES, GET_MAX_BYTES, REFUSAL_MAX_BYTES),
            (1_048_576, 8_388_608, 65_536)
        );
        let reply =
            Reply { status: 429, retry_after: Some("60".to_owned()), body: b"secret".to_vec() };
        let dbg = format!("{reply:?}");
        assert!(dbg.contains("Reply") && dbg.contains("429") && dbg.contains("body_len: 6"));
        assert!(!dbg.contains("secret"));
        assert!(build_client("bad\nagent", LONG, false).is_err());

        let pace = Pace::with_budget(
            Arc::new(DailyBudget::new(TestWall::at(MIDDAY))),
            ManualTimer::default(),
        );
        assert_eq!(
            check_status("cellar", Reply { status: 200, retry_after: None, body: vec![1] }, &pace),
            Ok(vec![1])
        );
        assert_eq!(
            check_status("cellar", Reply { status: 404, retry_after: None, body: vec![] }, &pace),
            Err(EuLawError::NotFound)
        );
        assert_eq!(
            check_status(
                "cellar",
                Reply { status: 429, retry_after: Some("60".into()), body: vec![] },
                &pace
            ),
            Err(EuLawError::RateLimited { retry_after: Some(Duration::from_secs(60)) })
        );
        assert_eq!(
            check_status("cellar", Reply { status: 400, retry_after: None, body: vec![] }, &pace),
            Err(EuLawError::InvalidRequest { status: 400 })
        );
        assert_eq!(
            check_status("cellar", Reply { status: 503, retry_after: None, body: vec![] }, &pace),
            Err(EuLawError::Upstream {
                status: Some(503),
                retryable: true,
                detail: "HTTP 503 on cellar".into()
            })
        );
        assert_eq!(
            check_status("cellar", Reply { status: 302, retry_after: None, body: vec![] }, &pace),
            Err(EuLawError::Upstream {
                status: Some(302),
                retryable: false,
                detail: "unexpected HTTP 302 on cellar".into()
            })
        );

        assert_eq!(parse_retry_after(Some("12")), Some(Duration::from_secs(12)));
        assert_eq!(parse_retry_after(Some("bad")), None);
        assert_eq!(parse_retry_after(None), None);
        assert_eq!(classify_parts(true, false, false), EuLawError::Timeout);
        assert_eq!(
            classify_parts(false, true, false),
            EuLawError::Upstream {
                status: None,
                retryable: true,
                detail: "network error (connect)".into()
            }
        );
        assert_eq!(
            classify_parts(false, false, true),
            EuLawError::Upstream {
                status: None,
                retryable: true,
                detail: "network error (body)".into()
            }
        );
    }

    #[tokio::test]
    async fn network_errors_and_timeouts_are_classified() {
        let closed = ClosedPort::new();
        assert_eq!(
            send_once(&client(), url(closed.uri(), "/x"), ACCEPT_JSON, None, LONG, 100).await,
            Err(EuLawError::Upstream {
                status: None,
                retryable: true,
                detail: "network error (connect)".into(),
            })
        );
        let cut = raw_server(b"HTTP/1.1 200 OK\r\ncontent-length: 500\r\n\r\n{\"a\"").await;
        assert_eq!(
            send_once(&client(), url(&cut, "/x"), ACCEPT_JSON, None, LONG, 1000).await,
            Err(EuLawError::Upstream {
                status: None,
                retryable: true,
                detail: "network error (body)".into(),
            })
        );
        let slow = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/slow"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(10)))
            .mount(&slow)
            .await;
        assert_eq!(
            send_once(
                &client(),
                url(&slow.uri(), "/slow"),
                ACCEPT_JSON,
                None,
                Duration::from_millis(100),
                100
            )
            .await,
            Err(EuLawError::Timeout)
        );
    }
}
