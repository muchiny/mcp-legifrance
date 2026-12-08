//! [`BofipDoctrine`] : le port `TaxDoctrine` servi par le portail ouvert de la DGFiP.
//!
//! Un appel suit toujours le même chemin : l'adresse est bâtie à partir de valeurs typées
//! (`query`), l'appel attend son tour (`pace`), un seul `GET` part (`http`), le statut est jugé
//! ici, et le corps d'une réponse 200 est contrôlé avant de devenir une valeur du domaine
//! (`mapping`). Aucun réessai, aucun cache.

use std::time::Duration;

use lf_application::{
    deadline::Deadline,
    ports::{Clock, DoctrineError, TaxDoctrine},
};
use lf_domain::{
    date::CivilDate,
    doctrine::{
        BofipUrl, BoiId, DoctrineDoc, DoctrinePage, DoctrineQuery, parse_version_list,
        select_version,
    },
};
use reqwest::{Client, Url};
use tokio::sync::OnceCell;

use crate::{
    http::{self, ACCEPT_HTML, ACCEPT_JSON, GET_MAX_BYTES, Reply, SEARCH_MAX_BYTES},
    mapping::{self, Anomalies, Decoded},
    pace::Pace,
    query,
    time::{Timer, TokioTimer},
};

/// La seule adresse du jeu `bofip-vigueur` que le client de production appelle. Aucune variable ne
/// la change (ADR-0028, décision 4).
pub const RECORDS_URL: &str =
    "https://data.economie.gouv.fr/api/explore/v2.1/catalog/datasets/bofip-vigueur/records";

/// Hôte du site officiel BOFiP, interrogé uniquement lorsqu'une version datée (`version_date`) est
/// demandée (ADR-0042, décision 1). Aucune variable ne le change.
pub const SITE_BASE_URL: &str = "https://bofip.impots.gouv.fr";

/// Réglages du client, posés par le binaire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BofipConfig {
    user_agent: String,
    request_timeout: Duration,
    tool_deadline: Duration,
}

impl BofipConfig {
    /// Réglages : `user_agent` (le même que le client PISTE), `request_timeout` (délai d'une
    /// requête, `LF_HTTP_TIMEOUT_S`) et `tool_deadline` (échéance d'un appel d'outil quand
    /// aucune n'est publiée, `LF_TOOL_DEADLINE_S`).
    pub fn new(user_agent: String, request_timeout: Duration, tool_deadline: Duration) -> Self {
        Self { user_agent, request_timeout, tool_deadline }
    }
}

/// Les quatre routes que le client sait appeler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    /// Recherche de publications sur `data.economie.gouv.fr`.
    Search,
    /// Lecture des publications d'un identifiant sur `data.economie.gouv.fr`.
    Get,
    /// Lecture du sélecteur de versions sur `bofip.impots.gouv.fr` (ADR-0042).
    HistoryIndex,
    /// Lecture d'une version historique sur `bofip.impots.gouv.fr` (ADR-0042).
    HistoryPage,
}

impl Route {
    /// Gabarit de la requête : la seule trace de l'adresse dans les journaux et les erreurs.
    const fn template(self) -> &'static str {
        match self {
            Self::Search => "records?search",
            Self::Get => "records?get",
            Self::HistoryIndex => "bofip?versions",
            Self::HistoryPage => "bofip?version",
        }
    }

    /// Taille maximale du corps d'une réponse 200, après décompression.
    const fn max_bytes(self) -> u64 {
        match self {
            Self::Search => SEARCH_MAX_BYTES,
            Self::Get | Self::HistoryIndex | Self::HistoryPage => GET_MAX_BYTES,
        }
    }

    /// En-tête `Accept` envoyé sur cette route.
    const fn accept(self) -> &'static str {
        match self {
            Self::Search | Self::Get => ACCEPT_JSON,
            Self::HistoryIndex | Self::HistoryPage => ACCEPT_HTML,
        }
    }
}

/// Client du jeu `bofip-vigueur` et des versions historiques sur `bofip.impots.gouv.fr`.
///
/// `new` ne fait aucune E/S : le client HTTP naît au premier appel. Les deux débits (`pace` pour
/// le portail, `site_pace` pour `bofip.impots.gouv.fr`) sont portés par l'instance et partagent
/// leur budget journalier : une instance par processus.
pub struct BofipDoctrine<W: Clock, T: Timer = TokioTimer> {
    config: BofipConfig,
    /// Adresse des enregistrements : [`RECORDS_URL`], sauf pour une base de test.
    base: String,
    /// Origine du site BOFiP : [`SITE_BASE_URL`], sauf pour une base de test.
    site_base: String,
    /// Vrai pour une base de test seulement : le client admet alors `http`.
    plain_http: bool,
    client: OnceCell<Client>,
    pace: Pace<W, T>,
    site_pace: Pace<W, T>,
}

impl<W: Clock> BofipDoctrine<W> {
    /// Client de production : [`RECORDS_URL`] et [`SITE_BASE_URL`], `https` seul. `clock` donne le
    /// jour UTC du budget de requêtes.
    pub fn new(config: BofipConfig, clock: W) -> Self {
        Self::with_parts(
            RECORDS_URL.to_owned(),
            SITE_BASE_URL.to_owned(),
            false,
            config,
            clock,
            TokioTimer::start(),
        )
    }
}

impl<W: Clock, T: Timer + Clone> BofipDoctrine<W, T> {
    /// Assemble le client.
    fn with_parts(
        base: String,
        site_base: String,
        plain_http: bool,
        config: BofipConfig,
        clock: W,
        timer: T,
    ) -> Self {
        let pace = Pace::new(clock, timer.clone());
        let site_pace = Pace::for_site(pace.budget(), timer);
        Self { config, base, site_base, plain_http, client: OnceCell::new(), pace, site_pace }
    }

    /// Client d'une base de test, en `http` : la seule façon de viser un autre hôte, compilée
    /// pour les tests de ce crate seulement (ADR-0029, décision 6).
    #[cfg(test)]
    pub(crate) fn for_test(base: &str, config: BofipConfig, clock: W, timer: T) -> Self {
        Self::for_test_with_site(base, SITE_BASE_URL, config, clock, timer)
    }

    /// Client de test avec deux faux serveurs distincts : portail open data et site BOFiP.
    #[cfg(test)]
    pub(crate) fn for_test_with_site(
        base: &str,
        site_base: &str,
        config: BofipConfig,
        clock: W,
        timer: T,
    ) -> Self {
        Self::with_parts(base.to_owned(), site_base.to_owned(), true, config, clock, timer)
    }

