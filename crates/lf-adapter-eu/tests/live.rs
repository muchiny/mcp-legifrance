//! Tests en direct contre CELLAR (`publications.europa.eu`) et HUDOC (`hudoc.echr.coe.int`)
//! (ADR-0043, T-MEU-12).
//!
//! ```text
//! cargo nextest run -p lf-adapter-eu --test live --profile live --run-ignored only
//! ```
//!
//! Aucun secret PISTE : 100 % open data. `live_eu_job_has_no_piste_secret` tourne avec les tests
//! ordinaires et vérifie `.github/workflows/live.yml`.

#[cfg(test)]
mod live {
    use std::{fs, num::NonZeroU32, path::Path, time::Duration};

    use chrono::DateTime;
    use lf_adapter_eu::{
        CELLAR_RESOURCE_BASE_URL, CELLAR_SPARQL_URL, EuLawAdapter, EuLawConfig, HUDOC_BODY_URL,
        HUDOC_QUERY_URL,
    };
    use lf_application::{
        ports::{EuLawError, EuropeanLaw},
        testing::FixedClock,
    };
    use lf_domain::{
        date::CivilDate,
        eu::{EuDocId, EuLanguage, EuSearchQuery, EuSource, EuSourceFilter, EuTerms},
    };

    fn adapter() -> EuLawAdapter<FixedClock> {
        let agent = format!(
            "mcp-legifrance/{} (+https://github.com/muchiny/mcp-legifrance)",
            env!("CARGO_PKG_VERSION")
        );
        let config = EuLawConfig::new(agent, Duration::from_secs(20), Duration::from_secs(60));
        let clock = FixedClock::new(DateTime::UNIX_EPOCH, CivilDate::new(1970, 1, 1).unwrap());
        EuLawAdapter::new(config, clock)
    }

    async fn pause() {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    #[expect(
        clippy::print_stderr,
        reason = "test en direct : diagnostic sur stderr sans valeur d'argument"
    )]
    fn unless_limited<R>(test: &str, result: Result<R, EuLawError>) -> Option<R> {
        if let Err(EuLawError::RateLimited { retry_after }) = result {
            eprintln!("{test}: skipped, upstream answered 429 (rest: {retry_after:?})");
            return None;
        }
        Some(result.unwrap())
    }

    #[tokio::test]
    #[ignore = "live: calls publications.europa.eu"]
    async fn live_eu_cellar_search_and_get() {
        let client = adapter();
        let q = EuSearchQuery {
            terms: EuTerms::parse("protection données").unwrap(),
            source: EuSourceFilter::EurLex,
            language: EuLanguage::Fr,
            date_from: None,
            date_to: None,
            page: NonZeroU32::MIN,
            page_size: NonZeroU32::new(5).unwrap(),
        };
        pause().await;
        let Some(page) = unless_limited("live_eu_cellar_search", client.search(&q).await) else {
            return;
        };
        assert_ne!(page.hits.len(), 0);

        pause().await;
        let tfue = EuDocId::parse("12012E063").unwrap();
        let Some(doc) =
            unless_limited("live_eu_cellar_get", client.get(&tfue, EuLanguage::Fr).await)
        else {
            return;
        };
        assert_eq!(doc.source, EuSource::EurLex);
        assert!(doc.text.as_str().contains("capitaux"));
    }

    #[tokio::test]
    #[ignore = "live: calls hudoc.echr.coe.int"]
    async fn live_eu_hudoc_search_and_get() {
        let client = adapter();
        let q = EuSearchQuery {
            terms: EuTerms::parse("propriété").unwrap(),
            source: EuSourceFilter::Cedh,
            language: EuLanguage::Fr,
            date_from: None,
            date_to: None,
            page: NonZeroU32::MIN,
            page_size: NonZeroU32::new(5).unwrap(),
        };
        pause().await;
        let Some(page) = unless_limited("live_eu_hudoc_search", client.search(&q).await) else {
            return;
        };
        assert_ne!(page.hits.len(), 0);

        pause().await;
        let sas = EuDocId::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap();
        let Some(doc) = unless_limited("live_eu_hudoc_get", client.get(&sas, EuLanguage::Fr).await)
        else {
            return;
        };
        assert_eq!(doc.source, EuSource::Cedh);
        assert!(doc.text.as_str().chars().count() > 500);
    }

    fn job(workflow: &str, name: &str) -> String {
        let header = format!("  {name}:");
        workflow
            .lines()
            .skip_while(|line| *line != header)
            .skip(1)
            .take_while(|line| {
                line.is_empty() || line.starts_with("   ") || line.starts_with("  #")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn live_eu_job_has_no_piste_secret() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/live.yml");
        let workflow = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let eu = job(&workflow, "eu");
        let found = ["secrets.", "LF_PISTE_", "environment:"].map(|word| eu.contains(word));
        assert_eq!(found, [false; 3]);
        assert!(eu.contains("cargo nextest run -p lf-adapter-eu --test live"));
        assert!(eu.contains("--profile live --run-ignored only"));
        assert!(eu.contains("continue-on-error: true"));
        assert!(eu.contains("if: github.repository == 'muchiny/mcp-legifrance'"));

        assert_eq!(CELLAR_SPARQL_URL, "https://publications.europa.eu/webapi/rdf/sparql");
        assert_eq!(CELLAR_RESOURCE_BASE_URL, "https://publications.europa.eu/resource/cellar/");
        assert_eq!(HUDOC_QUERY_URL, "https://hudoc.echr.coe.int/app/query/results");
        assert_eq!(HUDOC_BODY_URL, "https://hudoc.echr.coe.int/app/conversion/docx/html/body");
    }
}
