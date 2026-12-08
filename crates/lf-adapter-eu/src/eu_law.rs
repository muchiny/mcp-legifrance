//! Implémentation du port [`EuropeanLaw`] combinant CELLAR (EUR-Lex / CJUE) et HUDOC (CEDH)
//! (ADR-0043).

use std::{cmp::Reverse, sync::Arc, time::Duration};

use lf_application::{
    deadline::Deadline,
    ports::{Clock, EuLawError, EuropeanLaw},
};
use lf_domain::eu::{
    EuDoc, EuDocId, EuLanguage, EuSearchHit, EuSearchPage, EuSearchQuery, EuSource, EuSourceFilter,
    build_cellar_get_sparql, build_cellar_search_sparql, build_hudoc_get_query,
    build_hudoc_search_query,
};
use reqwest::{Client, Url};
use tokio::sync::OnceCell;

use crate::{
    cellar::{self, CELLAR_RESOURCE_BASE_URL, CELLAR_SPARQL_URL},
    http::{
        ACCEPT_HTML, ACCEPT_JSON, ACCEPT_SPARQL_JSON, GET_MAX_BYTES, SEARCH_MAX_BYTES,
        build_client, check_status, send_once,
    },
    hudoc::{self, HUDOC_BODY_URL, HUDOC_QUERY_URL},
    pace::{DailyBudget, Pace},
    time::{Timer, TokioTimer},
};

/// Configuration de [`EuLawAdapter`]. En production, les quatre adresses sont fixées en `https`
/// et aucune variable d'environnement ne les surcharge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EuLawConfig {
    user_agent: String,
    request_timeout: Duration,
    call_deadline: Duration,
    cellar_sparql_url: String,
    cellar_resource_base_url: String,
    hudoc_query_url: String,
    hudoc_body_url: String,
    plain_http: bool,
}