    /// Un appel au portail open data : attend son tour, envoie un seul `GET`, juge le statut,
    /// décode.
    async fn call<R>(
        &self,
        url: Url,
        route: Route,
        decode: impl FnOnce(&[u8]) -> Result<Decoded<R>, DoctrineError>,
    ) -> Result<R, DoctrineError> {
        let timer = self.pace.timer();
        let asked = timer.now();
        let budget = Deadline::current_or(self.config.tool_deadline);
        // Gardé jusqu'à la fin du décodage : deux lectures en vol au plus.
        let _permit = self.pace.acquire(budget).await?;
        let left = budget.saturating_sub(timer.now().saturating_sub(asked));
        let client = self.client().await?;
        let timeout = self.config.request_timeout.min(left);
        let reply =
            http::send_once(client, url, route.accept(), timeout, route.max_bytes()).await?;
        tracing::debug!(
            route = route.template(),
            status = reply.status,
            bytes = reply.body.len(),
            "BOFiP portal answered"
        );
        self.settle(route, &reply, decode)
    }

    /// Un appel HTML vers `bofip.impots.gouv.fr` : débit conservateur dédié (1 req/s, 1 en vol),
    /// `Accept: text/html`, plafond 4 Mio, aucune redirection, UTF-8 contrôlé.
    async fn call_site(&self, url: &BofipUrl, route: Route) -> Result<String, DoctrineError> {
        let target = site_url(&self.site_base, url)?;
        let timer = self.site_pace.timer();
        let asked = timer.now();
        let budget = Deadline::current_or(self.config.tool_deadline);
        // Gardé jusqu'à la fin de la lecture : une seule requête en vol vers bofip.impots.gouv.fr.
        let _permit = self.site_pace.acquire(budget).await?;
        let left = budget.saturating_sub(timer.now().saturating_sub(asked));
        let client = self.client().await?;
        let timeout = self.config.request_timeout.min(left);
        let reply =
            http::send_once(client, target, route.accept(), timeout, route.max_bytes()).await?;
        tracing::debug!(
            route = route.template(),
            status = reply.status,
            bytes = reply.body.len(),
            "BOFiP site answered"
        );
        self.settle_site(route, &reply)
    }

    /// Juge une réponse HTML de `bofip.impots.gouv.fr` : 200 UTF-8, 404 en `NotFound`, 429 en
    /// repos dédié, autre statut en erreur amont (seul 5xx réessayable par l'appelant).
    fn settle_site(&self, route: Route, reply: &Reply) -> Result<String, DoctrineError> {
        match reply.status {
            200 => std::str::from_utf8(&reply.body).map(str::to_owned).map_err(|_| {
                DoctrineError::Decode {
                    detail: format!("{} response is not valid UTF-8", route.template()),
                }
            }),
            404 => Err(DoctrineError::NotFound),
            429 => {
                let rest = self.site_pace.rest(http::retry_after(reply.retry_after.as_deref()));
                Err(DoctrineError::RateLimited { retry_after: Some(rest) })
            }
            status => Err(DoctrineError::Upstream {
                status: Some(status),
                retryable: (500..=599).contains(&status),
                detail: format!("HTTP {status} on {}", route.template()),
            }),
        }
    }

    /// Le client HTTP, construit au premier appel. Un échec n'est pas mémorisé.
    async fn client(&self) -> Result<&Client, DoctrineError> {
        self.client
            .get_or_try_init(|| async {
                http::build_client(
                    &self.config.user_agent,
                    self.config.request_timeout,
                    self.plain_http,
                )
            })
            .await
    }

    /// Juge une réponse : seul un statut 200 est décodé. Un refus 429 ouvre le repos de la
    /// source ; aucun statut n'est réessayé.
    fn settle<R>(
        &self,
        route: Route,
        reply: &Reply,
        decode: impl FnOnce(&[u8]) -> Result<Decoded<R>, DoctrineError>,
    ) -> Result<R, DoctrineError> {
        match reply.status {
            200 => {
                let decoded = decode(&reply.body)?;
                report(route, decoded.anomalies);
                Ok(decoded.value)
            }
            400 => Err(DoctrineError::InvalidRequest {
                status: 400,
                code: http::refusal_code(&reply.body),
            }),
            429 => {
                let rest = self.pace.rest(http::retry_after(reply.retry_after.as_deref()));
                Err(DoctrineError::RateLimited { retry_after: Some(rest) })
            }
            status => Err(DoctrineError::Upstream {
                status: Some(status),
                retryable: (500..=599).contains(&status),
                detail: format!("HTTP {status} on {}", route.template()),
            }),
        }
    }
}

/// Reconstruit l'URL sur `site_base` à partir d'un [`BofipUrl`] déjà validé par le domaine.
/// En production, `site_base == SITE_BASE_URL` laisse l'adresse inchangée.
fn site_url(site_base: &str, url: &BofipUrl) -> Result<Url, DoctrineError> {
    let raw = url.as_str().replacen(SITE_BASE_URL, site_base, 1);
    Url::parse(&raw).map_err(|_| DoctrineError::Upstream {
        status: None,
        retryable: false,
        detail: "the BOFiP site address is not a URL".to_owned(),
    })
}

/// Signale aux journaux ce qu'une réponse acceptée avait d'inattendu : des compteurs, jamais des
/// valeurs.
fn report(route: Route, anomalies: Anomalies) {
    if !anomalies.is_empty() {
        tracing::warn!(
            route = route.template(),
            unknown_entities = anomalies.unknown_entities,
            dropped_fields = anomalies.dropped_fields,
            html_fallbacks = anomalies.html_fallbacks,
            "BOFiP answer accepted with anomalies"
        );
    }
}

impl<W: Clock, T: Timer + Clone> TaxDoctrine for BofipDoctrine<W, T> {
    async fn search(&self, query: &DoctrineQuery) -> Result<DoctrinePage, DoctrineError> {
        let url = query::search_url(&self.base, query)?;
        let limit = query.page_size().get();
        self.call(url, Route::Search, |body| mapping::page(body, limit, query.kind())).await
    }

    async fn get(&self, id: &BoiId) -> Result<Vec<DoctrineDoc>, DoctrineError> {
        let url = query::get_url(&self.base, id)?;
        self.call(url, Route::Get, |body| mapping::docs(body, id)).await
    }