impl EuLawConfig {
    /// Configuration de production pointant sur `publications.europa.eu` et `hudoc.echr.coe.int`
    /// en HTTPS uniquement.
    #[must_use]
    pub fn new(user_agent: String, request_timeout: Duration, call_deadline: Duration) -> Self {
        Self {
            user_agent,
            request_timeout,
            call_deadline,
            cellar_sparql_url: CELLAR_SPARQL_URL.to_owned(),
            cellar_resource_base_url: CELLAR_RESOURCE_BASE_URL.to_owned(),
            hudoc_query_url: HUDOC_QUERY_URL.to_owned(),
            hudoc_body_url: HUDOC_BODY_URL.to_owned(),
            plain_http: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_endpoints(
        user_agent: String,
        request_timeout: Duration,
        call_deadline: Duration,
        cellar_sparql_url: String,
        cellar_resource_base_url: String,
        hudoc_query_url: String,
        hudoc_body_url: String,
    ) -> Self {
        Self {
            user_agent,
            request_timeout,
            call_deadline,
            cellar_sparql_url,
            cellar_resource_base_url,
            hudoc_query_url,
            hudoc_body_url,
            plain_http: true,
        }
    }
}

/// Adapter du port [`EuropeanLaw`] : un client HTTP paresseux et deux limiteurs de débit
/// indépendants (CELLAR et HUDOC) sur un budget journalier partagé (5 000 req/j).
pub struct EuLawAdapter<W: Clock, T: Timer = TokioTimer> {
    config: EuLawConfig,
    client: OnceCell<Client>,
    cellar_pace: Pace<W, T>,
    hudoc_pace: Pace<W, T>,
}

impl<W: Clock> EuLawAdapter<W, TokioTimer> {
    /// Assemble l'adapter de production (client HTTP paresseux : aucune initialisation TLS tant
    /// qu'aucun outil européen n'est appelé).
    #[must_use]
    pub fn new(config: EuLawConfig, clock: W) -> Self {
        Self::with_timer(config, clock, TokioTimer::start())
    }
}

impl<W: Clock, T: Timer> EuLawAdapter<W, T> {
    fn with_timer(config: EuLawConfig, clock: W, timer: T) -> Self
    where
        T: Clone,
    {
        let budget = Arc::new(DailyBudget::new(clock));
        let cellar_pace = Pace::with_budget(Arc::clone(&budget), timer.clone());
        let hudoc_pace = Pace::with_budget(budget, timer);
        Self { config, client: OnceCell::new(), cellar_pace, hudoc_pace }
    }

    async fn client(&self) -> Result<&Client, EuLawError> {
        self.client
            .get_or_try_init(|| async {
                build_client(
                    &self.config.user_agent,
                    self.config.request_timeout,
                    self.config.plain_http,
                )
            })
            .await
    }

    /// Temps restant pour cet appel : `Deadline` de tâche si présent, borné par `call_deadline`.
    fn call_budget(&self) -> Duration {
        Deadline::current()
            .map_or(self.config.call_deadline, |d| d.remaining().min(self.config.call_deadline))
    }

    /// Exécute un GET soumis au limiteur `pace`, à l'échéance et au plafond `limit`.
    async fn fetch(
        &self,
        host: &'static str,
        pace: &Pace<W, T>,
        url: Url,
        accept: &'static str,
        accept_language: Option<&'static str>,
        limit: u64,
    ) -> Result<Vec<u8>, EuLawError> {
        let budget = self.call_budget();
        if budget.is_zero() {
            return Err(EuLawError::Timeout);
        }
        let started = pace.timer().now();
        let _permit = pace.acquire(budget).await?;
        let elapsed = pace.timer().now().saturating_sub(started);
        let left = budget.saturating_sub(elapsed);
        if left.is_zero() {
            return Err(EuLawError::Timeout);
        }
        let timeout = left.min(self.config.request_timeout);
        let client = self.client().await?;
        let reply = send_once(client, url, accept, accept_language, timeout, limit).await?;
        tracing::debug!(host, status = reply.status, body_len = reply.body.len(), "eu law reply");
        check_status(host, reply, pace)
    }

    async fn search_cellar(
        &self,
        sparql: &str,
        language: EuLanguage,
        page_size: usize,
    ) -> Result<(Vec<EuSearchHit>, bool), EuLawError> {
        let url = cellar::sparql_url(&self.config.cellar_sparql_url, sparql)?;
        let body = self
            .fetch("cellar", &self.cellar_pace, url, ACCEPT_SPARQL_JSON, None, SEARCH_MAX_BYTES)
            .await?;
        cellar::parse_search(&body, language, page_size)
    }

    async fn search_hudoc(
        &self,
        hudoc_q: &str,
        start: u32,
        length: u32,
    ) -> Result<(Vec<EuSearchHit>, Option<u64>, usize), EuLawError> {
        let url = hudoc::query_url(&self.config.hudoc_query_url, hudoc_q, start, length)?;
        let body =
            self.fetch("hudoc", &self.hudoc_pace, url, ACCEPT_JSON, None, SEARCH_MAX_BYTES).await?;
        let page_size = usize::try_from(length).unwrap_or(usize::MAX);
        hudoc::parse_search(&body, page_size)
    }

    async fn get_cellar(
        &self,
        id: &EuDocId,
        sparql: &str,
        language: EuLanguage,
    ) -> Result<EuDoc, EuLawError> {
        let meta_url = cellar::sparql_url(&self.config.cellar_sparql_url, sparql)?;
        let meta_body = self
            .fetch(
                "cellar",
                &self.cellar_pace,
                meta_url,
                ACCEPT_SPARQL_JSON,
                None,
                SEARCH_MAX_BYTES,
            )
            .await?;
        let meta = cellar::parse_get_meta(&meta_body, id, language)?;
        let doc_url = cellar::resource_url(&self.config.cellar_resource_base_url, &meta.item_path)?;
        let accept_lang = match language {
            EuLanguage::Fr => "fra",
            EuLanguage::En => "eng",
        };
        let html_body = self
            .fetch(
                "cellar",
                &self.cellar_pace,
                doc_url,
                ACCEPT_HTML,
                Some(accept_lang),
                GET_MAX_BYTES,
            )
            .await?;
        Ok(cellar::build_doc(meta, &html_body))
    }

    async fn get_hudoc(
        &self,
        id: &EuDocId,
        hudoc_q: &str,
        language: EuLanguage,
    ) -> Result<EuDoc, EuLawError> {
        let meta_url = hudoc::query_url(&self.config.hudoc_query_url, hudoc_q, 0, 5)?;
        let meta_body = self
            .fetch("hudoc", &self.hudoc_pace, meta_url, ACCEPT_JSON, None, SEARCH_MAX_BYTES)
            .await?;
        let meta = hudoc::select_get_meta(&meta_body, id, language)?;
        let doc_url = hudoc::body_url(&self.config.hudoc_body_url, &meta.itemid)?;
        let html_body = self
            .fetch("hudoc", &self.hudoc_pace, doc_url, ACCEPT_HTML, None, GET_MAX_BYTES)
            .await?;
        Ok(hudoc::build_doc(meta, &html_body))
    }
}

/// Indique si HUDOC possède d'autres lignes au-delà de `offset + raw_count` (en comptant les
/// lignes brutes reçues avant filtrage des communiqués `HFCOM`, CR #2).
fn hudoc_has_more(offset: u32, raw_count: usize, total: Option<u64>) -> bool {
    raw_count > 0
        && total.is_some_and(|t| {
            u64::from(offset).saturating_add(u64::try_from(raw_count).unwrap_or(0)) < t
        })
}

/// Découpe la tranche `[start..start + page_size]` d'une liste déjà triée et indique si des
/// résultats suivent dans cette même liste.
fn slice_page(hits: Vec<EuSearchHit>, start: usize, page_size: usize) -> (Vec<EuSearchHit>, bool) {
    let overflow = hits.len() > start.saturating_add(page_size);
    let page = hits.into_iter().skip(start).take(page_size).collect();
    (page, overflow)
}

/// Fusionne des résultats CELLAR et HUDOC par ordre déterministe `(date décroissante, id)` puis
/// extrait la tranche `[start..start + page_size]` sans perte entre pages (CR #1).
fn merge_and_slice(
    mut cellar_hits: Vec<EuSearchHit>,
    hudoc_hits: Vec<EuSearchHit>,
    start: usize,
    page_size: usize,
) -> (Vec<EuSearchHit>, bool) {
    cellar_hits.extend(hudoc_hits);
    cellar_hits.sort_by(|a, b| {
        Reverse(a.date).cmp(&Reverse(b.date)).then_with(|| a.id.canonical().cmp(&b.id.canonical()))
    });
    slice_page(cellar_hits, start, page_size)
}

impl<W: Clock, T: Timer> EuropeanLaw for EuLawAdapter<W, T> {
    async fn search(&self, query: &EuSearchQuery) -> Result<EuSearchPage, EuLawError> {
        let size = query.page_size.get();
        let offset = query.page.get().saturating_sub(1).saturating_mul(size);
        let page_size = usize::try_from(size).unwrap_or(usize::MAX);

        match query.source {
            EuSourceFilter::EurLex | EuSourceFilter::Cjue => {
                let sparql = build_cellar_search_sparql(query, size.saturating_add(1), offset)
                    .unwrap_or_default();
                let (hits, has_more) =
                    self.search_cellar(&sparql, query.language, page_size).await?;
                Ok(EuSearchPage { hits, has_more, total: None, note: None })
            }
            EuSourceFilter::Cedh => {
                let hq = build_hudoc_search_query(query).unwrap_or_default();
                let (hits, total, raw_count) = self.search_hudoc(&hq, offset, size).await?;
                let has_more = hudoc_has_more(offset, raw_count, total);
                Ok(EuSearchPage { hits, has_more, total, note: None })
            }
            EuSourceFilter::All => {
                // Préfixe `[0..end]` sur les deux sources puis découpe déterministe `[offset..end]`
                // pour éviter toute perte de résultat ou page vide après `has_more: true`.
                let end = query.page.get().saturating_mul(size);
                let end_usize = usize::try_from(end).unwrap_or(usize::MAX);
                let start_usize = usize::try_from(offset).unwrap_or(usize::MAX);
                let sparql =
                    build_cellar_search_sparql(query, end.saturating_add(1), 0).unwrap_or_default();
                let hq = build_hudoc_search_query(query).unwrap_or_default();
                let (cellar_res, hudoc_res) = tokio::join!(
                    self.search_cellar(&sparql, query.language, end_usize),
                    self.search_hudoc(&hq, 0, end)
                );
                match (cellar_res, hudoc_res) {
                    (Ok((c_hits, c_more)), Ok((h_hits, h_total, h_raw))) => {
                        let h_more = hudoc_has_more(0, h_raw, h_total);
                        let (hits, overflow) =
                            merge_and_slice(c_hits, h_hits, start_usize, page_size);
                        Ok(EuSearchPage {
                            hits,
                            has_more: c_more || h_more || overflow,
                            total: None,
                            note: None,
                        })
                    }
                    (Ok((c_hits, c_more)), Err(hudoc_err)) => {
                        tracing::warn!(
                            source = "hudoc",
                            error = %hudoc_err,
                            "eu search partial failure; serving cellar only"
                        );
                        let (hits, overflow) = slice_page(c_hits, start_usize, page_size);
                        Ok(EuSearchPage {
                            hits,
                            has_more: c_more || overflow,
                            total: None,
                            note: Some(
                                "HUDOC (ECHR) was unavailable for this search; only EUR-Lex/CJEU \
                                 (CELLAR) results are shown."
                                    .to_owned(),
                            ),
                        })
                    }
                    (Err(cellar_err), Ok((h_hits, h_total, h_raw))) => {
                        tracing::warn!(
                            source = "cellar",
                            error = %cellar_err,
                            "eu search partial failure; serving hudoc only"
                        );
                        let h_more = hudoc_has_more(0, h_raw, h_total);
                        let (hits, overflow) = slice_page(h_hits, start_usize, page_size);
                        Ok(EuSearchPage {
                            hits,
                            has_more: h_more || overflow,
                            total: h_total,
                            note: Some(
                                "CELLAR (EUR-Lex/CJEU) was unavailable for this search; only \
                                 ECHR (HUDOC) results are shown."
                                    .to_owned(),
                            ),
                        })
                    }
                    (Err(cellar_err), Err(hudoc_err)) => {
                        tracing::warn!(
                            cellar = %cellar_err,
                            hudoc = %hudoc_err,
                            "eu search failed on both sources"
                        );
                        Err(cellar_err)
                    }
                }
            }
        }
    }

    async fn get(&self, id: &EuDocId, language: EuLanguage) -> Result<EuDoc, EuLawError> {
        match id.source() {
            EuSource::EurLex | EuSource::Cjue => {
                let sparql = build_cellar_get_sparql(id, language).unwrap_or_default();
                self.get_cellar(id, &sparql, language).await
            }
            EuSource::Cedh => {
                let hq = build_hudoc_get_query(id).unwrap_or_default();
                self.get_hudoc(id, &hq, language).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use lf_domain::eu::EuTerms;
    use pretty_assertions::assert_eq;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;
    use crate::{
        testing::{ClosedPort, MIDDAY, TestWall, fixture, journal, start_journal},
        time::ManualTimer,
    };

    fn adapter_for(server: &MockServer) -> EuLawAdapter<TestWall, ManualTimer> {
        let base = server.uri();
        let cfg = EuLawConfig::with_endpoints(
            "mcp-legifrance-test/0".to_owned(),
            Duration::from_secs(10),
            Duration::from_secs(30),
            format!("{base}/sparql"),
            format!("{base}/cellar/"),
            format!("{base}/hudoc/query"),
            format!("{base}/hudoc/body"),
        );
        EuLawAdapter::with_timer(cfg, TestWall::at(MIDDAY), ManualTimer::default())
    }

    fn query(source: EuSourceFilter, page_size: u32) -> EuSearchQuery {
        EuSearchQuery {
            terms: EuTerms::parse("données").unwrap(),
            source,
            language: EuLanguage::Fr,
            date_from: None,
            date_to: None,
            page: NonZeroU32::MIN,
            page_size: NonZeroU32::new(page_size).unwrap(),
        }
    }

    #[tokio::test]
    async fn search_dispatches_single_sources_merges_all_and_degrades_on_partial_failure() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("cellar-search-eurlex.json")),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("hudoc-search-fr.json")),
            )
            .mount(&server)
            .await;

        let adapter = adapter_for(&server);
        let eurlex = adapter.search(&query(EuSourceFilter::EurLex, 3)).await.unwrap();
        assert_eq!((eurlex.hits.len(), eurlex.has_more), (3, true));

        let cedh = adapter.search(&query(EuSourceFilter::Cedh, 5)).await.unwrap();
        // `hudoc-search-fr.json` renvoie les 3 lignes brutes (2 HFJUD + 1 HFCOM) sur total = 3 :
        // aucune page suivante (`has_more = false`).
        assert_eq!((cedh.hits.len(), cedh.total, cedh.has_more), (2, Some(3), false));

        let all = adapter.search(&query(EuSourceFilter::All, 4)).await.unwrap();
        assert_eq!((all.hits.len(), all.has_more, all.note), (4, true, None));
        // Dates décroissantes après fusion.
        assert!(all.hits[0].date >= all.hits[1].date);

        // Page 2 en mode `all` : aucun résultat perdu entre la page 1 et la page 2.
        let mut page2_q = query(EuSourceFilter::All, 4);
        page2_q.page = NonZeroU32::new(2).unwrap();
        let all_p2 = adapter.search(&page2_q).await.unwrap();
        assert_eq!(all_p2.hits.len(), 4);
        assert!(all_p2.hits.iter().all(|h| !all.hits.iter().any(|p1| p1.id == h.id)));

        // Panne HUDOC seule en mode `all` -> résultats CELLAR + note explicite.
        let cellar_only = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("cellar-search-eurlex.json")),
            )
            .mount(&cellar_only)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&cellar_only)
            .await;
        let partial =
            adapter_for(&cellar_only).search(&query(EuSourceFilter::All, 3)).await.unwrap();
        assert_eq!((partial.hits.len(), partial.has_more), (3, true));
        assert!(partial.note.unwrap().contains("HUDOC (ECHR) was unavailable"));
        let partial_end =
            adapter_for(&cellar_only).search(&query(EuSourceFilter::All, 20)).await.unwrap();
        assert_eq!((partial_end.hits.len(), partial_end.has_more), (10, false));

        // Panne CELLAR seule en mode `all` -> résultats HUDOC + note explicite.
        let hudoc_only = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&hudoc_only)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("hudoc-search-fr.json")),
            )
            .mount(&hudoc_only)
            .await;
        let partial2 =
            adapter_for(&hudoc_only).search(&query(EuSourceFilter::All, 5)).await.unwrap();
        assert_eq!((partial2.hits.len(), partial2.has_more), (2, false));
        assert!(partial2.note.unwrap().contains("CELLAR (EUR-Lex/CJEU) was unavailable"));

        // Panne CELLAR seule avec `h_more == true` et `overflow == false` (`resultcount = 10`, 1 ligne).
        let hudoc_more_only = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&hudoc_more_only)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(
                br#"{"resultcount":10,"results":[{"columns":{"itemid":"001-145240","doctype":"HFJUD","languageisocode":"FRE","docname":"S.A.S."}}]}"#.to_vec(),
            ))
            .mount(&hudoc_more_only)
            .await;
        let partial3 =
            adapter_for(&hudoc_more_only).search(&query(EuSourceFilter::All, 5)).await.unwrap();
        assert_eq!((partial3.hits.len(), partial3.has_more), (1, true));

        // Bornes exactes de `hudoc_has_more` (0 ligne reçue sur total > 0 -> false) et `slice_page`
        // (exactement `start + page_size` éléments -> overflow = false).
        assert!(!hudoc_has_more(0, 0, Some(10)));
        assert!(hudoc_has_more(0, 1, Some(10)));
        let (sliced, overflow) = slice_page(partial2.hits, 0, 2);
        assert_eq!((sliced.len(), overflow), (2, false));

        // Panne des deux -> erreur.
        let both_down = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(503)).mount(&both_down).await;
        assert!(adapter_for(&both_down).search(&query(EuSourceFilter::All, 5)).await.is_err());
    }

    #[tokio::test]
    async fn get_fetches_cellar_xhtml_and_hudoc_html_and_respects_deadline() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("cellar-get-celex.json")),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(fixture("cellar-tfue63.xhtml")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("hudoc-ecli-both.json")),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/body"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(fixture("hudoc-body-fr.html")))
            .mount(&server)
            .await;

        let adapter = adapter_for(&server);
        let tfue =
            adapter.get(&EuDocId::parse("12012E063").unwrap(), EuLanguage::Fr).await.unwrap();
        assert!(tfue.text.as_str().contains("mouvements de capitaux"));

        let tfue_en =
            adapter.get(&EuDocId::parse("12012E063").unwrap(), EuLanguage::En).await.unwrap();
        assert_eq!(tfue_en.language, EuLanguage::En);

        let sas = adapter
            .get(&EuDocId::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap(), EuLanguage::Fr)
            .await
            .unwrap();
        assert_eq!(sas.source, EuSource::Cedh);
        assert!(sas.text.as_str().contains("La Cour européenne des droits de l’homme"));

        // Échéance expirée -> Timeout sans appel réseau.
        let expired = Deadline::after(Duration::ZERO)
            .scope(adapter.get(&EuDocId::parse("12012E063").unwrap(), EuLanguage::Fr))
            .await;
        assert_eq!(expired, Err(EuLawError::Timeout));

        // Constructeur de production (https_only, zéro réseau au démarrage).
        let prod_cfg =
            EuLawConfig::new("agent/1".into(), Duration::from_secs(5), Duration::from_secs(10));
        let _prod = EuLawAdapter::new(prod_cfg, TestWall::at(MIDDAY));
    }

    #[tokio::test]
    async fn error_propagation_has_more_branches_and_silent_logs() {
        start_journal();

        // 1. Branches `c_more || h_more || overflow` dans `All` + journal muet sur la requête.
        let one_cellar = br#"{"results":{"bindings":[
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/REG"},"date":{"value":"2016-04-27"},"title":{"value":"RGPD"}}
        ]}}"#;
        let one_hudoc = br#"{"resultcount":1,"results":[
            {"columns":{"itemid":"001-145240","doctype":"HFJUD","languageisocode":"FRE","docname":"S.A.S.","kpdate":"2014-07-01T00:00:00"}}
        ]}"#;
        let small = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(one_cellar.to_vec()))
            .mount(&small)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(one_hudoc.to_vec()))
            .mount(&small)
            .await;
        let exact = adapter_for(&small).search(&query(EuSourceFilter::All, 5)).await.unwrap();
        assert_eq!((exact.hits.len(), exact.has_more), (2, false));
        let overflowed = adapter_for(&small).search(&query(EuSourceFilter::All, 1)).await.unwrap();
        assert_eq!((overflowed.hits.len(), overflowed.has_more), (1, true));
        let logs = journal();
        assert!(logs.contains("eu law reply"));
        assert!(!logs.contains("données"));
        assert!(!logs.contains(&small.uri()));

        // `c_more == false`, `h_more == true` (resultcount = 10, 1 seule ligne brute reçue).
        let hudoc_more = br#"{"resultcount":10,"results":[
            {"columns":{"itemid":"001-145240","doctype":"HFJUD","languageisocode":"FRE","docname":"S.A.S.","kpdate":"2014-07-01T00:00:00"}}
        ]}"#;
        let hmore_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(one_cellar.to_vec()))
            .mount(&hmore_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(hudoc_more.to_vec()))
            .mount(&hmore_server)
            .await;
        let hmore =
            adapter_for(&hmore_server).search(&query(EuSourceFilter::All, 5)).await.unwrap();
        assert!(hmore.has_more);

        // Départage déterministe par identifiant lorsque deux résultats partagent la même date.
        let same_date_cellar = br#"{"results":{"bindings":[
            {"celex":{"value":"32016R0679"},"type":{"value":"http://x/REG"},"date":{"value":"2014-07-01"},"title":{"value":"A"}}
        ]}}"#;
        let tie_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(same_date_cellar.to_vec()))
            .mount(&tie_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(one_hudoc.to_vec()))
            .mount(&tie_server)
            .await;
        let tied = adapter_for(&tie_server).search(&query(EuSourceFilter::All, 5)).await.unwrap();
        assert_eq!(tied.hits.len(), 2);
        assert!(tied.hits[0].id.canonical() < tied.hits[1].id.canonical());
    }

    #[tokio::test]
    async fn error_propagation_on_single_source_and_get() {
        // 2. Erreurs de recherche mono-source et de lecture (métadonnées + corps).
        let down = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(503)).mount(&down).await;
        let down_adapter = adapter_for(&down);
        assert!(down_adapter.search(&query(EuSourceFilter::EurLex, 5)).await.is_err());
        assert!(down_adapter.search(&query(EuSourceFilter::Cedh, 5)).await.is_err());
        assert!(
            down_adapter.get(&EuDocId::parse("12012E063").unwrap(), EuLanguage::Fr).await.is_err()
        );
        assert!(
            down_adapter
                .get(&EuDocId::parse("HUDOC:001-145240").unwrap(), EuLanguage::Fr)
                .await
                .is_err()
        );

        // Métadonnées OK mais corps en erreur 503 + métadonnées invalides (Decode).
        let half = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("cellar-get-celex.json")),
            )
            .mount(&half)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("hudoc-ecli-both.json")),
            )
            .mount(&half)
            .await;
        Mock::given(method("GET"))
            .and(path("/cellar/036746d5-391d-434e-a627-42e3326dd281.0011.02/DOC_1"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&half)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/body"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&half)
            .await;
        let half_adapter = adapter_for(&half);
        assert!(
            half_adapter.get(&EuDocId::parse("12012E063").unwrap(), EuLanguage::Fr).await.is_err()
        );
        assert!(
            half_adapter
                .get(&EuDocId::parse("HUDOC:001-145240").unwrap(), EuLanguage::Fr)
                .await
                .is_err()
        );

        // Métadonnées vides -> NotFound après parse_get_meta / select_get_meta.
        let empty = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(br#"{"results":{"bindings":[]}}"#.to_vec()),
            )
            .mount(&empty)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(br#"{"resultcount":0,"results":[]}"#.to_vec()),
            )
            .mount(&empty)
            .await;
        let empty_adapter = adapter_for(&empty);
        assert_eq!(
            empty_adapter.get(&EuDocId::parse("12012E063").unwrap(), EuLanguage::Fr).await,
            Err(EuLawError::NotFound)
        );
        assert_eq!(
            empty_adapter.get(&EuDocId::parse("HUDOC:001-145240").unwrap(), EuLanguage::Fr).await,
            Err(EuLawError::NotFound)
        );
    }

    #[tokio::test]
    async fn invalid_config_closed_port_and_rate_limit_rest_errors() {
        let half = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("cellar-get-celex.json")),
            )
            .mount(&half)
            .await;
        Mock::given(method("GET"))
            .and(path("/hudoc/query"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("hudoc-ecli-both.json")),
            )
            .mount(&half)
            .await;

        // URL invalides, user-agent invalide, port fermé, repos 429 (acquire).
        let bad_urls = EuLawAdapter::with_timer(
            EuLawConfig::with_endpoints(
                "agent/1".into(),
                Duration::from_secs(5),
                Duration::from_secs(10),
                "bad sparql".into(),
                "bad resource".into(),
                "bad hudoc".into(),
                "bad body".into(),
            ),
            TestWall::at(MIDDAY),
            ManualTimer::default(),
        );
        assert!(bad_urls.search(&query(EuSourceFilter::EurLex, 5)).await.is_err());
        assert!(bad_urls.search(&query(EuSourceFilter::Cedh, 5)).await.is_err());
        assert!(bad_urls.get(&EuDocId::parse("12012E063").unwrap(), EuLanguage::Fr).await.is_err());
        assert!(
            bad_urls
                .get(&EuDocId::parse("HUDOC:001-145240").unwrap(), EuLanguage::Fr)
                .await
                .is_err()
        );

        let bad_res_urls = EuLawAdapter::with_timer(
            EuLawConfig::with_endpoints(
                "agent/1".into(),
                Duration::from_secs(5),
                Duration::from_secs(10),
                format!("{}/sparql", half.uri()),
                "bad resource".into(),
                format!("{}/hudoc/query", half.uri()),
                "bad body".into(),
            ),
            TestWall::at(MIDDAY),
            ManualTimer::default(),
        );
        assert!(
            bad_res_urls.get(&EuDocId::parse("12012E063").unwrap(), EuLanguage::Fr).await.is_err()
        );
        assert!(
            bad_res_urls
                .get(&EuDocId::parse("HUDOC:001-145240").unwrap(), EuLanguage::Fr)
                .await
                .is_err()
        );

        let bad_ua = EuLawAdapter::with_timer(
            EuLawConfig::with_endpoints(
                "bad\nua".into(),
                Duration::from_secs(5),
                Duration::from_secs(10),
                format!("{}/sparql", half.uri()),
                format!("{}/cellar/", half.uri()),
                format!("{}/hudoc/query", half.uri()),
                format!("{}/hudoc/body", half.uri()),
            ),
            TestWall::at(MIDDAY),
            ManualTimer::default(),
        );
        assert!(bad_ua.search(&query(EuSourceFilter::EurLex, 5)).await.is_err());

        let closed = ClosedPort::new();
        let closed_adapter = EuLawAdapter::with_timer(
            EuLawConfig::with_endpoints(
                "agent/1".into(),
                Duration::from_secs(5),
                Duration::from_secs(10),
                format!("{}/sparql", closed.uri()),
                format!("{}/cellar/", closed.uri()),
                format!("{}/hudoc/query", closed.uri()),
                format!("{}/hudoc/body", closed.uri()),
            ),
            TestWall::at(MIDDAY),
            ManualTimer::default(),
        );
        assert!(closed_adapter.search(&query(EuSourceFilter::EurLex, 5)).await.is_err());
    }

    #[tokio::test]
    async fn rate_limit_rest_and_clock_jitter_timeout() {
        let half = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/sparql"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(fixture("cellar-get-celex.json")),
            )
            .mount(&half)
            .await;

        // 429 ouvre un repos de 60s -> l'appel suivant échoue sur `pace.acquire(budget)` (call_deadline 10s).
        let limited = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "60"))
            .mount(&limited)
            .await;
        let lim_adapter = EuLawAdapter::with_timer(
            EuLawConfig::with_endpoints(
                "agent/1".into(),
                Duration::from_secs(5),
                Duration::from_secs(10),
                format!("{}/sparql", limited.uri()),
                format!("{}/cellar/", limited.uri()),
                format!("{}/hudoc/query", limited.uri()),
                format!("{}/hudoc/body", limited.uri()),
            ),
            TestWall::at(MIDDAY),
            ManualTimer::default(),
        );
        assert_eq!(
            lim_adapter.search(&query(EuSourceFilter::EurLex, 5)).await,
            Err(EuLawError::RateLimited { retry_after: Some(Duration::from_secs(60)) })
        );
        assert_eq!(
            lim_adapter.search(&query(EuSourceFilter::EurLex, 5)).await,
            Err(EuLawError::RateLimited { retry_after: Some(Duration::from_secs(60)) })
        );

        // Gigue d'horloge pendant `pace.acquire` : `left == ZERO` coupe avant le réseau.
        let jitter_timer = ManualTimer::yielding();
        let jitter_adapter = EuLawAdapter::with_timer(
            EuLawConfig::with_endpoints(
                "agent/1".into(),
                Duration::from_secs(5),
                Duration::from_millis(600),
                format!("{}/sparql", half.uri()),
                format!("{}/cellar/", half.uri()),
                format!("{}/hudoc/query", half.uri()),
                format!("{}/hudoc/body", half.uri()),
            ),
            TestWall::at(MIDDAY),
            jitter_timer.clone(),
        );
        // Premier appel : consomme le créneau t=0, fixe le prochain départ à 500 ms.
        let jitter_q = query(EuSourceFilter::EurLex, 1);
        let _ = jitter_adapter.search(&jitter_q).await;
        // Deuxième appel : attend 500 ms (< 600 ms) pendant qu'une tâche avance l'horloge de 200 ms.
        let (res, ()) = tokio::join!(jitter_adapter.search(&jitter_q), async {
            jitter_timer.advance(Duration::from_millis(200));
        });
        assert_eq!(res, Err(EuLawError::Timeout));
    }
}