    async fn get_version(
        &self,
        current: &DoctrineDoc,
        version_date: CivilDate,
    ) -> Result<DoctrineDoc, DoctrineError> {
        let current_url = current.source_url.as_ref().ok_or_else(|| DoctrineError::Decode {
            detail: "current publication has no permalink for history".to_owned(),
        })?;
        let index_html = self.call_site(current_url, Route::HistoryIndex).await?;
        let versions = parse_version_list(&index_html, current.publication_id);
        if versions.is_empty() {
            return Err(DoctrineError::Decode {
                detail: "BOFiP history page has no version list".to_owned(),
            });
        }
        let selected =
            select_version(&versions, version_date).cloned().ok_or(DoctrineError::NotFound)?;
        if selected.valid_to.is_none() && current.valid_from == Some(selected.valid_from) {
            let mut doc = current.clone();
            doc.valid_to = None;
            doc.versions = versions;
            return Ok(doc);
        }
        let page_html = self.call_site(&selected.source_url, Route::HistoryPage).await?;
        mapping::historical_doc(&page_html, current, selected, versions)
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use lf_application::ports::PortalCode;
    use lf_domain::{
        doctrine::{DoctrineTerms, KindFilter, Serie},
        search::PageSize,
    };
    use pretty_assertions::assert_eq;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    use super::*;
    use crate::{
        pace::DAILY_BUDGET,
        query::{GET_SELECT, SEARCH_SELECT},
        testing::{
            ClosedPort, MIDDAY, TestWall, fixture, gzip, journal, raw_server, start_journal,
        },
        time::ManualTimer,
    };

    const AGENT: &str = "mcp-legifrance-tests/0";
    const ID: &str = "BOI-ENR-DMTG-10-50-20";
    /// Mot que rien, hors de la requête, ne doit jamais porter.
    const SENTINEL: &str = "zzsentinellezz";

    type TestDoctrine = BofipDoctrine<TestWall, ManualTimer>;

    const fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn config() -> BofipConfig {
        BofipConfig::new(AGENT.to_owned(), s(20), s(60))
    }

    fn id() -> BoiId {
        BoiId::parse(ID).unwrap()
    }

    fn query(words: &str) -> DoctrineQuery {
        DoctrineQuery::new(
            DoctrineTerms::parse(words).unwrap(),
            None,
            KindFilter::Doctrine,
            NonZeroU32::MIN,
            PageSize::DEFAULT,
        )
        .unwrap()
    }

    /// Client de test sur `base`, avec son minuteur.
    fn doctrine_on(base: &str, config: BofipConfig) -> (TestDoctrine, ManualTimer) {
        let timer = ManualTimer::default();
        let records = format!("{base}/records");
        (BofipDoctrine::for_test(&records, config, TestWall::at(MIDDAY), timer.clone()), timer)
    }

    /// Faux portail qui répond `template` à tout `GET /records`, et son client.
    async fn portal(template: ResponseTemplate) -> (MockServer, TestDoctrine, ManualTimer) {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .respond_with(template)
            .mount(&server)
            .await;
        let (doctrine, timer) = doctrine_on(&server.uri(), config());
        (server, doctrine, timer)
    }

    fn ok(name: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_bytes(fixture(name))
    }

    async fn requests(server: &MockServer) -> usize {
        server.received_requests().await.unwrap().len()
    }

    fn limited(seconds: u64) -> DoctrineError {
        DoctrineError::RateLimited { retry_after: Some(s(seconds)) }
    }

    // ---- les deux requêtes -----------------------------------------------------------------------

    /// Une recherche en mots exacts envoie `search()` et `like` sur les mêmes mots (ADR-0031).
    #[tokio::test]
    async fn a_search_sends_the_typed_query_and_decodes_the_page() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .and(query_param("select", SEARCH_SELECT))
            .and(query_param(
                "where",
                r#"search(contenu, "donation abattement") and contenu like "donation abattement" and type = "Contenu" and serie = "ENR""#,
            ))
            .and(query_param("limit", "20"))
            .and(query_param("offset", "40"))
            .respond_with(ok("search-exact.json"))
            .expect(1)
            .mount(&server)
            .await;
        let (doctrine, _timer) = doctrine_on(&server.uri(), config());
        let query = DoctrineQuery::new(
            DoctrineTerms::parse("donation, abattement !").unwrap(),
            Some(Serie::parse("enr").unwrap()),
            KindFilter::Doctrine,
            NonZeroU32::new(3).unwrap(),
            PageSize::new(20).unwrap(),
        )
        .unwrap();
        let page = doctrine.search(&query).await.unwrap();
        assert_eq!((page.total, page.hits.len()), (58, 10));
        assert_eq!(page.hits[0].id.as_str(), "BOI-ENR-DMTG-20-30-20-30");
        assert_eq!(server.received_requests().await.unwrap()[0].url.query_pairs().count(), 4);
    }

    /// Une recherche approchée envoie la clause de la 1.3.1, sans `like` (ADR-0031, décision 2).
    #[tokio::test]
    async fn an_approximate_search_sends_search_alone() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .and(query_param("select", SEARCH_SELECT))
            .and(query_param(
                "where",
                r#"search(contenu, "donnation abattement") and type = "Contenu""#,
            ))
            .and(query_param("limit", "10"))
            .and(query_param("offset", "0"))
            .respond_with(ok("search-approximate-misspelled.json"))
            .expect(1)
            .mount(&server)
            .await;
        let (doctrine, _timer) = doctrine_on(&server.uri(), config());
        let page = doctrine.search(&query("donnation abattement").approximate()).await.unwrap();
        assert_eq!((page.total, page.hits.len()), (122, 10));
        assert_eq!(page.hits[0].id.as_str(), "BOI-ENR-DMTG-10-50-50");
    }

    #[tokio::test]
    async fn a_read_sends_the_identifier_and_decodes_the_publication() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .and(query_param("select", GET_SELECT))
            .and(query_param("where", r#"identifiant_juridique = "BOI-ENR-DMTG-10-50-20""#))
            .and(query_param("limit", "10"))
            .respond_with(ok("get-single.json"))
            .expect(1)
            .mount(&server)
            .await;
        let (doctrine, _timer) = doctrine_on(&server.uri(), config());
        let docs = doctrine.get(&id()).await.unwrap();
        assert_eq!((docs.len(), docs[0].publication_id.get()), (1, 3369));
        assert_eq!(server.received_requests().await.unwrap()[0].url.query_pairs().count(), 3);
    }

    #[tokio::test]
    async fn an_unknown_identifier_is_not_found_and_an_empty_search_is_a_result() {
        let (_server, doctrine, _timer) = portal(ok("get-unknown.json")).await;
        assert_eq!(doctrine.get(&id()).await, Err(DoctrineError::NotFound));
        assert_eq!(
            doctrine.search(&query("donation")).await,
            Ok(DoctrinePage { total: 0, hits: Vec::new() })
        );
    }

    /// Le contrôle de la réponse joue de bout en bout : une publication d'un autre identifiant,
    /// ou une page plus longue que demandé, fait échouer l'appel.
    #[tokio::test]
    async fn a_non_conforming_answer_fails_the_call() {
        let (_server, doctrine, _timer) = portal(ok("get-double-same-date.json")).await;
        assert_eq!(
            doctrine.get(&id()).await,
            Err(DoctrineError::Decode {
                detail: "returned identifier differs from the requested one".to_owned()
            })
        );
        let (_server, doctrine, _timer) = portal(ok("search-donation-page1.json")).await;
        let short = DoctrineQuery::new(
            DoctrineTerms::parse("donation").unwrap(),
            None,
            KindFilter::Doctrine,
            NonZeroU32::MIN,
            PageSize::new(9).unwrap(),
        )
        .unwrap();
        assert_eq!(
            doctrine.search(&short).await,
            Err(DoctrineError::Decode {
                detail: "more results than the requested limit".to_owned()
            })
        );
        // Une recherche de doctrine seule refuse une page qui porte des actualités.
        let (_server, doctrine, _timer) = portal(ok("search-all.json")).await;
        assert_eq!(
            doctrine.search(&query("donation")).await,
            Err(DoctrineError::Decode {
                detail: "search result outside the requested kind".to_owned()
            })
        );
    }

    // ---- production ------------------------------------------------------------------------------

    #[test]
    fn the_production_source_targets_the_fixed_https_address() {
        let doctrine = BofipDoctrine::new(config(), TestWall::at(MIDDAY));
        assert_eq!((doctrine.base.as_str(), doctrine.plain_http), (RECORDS_URL, false));
        assert_eq!(doctrine.config, config());
        assert!(!doctrine.client.initialized());
        assert_eq!(
            RECORDS_URL,
            "https://data.economie.gouv.fr/api/explore/v2.1/catalog/datasets/bofip-vigueur/records"
        );
        // Une base de test, elle, admet `http`.
        let (test, _timer) = doctrine_on("http://127.0.0.1:9", config());
        assert_eq!((test.base.as_str(), test.plain_http), ("http://127.0.0.1:9/records", true));
    }

    #[test]
    fn each_route_has_its_template_and_its_limit() {
        assert_eq!(
            [Route::Search, Route::Get, Route::HistoryIndex, Route::HistoryPage].map(|route| (
                route.template(),
                route.max_bytes(),
                route.accept()
            )),
            [
                ("records?search", 1_048_576, ACCEPT_JSON),
                ("records?get", 4_194_304, ACCEPT_JSON),
                ("bofip?versions", 4_194_304, ACCEPT_HTML),
                ("bofip?version", 4_194_304, ACCEPT_HTML),
            ]
        );
    }

    /// La borne du corps dépend de la requête : 1 Mio pour une recherche, 4 Mio pour une lecture.
    #[tokio::test]
    async fn the_body_limit_follows_the_route() {
        let body = vec![b' '; 1_048_577];
        let (_server, doctrine, _timer) =
            portal(ResponseTemplate::new(200).set_body_bytes(body)).await;
        assert_eq!(
            doctrine.search(&query("donation")).await,
            Err(DoctrineError::TooLarge { detail: "response body over 1048576 bytes".to_owned() })
        );
        // Le même corps passe la borne d'une lecture : il échoue plus loin, au décodage.
        assert_eq!(
            doctrine.get(&id()).await,
            Err(DoctrineError::Decode {
                detail: "get response is not the expected JSON (line 1, column 1048577)".to_owned()
            })
        );
    }

    #[tokio::test]
    async fn the_client_is_built_at_the_first_call_and_kept() {
        let (server, doctrine, _timer) = portal(ok("search-empty.json")).await;
        assert!(!doctrine.client.initialized());
        assert!(doctrine.search(&query("donation")).await.is_ok());
        assert!(doctrine.client.initialized());
        let first = std::ptr::from_ref(doctrine.client().await.unwrap());
        assert!(doctrine.search(&query("donation")).await.is_ok());
        assert_eq!(std::ptr::from_ref(doctrine.client().await.unwrap()), first);
        assert_eq!(requests(&server).await, 2);
    }

    #[tokio::test]
    async fn a_client_that_cannot_be_built_fails_the_call_without_any_request() {
        let server = MockServer::start().await;
        let bad = BofipConfig::new("agent\nsur deux lignes".to_owned(), s(20), s(60));
        let (doctrine, _timer) = doctrine_on(&server.uri(), bad);
        let expected = DoctrineError::Upstream {
            status: None,
            retryable: false,
            detail: "could not build the HTTP client".to_owned(),
        };
        assert_eq!(doctrine.get(&id()).await, Err(expected.clone()));
        // L'échec n'est pas mémorisé : l'appel suivant réessaie de construire.
        assert_eq!(doctrine.search(&query("donation")).await, Err(expected));
        assert_eq!((requests(&server).await, doctrine.client.initialized()), (0, false));
    }

    #[tokio::test]
    async fn a_base_that_is_not_an_address_fails_before_any_wait() {
        let (doctrine, timer) = doctrine_on("pas une adresse", config());
        let expected = DoctrineError::Upstream {
            status: None,
            retryable: false,
            detail: "the portal address is not a URL".to_owned(),
        };
        assert_eq!(doctrine.get(&id()).await, Err(expected.clone()));
        assert_eq!(doctrine.search(&query("donation")).await, Err(expected));
        assert_eq!(timer.sleeps(), Vec::new());
    }

    // ---- statuts ---------------------------------------------------------------------------------

    #[tokio::test]
    async fn a_400_keeps_only_a_well_formed_error_code() {
        let template = ResponseTemplate::new(400).set_body_bytes(fixture("error-400-syntax.json"));
        let (_server, doctrine, _timer) = portal(template).await;
        let error = doctrine.search(&query("donation")).await.unwrap_err();
        assert_eq!(
            error,
            DoctrineError::InvalidRequest {
                status: 400,
                code: PortalCode::parse("ODSQLSyntaxError")
            }
        );
        // Le message du portail, qui recopie la requête, n'est nulle part.
        assert!(!format!("{error} {error:?}").contains("search(contenu"));

        let hostile = br#"{"error_code": "search(contenu, \"donation\")", "message": "m"}"#;
        let (_server, doctrine, _timer) =
            portal(ResponseTemplate::new(400).set_body_bytes(hostile.to_vec())).await;
        assert_eq!(
            doctrine.get(&id()).await,
            Err(DoctrineError::InvalidRequest { status: 400, code: None })
        );
    }

    #[tokio::test]
    async fn other_statuses_are_upstream_errors_and_only_5xx_are_worth_a_retry() {
        let rows = [
            (204, false),
            (302, false),
            (401, false),
            (403, false),
            (404, false),
            (499, false),
            (500, true),
            (503, true),
            (599, true),
        ];
        for (status, retryable) in rows {
            let (server, doctrine, _timer) = portal(ResponseTemplate::new(status)).await;
            assert_eq!(
                doctrine.search(&query("donation")).await,
                Err(DoctrineError::Upstream {
                    status: Some(status),
                    retryable,
                    detail: format!("HTTP {status} on records?search"),
                })
            );
            assert_eq!(
                doctrine.get(&id()).await,
                Err(DoctrineError::Upstream {
                    status: Some(status),
                    retryable,
                    detail: format!("HTTP {status} on records?get"),
                })
            );
            // Jamais de réessai : une requête par appel.
            assert_eq!(requests(&server).await, 2, "{status}");
        }
    }

    // ---- débit et quota --------------------------------------------------------------------------

    #[tokio::test]
    async fn second_call_after_429_stays_local() {
        let template = ResponseTemplate::new(429).insert_header("retry-after", "120");
        let (server, doctrine, timer) = portal(template).await;
        assert_eq!(doctrine.search(&query("donation")).await, Err(limited(120)));
        assert_eq!(requests(&server).await, 1);
        // Pendant le repos, recherche et lecture sont refusées sans réseau, avec ce qu'il reste.
        timer.advance(s(20));
        assert_eq!(doctrine.search(&query("donation")).await, Err(limited(100)));
        assert_eq!(doctrine.get(&id()).await, Err(limited(100)));
        timer.advance(s(99));
        assert_eq!(doctrine.get(&id()).await, Err(limited(1)));
        assert_eq!(requests(&server).await, 1);
        // Le repos fini, l'appel suivant repart vers le portail.
        timer.advance(s(1));
        assert_eq!(doctrine.get(&id()).await, Err(limited(120)));
        assert_eq!(requests(&server).await, 2);
    }

    #[tokio::test]
    async fn the_rest_after_a_429_is_bounded() {
        // Zéro seconde n'annonce rien d'utilisable : un quart d'heure, comme sans en-tête.
        let rows = [
            (Some("86400"), 3_600),
            (Some("3600"), 3_600),
            (Some("1"), 1),
            (Some("0"), 900),
            (None, 900),
        ];
        for (header, rest) in rows {
            let template = header.iter().fold(ResponseTemplate::new(429), |template, value| {
                template.insert_header("retry-after", *value)
            });
            let (_server, doctrine, _timer) = portal(template).await;
            assert_eq!(doctrine.get(&id()).await, Err(limited(rest)), "{header:?}");
        }
        // Une date HTTP n'est pas lue : un quart d'heure, comme sans en-tête.
        let dated = ResponseTemplate::new(429)
            .insert_header("retry-after", "Wed, 21 Oct 2026 07:28:00 GMT");
        let (_server, doctrine, _timer) = portal(dated).await;
        assert_eq!(doctrine.get(&id()).await, Err(limited(900)));
    }

    #[tokio::test]
    async fn an_exhausted_daily_budget_sends_nothing() {
        let (server, doctrine, _timer) = portal(ok("search-empty.json")).await;
        for _ in 0..DAILY_BUDGET {
            drop(doctrine.pace.acquire(s(60)).await.unwrap());
            // Rend la main : sans cela, tokio met en attente un futur qui n'a jamais cédé, et le
            // minuteur de test, toujours prêt, y verrait une échéance dépassée.
            tokio::task::yield_now().await;
        }
        assert_eq!(doctrine.search(&query("donation")).await, Err(limited(43_200)));
        assert_eq!(doctrine.get(&id()).await, Err(limited(43_200)));
        assert_eq!(requests(&server).await, 0);
    }

    #[tokio::test]
    async fn calls_start_half_a_second_apart() {
        let (server, doctrine, timer) = portal(ok("search-empty.json")).await;
        for _ in 0..3 {
            assert!(doctrine.search(&query("donation")).await.is_ok());
        }
        assert_eq!(
            timer.sleeps(),
            [Duration::ZERO, Duration::from_millis(500), Duration::from_millis(500)]
        );
        assert_eq!(requests(&server).await, 3);
    }

    // ---- échéance --------------------------------------------------------------------------------

    #[tokio::test]
    async fn an_expired_deadline_is_a_timeout_without_any_request() {
        let (server, doctrine, _timer) = portal(ok("search-empty.json")).await;
        let expired = Deadline::after(Duration::ZERO);
        assert_eq!(expired.scope(doctrine.get(&id())).await, Err(DoctrineError::Timeout));
        // Hors de toute échéance publiée, c'est celle de la configuration qui vaut.
        let (none, _timer) =
            doctrine_on(&server.uri(), BofipConfig::new(AGENT.to_owned(), s(20), Duration::ZERO));
        assert_eq!(none.search(&query("donation")).await, Err(DoctrineError::Timeout));
        assert_eq!(requests(&server).await, 0);
    }

    #[tokio::test]
    async fn a_request_is_bounded_by_what_is_left_of_the_deadline() {
        let slow = ResponseTemplate::new(200).set_delay(s(30));
        let (_server, doctrine, _timer) = portal(slow).await;
        // Délai de requête de 20 s, mais 300 ms d'échéance : c'est l'échéance qui coupe.
        let short = Deadline::after(Duration::from_millis(300));
        assert_eq!(short.scope(doctrine.get(&id())).await, Err(DoctrineError::Timeout));
    }

    #[tokio::test]
    async fn a_request_is_bounded_by_the_request_timeout() {
        let slow = ResponseTemplate::new(200).set_delay(s(30));
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(slow).mount(&server).await;
        let quick = BofipConfig::new(AGENT.to_owned(), Duration::from_millis(300), s(60));
        let (doctrine, _timer) = doctrine_on(&server.uri(), quick);
        assert_eq!(doctrine.search(&query("donation")).await, Err(DoctrineError::Timeout));
    }

    // ---- journal ---------------------------------------------------------------------------------

    #[tokio::test]
    async fn a_call_logs_its_template_its_status_and_its_size_never_its_words() {
        let (_server, doctrine, _timer) = portal(ok("search-empty.json")).await;
        start_journal();
        assert!(doctrine.search(&query(SENTINEL)).await.is_ok());
        let text = journal();
        assert!(text.contains("DEBUG") && text.contains("BOFiP portal answered"));
        assert!(
            text.contains("records?search")
                && text.contains("status=200")
                && text.contains("bytes=33")
        );
        assert!(!text.contains(SENTINEL) && !text.contains("where") && !text.contains("WARN"));
    }

    #[tokio::test]
    async fn anomalies_are_logged_as_counts() {
        let body = String::from_utf8(fixture("get-no-text.json"))
            .unwrap()
            .replace(r#""contenu": null"#, r#""contenu": "&eacute;t&eacute; &bull;""#)
            .replace(r#""serie": "INT""#, r#""serie": "IN-T""#);
        let (_server, doctrine, _timer) =
            portal(ResponseTemplate::new(200).set_body_bytes(body.into_bytes())).await;
        start_journal();
        let docs = doctrine.get(&BoiId::parse("BOI-LETTRE-000150").unwrap()).await.unwrap();
        assert_eq!((docs.len(), docs[0].serie.is_none()), (1, true));
        let text = journal();
        assert!(text.contains("WARN") && text.contains("BOFiP answer accepted with anomalies"));
        assert!(
            text.contains("records?get")
                && text.contains("unknown_entities=3")
                && text.contains("dropped_fields=1")
                && text.contains("html_fallbacks=1")
        );
        assert!(!text.contains("eacute") && !text.contains("IN-T"));
    }

    #[test]
    fn nothing_is_reported_without_anomalies() {
        start_journal();
        report(Route::Search, Anomalies::default());
        assert_eq!(journal(), "");
        report(Route::Search, Anomalies { dropped_fields: 1, ..Anomalies::default() });
        assert!(journal().contains("dropped_fields=1"));
        start_journal();
        report(Route::Get, Anomalies { html_fallbacks: 2, ..Anomalies::default() });
        let text = journal();
        assert!(text.contains("html_fallbacks=2") && text.contains("records?get"));
    }

    // ---- aucune panne ne porte les mots de la requête ----------------------------------------------

    /// Cinq pannes de transport, avec un mot sentinelle dans la requête : ni l'affichage de
    /// l'erreur, ni sa forme de débogage, ni le journal ne portent ce mot, la clause, ou l'adresse
    /// du serveur.
    #[tokio::test]
    async fn transport_errors_never_contain_query_words() {
        let network = |kind: &str| DoctrineError::Upstream {
            status: None,
            retryable: true,
            detail: format!("network error ({kind})"),
        };
        let quick = || BofipConfig::new(AGENT.to_owned(), Duration::from_millis(300), s(60));

        // 1. Refus de connexion (le garde reste vivant jusqu'à la fin du test).
        let refused = ClosedPort::new();
        // 2. Délai dépassé.
        let slow = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_delay(s(30)))
            .mount(&slow)
            .await;
        // 3. Corps coupé en route.
        let cut =
            raw_server(b"HTTP/1.1 200 OK\r\ncontent-length: 500\r\n\r\n{\"total_count\"").await;
        // 4. Faux gzip.
        let false_gzip = MockServer::start().await;
        let template = ResponseTemplate::new(200)
            .insert_header("content-encoding", "gzip")
            .set_body_bytes(b"ceci n'est pas du gzip".to_vec());
        Mock::given(method("GET")).respond_with(template).mount(&false_gzip).await;
        // 5. Poignée de main TLS qui échoue.
        let plain = raw_server(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
        let tls = plain.replacen("http://", "https://", 1);

        let rows = [
            (refused.uri(), config(), network("connect")),
            (slow.uri(), quick(), DoctrineError::Timeout),
            (cut, config(), network("body")),
            (false_gzip.uri(), config(), network("body")),
            (tls, config(), network("connect")),
        ];
        for (base, config, expected) in rows {
            let (doctrine, _timer) = doctrine_on(&base, config);
            start_journal();
            let error = doctrine.search(&query(SENTINEL)).await.unwrap_err();
            assert_eq!(error, expected);
            let shown = format!("{error} | {error:?}");
            assert!(!shown.contains(SENTINEL) && !shown.contains("contenu"));
            assert!(!shown.contains("127.0") && !shown.contains("http"));
            // Le journal, tous niveaux confondus : la bibliothèque HTTP y nomme l'hôte et le port
            // de la connexion, jamais le chemin ni la requête.
            let logged = journal();
            assert!(logged.contains("hyper_util") && logged.contains("127.0.0.1"));
            assert!(!logged.contains(SENTINEL) && !logged.contains("contenu"));
            assert!(!logged.contains("where") && !logged.contains("records"));
        }
    }

    /// Le gzip du portail est lu de bout en bout.
    #[tokio::test]
    async fn a_gzip_answer_is_decoded() {
        let template = ResponseTemplate::new(200)
            .insert_header("content-encoding", "gzip")
            .set_body_bytes(gzip(&fixture("get-longest.json")));
        let (_server, doctrine, _timer) = portal(template).await;
        let docs = doctrine.get(&BoiId::parse("BOI-ANNX-000050").unwrap()).await.unwrap();
        assert_eq!((docs.len(), docs[0].publication_id.get()), (1, 6273));
    }

    // ---- versions historiques sur bofip.impots.gouv.fr (ADR-0042) -------------------------------

    /// Client de test avec deux faux serveurs distincts : portail open data et site BOFiP.
    fn doctrine_with_site(
        portal_base: &str,
        site_base: &str,
        config: BofipConfig,
    ) -> (TestDoctrine, ManualTimer) {
        let timer = ManualTimer::default();
        let records = format!("{portal_base}/records");
        (
            BofipDoctrine::for_test_with_site(
                &records,
                site_base,
                config,
                TestWall::at(MIDDAY),
                timer.clone(),
            ),
            timer,
        )
    }

    /// Garantie G2 : `search` et `get` n'envoient jamais aucune requête vers `bofip.impots.gouv.fr`.
    #[tokio::test]
    async fn search_and_get_never_touch_the_bofip_site() {
        let portal_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .respond_with(ok("get-single.json"))
            .mount(&portal_server)
            .await;
        let site_server = MockServer::start().await;
        let (doctrine, _timer) =
            doctrine_with_site(&portal_server.uri(), &site_server.uri(), config());

        let docs = doctrine.get(&id()).await.unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(requests(&site_server).await, 0);

        // `search` n'y touche pas non plus.
        let search_portal = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .respond_with(ok("search-empty.json"))
            .mount(&search_portal)
            .await;
        let (doctrine2, _timer2) =
            doctrine_with_site(&search_portal.uri(), &site_server.uri(), config());
        assert!(doctrine2.search(&query("donation")).await.is_ok());
        assert_eq!(requests(&site_server).await, 0);
    }

    /// Lecture historique de bout en bout sur les fixtures réelles (`BOI-ENR-DMTG-10-50-20`,
    /// 3 versions) : version passée (2 requêtes HTML), version courante (1 requête HTML sans
    /// relire le texte déjà fourni par `bofip-vigueur`), et date antérieure à la 1re version
    /// (`NotFound`).
    #[tokio::test]
    async fn historical_version_reads_past_short_circuits_current_and_rejects_too_early() {
        let portal_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .respond_with(ok("get-single.json"))
            .mount(&portal_server)
            .await;

        let site_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bofip/3369-PGP.html/identifiant=BOI-ENR-DMTG-10-50-20-20230524"))
            .respond_with(ok("site-enr-dmtg-20230524.html"))
            .mount(&site_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/bofip/3369-PGP.html/identifiant%3DBOI-ENR-DMTG-10-50-20-20130121"))
            .respond_with(ok("site-enr-dmtg-20130121.html"))
            .mount(&site_server)
            .await;

        let (doctrine, timer) =
            doctrine_with_site(&portal_server.uri(), &site_server.uri(), config());
        let current = doctrine.get(&id()).await.unwrap().pop().unwrap();

        // 1. Version passée (2015-06-01 -> période [2013-01-21, 2023-05-24)).
        let past =
            doctrine.get_version(&current, CivilDate::new(2015, 6, 1).unwrap()).await.unwrap();
        assert_eq!(past.id, current.id);
        assert_eq!(past.publication_id, current.publication_id);
        assert_eq!(past.valid_from, CivilDate::new(2013, 1, 21));
        assert_eq!(past.valid_to, CivilDate::new(2023, 5, 24));
        assert_eq!(past.versions.len(), 3);
        assert!(
            past.source_url.as_ref().unwrap().as_str().ends_with("BOI-ENR-DMTG-10-50-20-20130121")
        );
        assert!(!past.text.is_empty());
        assert_ne!(past.text.as_str(), current.text.as_str());
        assert_eq!(requests(&site_server).await, 2);
        // Débit dédié d'une seconde entre les deux lectures HTML.
        assert_eq!(timer.sleeps(), [Duration::ZERO, Duration::ZERO, s(1)]);

        // 2. Version courante (2025-01-01) : court-circuit, 1 seule lecture HTML (liste).
        let now_doc =
            doctrine.get_version(&current, CivilDate::new(2025, 1, 1).unwrap()).await.unwrap();
        assert_eq!(now_doc.valid_from, CivilDate::new(2023, 5, 24));
        assert_eq!(now_doc.valid_to, None);
        assert_eq!(now_doc.versions.len(), 3);
        assert_eq!(now_doc.text.as_str(), current.text.as_str());
        assert_eq!(requests(&site_server).await, 3);

        // 3. Date avant la première version (2012-09-12) : NotFound.
        assert_eq!(
            doctrine.get_version(&current, CivilDate::new(2012, 9, 11).unwrap()).await,
            Err(DoctrineError::NotFound)
        );
        assert_eq!(requests(&site_server).await, 4);

        // 4. Si `current.valid_from` diffère de la version courante annoncée, pas de court-circuit :
        // la page HTML courante est bien relue.
        Mock::given(method("GET"))
            .and(path("/bofip/3369-PGP.html/identifiant%3DBOI-ENR-DMTG-10-50-20-20230524"))
            .respond_with(ok("site-enr-dmtg-20230524.html"))
            .mount(&site_server)
            .await;
        let stale_current = DoctrineDoc { valid_from: None, ..current.clone() };
        let refreshed = doctrine
            .get_version(&stale_current, CivilDate::new(2025, 1, 1).unwrap())
            .await
            .unwrap();
        assert_eq!(refreshed.valid_from, CivilDate::new(2023, 5, 24));
        assert_eq!(refreshed.valid_to, None);
        assert_eq!(requests(&site_server).await, 6);
    }

    /// Lecture historique sur les 15 versions réelles de `BOI-IR-LIQ-20-10` (2012–2026) et erreurs
    /// du site BOFiP : permalien absent, adresse invalide, 404, 429, 302 (aucune redirection),
    /// 503, non-UTF-8, liste de versions vide, corps illisible et texte trop grand.
    #[tokio::test]
    async fn historical_error_paths_and_security_guards() {
        let portal_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .respond_with(ok("get-recent-table.json"))
            .mount(&portal_server)
            .await;
        let site_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bofip/2491-PGP.html/identifiant=BOI-IR-LIQ-20-10-20260407"))
            .respond_with(ok("site-ir-liq-20260407.html"))
            .mount(&site_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/bofip/2491-PGP.html/identifiant%3DBOI-IR-LIQ-20-10-20180126"))
            .respond_with(ok("site-ir-liq-20180126.html"))
            .mount(&site_server)
            .await;
        let (doctrine, _timer) =
            doctrine_with_site(&portal_server.uri(), &site_server.uri(), config());
        let ir_id = BoiId::parse("BOI-IR-LIQ-20-10").unwrap();
        let current = doctrine.get(&ir_id).await.unwrap().pop().unwrap();
        let v2018 =
            doctrine.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()).await.unwrap();
        assert_eq!(v2018.versions.len(), 15);
        assert_eq!(v2018.valid_from, CivilDate::new(2018, 1, 26));
        assert_eq!(v2018.valid_to, CivilDate::new(2019, 2, 18));

        // Permalien absent -> Decode sans requête.
        let unlinked = DoctrineDoc { source_url: None, ..current.clone() };
        assert_eq!(
            doctrine.get_version(&unlinked, CivilDate::new(2018, 6, 1).unwrap()).await,
            Err(DoctrineError::Decode {
                detail: "current publication has no permalink for history".to_owned()
            })
        );

        // Base du site invalide -> Upstream avant tout appel.
        let (bad_site, _) = doctrine_with_site(&portal_server.uri(), "pas une adresse", config());
        assert_eq!(
            bad_site.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()).await,
            Err(DoctrineError::Upstream {
                status: None,
                retryable: false,
                detail: "the BOFiP site address is not a URL".to_owned()
            })
        );

        // Client impossible à construire sur `call_site`.
        let bad_cfg = BofipConfig::new("agent\nsur deux lignes".to_owned(), s(20), s(60));
        let (bad_client, _) = doctrine_with_site(&portal_server.uri(), &site_server.uri(), bad_cfg);
        assert_eq!(
            bad_client.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()).await,
            Err(DoctrineError::Upstream {
                status: None,
                retryable: false,
                detail: "could not build the HTTP client".to_owned()
            })
        );

        // Statuts HTTP sur le site : 404 -> NotFound, 429 -> RateLimited + repos dédié,
        // 302 -> Upstream non réessayable, 503 -> Upstream réessayable, non-UTF-8 -> Decode,
        // HTML sans sélecteur -> Decode.
        for (response, expected) in [
            (ResponseTemplate::new(404), DoctrineError::NotFound),
            (
                ResponseTemplate::new(429).insert_header("retry-after", "45"),
                DoctrineError::RateLimited { retry_after: Some(s(45)) },
            ),
            (
                ResponseTemplate::new(302).insert_header("location", "https://example.invalid/"),
                DoctrineError::Upstream {
                    status: Some(302),
                    retryable: false,
                    detail: "HTTP 302 on bofip?versions".to_owned(),
                },
            ),
            (
                ResponseTemplate::new(503),
                DoctrineError::Upstream {
                    status: Some(503),
                    retryable: true,
                    detail: "HTTP 503 on bofip?versions".to_owned(),
                },
            ),
            (
                ResponseTemplate::new(200).set_body_bytes(vec![0xff, 0xfe]),
                DoctrineError::Decode {
                    detail: "bofip?versions response is not valid UTF-8".to_owned(),
                },
            ),
            (
                ResponseTemplate::new(200)
                    .set_body_bytes(b"<html><body>vide</body></html>".to_vec()),
                DoctrineError::Decode {
                    detail: "BOFiP history page has no version list".to_owned(),
                },
            ),
        ] {
            let err_site = MockServer::start().await;
            Mock::given(method("GET")).respond_with(response).mount(&err_site).await;
            let (d, _) = doctrine_with_site(&portal_server.uri(), &err_site.uri(), config());
            assert_eq!(
                d.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()).await,
                Err(expected)
            );
        }
    }

    /// Erreurs sur la deuxième page historique : titre absent (repli), corps illisible,
    /// plafond 4 Mio, timeout et connexion refusée.
    #[tokio::test]
    async fn historical_second_page_errors_and_limits() {
        let portal_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/records"))
            .respond_with(ok("get-recent-table.json"))
            .mount(&portal_server)
            .await;
        let (seed, _) = doctrine_with_site(&portal_server.uri(), &portal_server.uri(), config());
        let ir_id = BoiId::parse("BOI-IR-LIQ-20-10").unwrap();
        let current = seed.get(&ir_id).await.unwrap().pop().unwrap();

        // Deuxième page : corps sans `<article>`, titre absent (repli sur le titre courant), et
        // corps dépassant `LongText::MAX_CHARS`.
        let versions_html = fixture("site-ir-liq-20260407.html");
        let fallback_title_html = br#"<article class="bofip-content" data-legalid="BOI-IR-LIQ-20-10" data-pgpid="2491-PGP"><div class="field--name-body"><p>Ancien texte.</p></div></article>"#;
        let ok_site = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bofip/2491-PGP.html/identifiant=BOI-IR-LIQ-20-10-20260407"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(versions_html.clone()))
            .mount(&ok_site)
            .await;
        Mock::given(method("GET"))
            .and(path("/bofip/2491-PGP.html/identifiant%3DBOI-IR-LIQ-20-10-20180126"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(fallback_title_html.to_vec()))
            .mount(&ok_site)
            .await;
        let (d_fallback, _) = doctrine_with_site(&portal_server.uri(), &ok_site.uri(), config());
        let doc_fallback =
            d_fallback.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()).await.unwrap();
        assert_eq!(doc_fallback.title, current.title);
        assert_eq!(doc_fallback.text.as_str(), "Ancien texte.");

        // Corps sans `<article>` -> Decode.
        let bad_body_site = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bofip/2491-PGP.html/identifiant=BOI-IR-LIQ-20-10-20260407"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(versions_html.clone()))
            .mount(&bad_body_site)
            .await;
        Mock::given(method("GET"))
            .and(path("/bofip/2491-PGP.html/identifiant%3DBOI-IR-LIQ-20-10-20180126"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"<html></html>".to_vec()))
            .mount(&bad_body_site)
            .await;
        let (d_bad, _) = doctrine_with_site(&portal_server.uri(), &bad_body_site.uri(), config());
        assert_eq!(
            d_bad.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()).await,
            Err(DoctrineError::Decode {
                detail: "BOFiP historical page has no readable body".to_owned()
            })
        );

        // Page HTML dépassant le plafond HTTP de 4 Mio sur bofip.impots.gouv.fr -> TooLarge.
        let over_cap = vec![b'a'; 4 * 1024 * 1024 + 1];
        let huge_site = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bofip/2491-PGP.html/identifiant=BOI-IR-LIQ-20-10-20260407"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(versions_html))
            .mount(&huge_site)
            .await;
        Mock::given(method("GET"))
            .and(path("/bofip/2491-PGP.html/identifiant%3DBOI-IR-LIQ-20-10-20180126"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(over_cap))
            .mount(&huge_site)
            .await;
        let (d_huge, _) = doctrine_with_site(&portal_server.uri(), &huge_site.uri(), config());
        assert_eq!(
            d_huge.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()).await,
            Err(DoctrineError::TooLarge { detail: "response body over 4194304 bytes".to_owned() })
        );

        // Échéance dépassée sur le site -> Timeout sans requête.
        let expired = Deadline::after(Duration::ZERO);
        let untouched_site = MockServer::start().await;
        let (d_timeout, _) =
            doctrine_with_site(&portal_server.uri(), &untouched_site.uri(), config());
        assert_eq!(
            expired
                .scope(d_timeout.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()))
                .await,
            Err(DoctrineError::Timeout)
        );
        assert_eq!(requests(&untouched_site).await, 0);

        // Erreur transport (port fermé) sur le site -> Upstream réseau.
        let closed = ClosedPort::new();
        let (d_closed, _) = doctrine_with_site(&portal_server.uri(), &closed.uri(), config());
        assert_eq!(
            d_closed.get_version(&current, CivilDate::new(2018, 6, 1).unwrap()).await,
            Err(DoctrineError::Upstream {
                status: None,
                retryable: true,
                detail: "network error (connect)".to_owned()
            })
        );
    }
}
