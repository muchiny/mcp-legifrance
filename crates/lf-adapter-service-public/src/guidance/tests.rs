//! Tests de la source : le faux téléchargeur de `testing` pour chaque cas du 05 §5.17, puis la
//! source de production sur un faux serveur local, de bout en bout.

use std::num::NonZeroU32;

use chrono::{TimeZone as _, Utc};
use lf_domain::{
    guidance::{
        ArticleQuery, AudienceFilter, GuidanceContent, GuidanceCriterion, GuidanceKind,
        GuidanceTerms, ReverseMatchKind, ReverseTarget, cited_articles_from_references,
    },
    id::AnyId,
    search::PageSize,
};
use pretty_assertions::assert_eq;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

use super::*;
use crate::{
    archive::tests::zip_of,
    client::{Download, Fetched},
    store::{FRESH_FOR, STALE_WAIT},
    testing::{Fake, MIDDAY, PART, PRO, TestWall, call, fresh, server_error},
};

const WAIT: Duration = Duration::from_secs(300);
const P: Audience = Audience::Particuliers;
const E: Audience = Audience::Entreprendre;
const PART_PATH: &str = "/vdd/3.5/part/zip/vosdroits-latest.zip";
const PRO_PATH: &str = "/vdd/3.5/pro/zip/vosdroits-latest.zip";

fn source(fake: &Arc<Fake>) -> Source<Arc<Fake>, TestWall> {
    Source::new(Arc::clone(fake), WAIT, TestWall::at(MIDDAY))
}

fn query(words: &str, audience: AudienceFilter) -> GuidanceQuery {
    GuidanceQuery {
        criterion: GuidanceCriterion::Text(GuidanceTerms::parse(words).unwrap()),
        audience,
        page: NonZeroU32::MIN,
        page_size: PageSize::DEFAULT,
    }
}

fn reverse_id(id: &str, audience: AudienceFilter, narrow: Option<&str>) -> GuidanceQuery {
    GuidanceQuery {
        criterion: GuidanceCriterion::Reverse {
            target: ReverseTarget::LegifranceId(AnyId::parse(id).unwrap()),
            terms: narrow.map(|words| GuidanceTerms::parse(words).unwrap()),
        },
        audience,
        page: NonZeroU32::MIN,
        page_size: PageSize::DEFAULT,
    }
}

fn reverse_article(article: &str, audience: AudienceFilter, narrow: Option<&str>) -> GuidanceQuery {
    GuidanceQuery {
        criterion: GuidanceCriterion::Reverse {
            target: ReverseTarget::CitedArticle(ArticleQuery::parse(article).unwrap()),
            terms: narrow.map(|words| GuidanceTerms::parse(words).unwrap()),
        },
        audience,
        page: NonZeroU32::MIN,
        page_size: PageSize::DEFAULT,
    }
}

fn id(raw: &str) -> SheetId {
    SheetId::parse(raw).unwrap()
}

fn hits(found: &GuidanceFound) -> Vec<(Audience, &str)> {
    found.page.hits.iter().map(|hit| (hit.audience, hit.id.as_str())).collect()
}

/// Une petite page : `<Publication>` au numéro `id`, avec `body` après son titre.
fn publication(id: &str, body: &str) -> Vec<u8> {
    format!(r#"<Publication ID="{id}"><dc:title>Page {id}</dc:title>{body}</Publication>"#)
        .into_bytes()
}

// ---- recherche ---------------------------------------------------------------------------------

#[tokio::test]
async fn a_search_reads_the_index_of_its_audience() {
    let modified = Utc.with_ymd_and_hms(2026, 11, 24, 14, 26, 9).unwrap();
    let download = Download { body: PART.to_vec(), etag: None, last_modified: Some(modified) };
    let fake = Fake::open([Ok(Fetched::Fresh(download))]);
    let found = source(&fake)
        .search(&query("solde bancaire insaisissable", AudienceFilter::Particuliers))
        .await
        .unwrap();
    assert_eq!(hits(&found)[0], (P, "F1437"));
    assert_eq!(
        found.page.hits[0].path,
        ["Justice", "Réparation du préjudice", "Saisies et recouvrements"]
    );
    assert_eq!(found.files, [ArchiveFile { audience: P, last_modified: Some(modified) }]);
    assert_eq!(fake.calls(), [call(P, None)]);
}

/// `all` : les deux téléchargements partent avant toute attente ; un numéro commun aux deux
/// archives n'est rendu qu'une fois, sous Particuliers.
#[tokio::test]
async fn a_search_on_all_loads_both_archives_together() {
    let fake = Fake::held([Ok(fresh(PART, "p")), Ok(fresh(PRO, "e"))]);
    let shared = Arc::new(source(&fake));
    let task = {
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            shared.search(&query("frais professionnels avantages", AudienceFilter::All)).await
        })
    };
    while fake.calls().len() < 2 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fake.calls(), [call(P, None), call(E, None)]);
    fake.release();
    fake.release();
    let found = task.await.unwrap().unwrap();
    let common = hits(&found).into_iter().filter(|(_, id)| *id == "F2408").collect::<Vec<_>>();
    assert_eq!(common, [(P, "F2408")]);
    let audiences: Vec<Audience> = found.files.iter().map(|file| file.audience).collect();
    assert_eq!(audiences, [P, E]);
}

/// `all`, deux archives en sursis dont la revalidation tarde : les deux revalidations partent
/// ensemble, et la recherche n'attend que dix secondes en tout, pas dix par public.
#[tokio::test(start_paused = true)]
async fn a_search_on_two_stale_archives_waits_ten_seconds_in_all() {
    let fake = Fake::held([Ok(fresh(PART, "p")), Ok(fresh(PRO, "e"))]);
    fake.release();
    fake.release();
    let source = source(&fake);
    let all = query("frais professionnels avantages", AudienceFilter::All);
    let first = source.search(&all).await.unwrap();
    tokio::time::advance(FRESH_FOR).await;
    let start = tokio::time::Instant::now();
    let stale = source.search(&all).await.unwrap();
    let waited = start.elapsed();
    assert!(waited >= STALE_WAIT && waited < STALE_WAIT.saturating_add(Duration::from_millis(10)));
    assert_eq!(hits(&stale), hits(&first));
    assert_eq!(
        fake.calls(),
        [call(P, None), call(E, None), call(P, Some("p")), call(E, Some("e"))]
    );
}

#[tokio::test]
async fn a_search_fails_with_its_archive() {
    let fake = Fake::open([Err(server_error())]);
    let refused = source(&fake).search(&query("loyer", AudienceFilter::Entreprendre)).await;
    assert_eq!(refused, Err(server_error()));
    assert_eq!(fake.calls(), [call(E, None)]);
}

#[tokio::test]
async fn a_reverse_search_fails_when_the_reverse_index_exceeds_its_budget() {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(101);
    for page_idx in 0_u64..101 {
        let mut sources = String::with_capacity(65_000);
        for k in 0_u64..1_000 {
            if k > 0 {
                sources.push(',');
            }
            let id_num = page_idx * 1_000 + k;
            let _ = std::fmt::Write::write_fmt(
                &mut sources,
                format_args!(
                    "https://www.legifrance.gouv.fr/codes/article_lc/LEGIARTI{id_num:012}"
                ),
            );
        }
        let xml = format!(
            r#"<Publication ID="F{}"><dc:title>T{}</dc:title><dc:source>{sources}</dc:source></Publication>"#,
            page_idx + 1,
            page_idx + 1
        );
        entries.push((format!("F{}.xml", page_idx + 1), xml.into_bytes()));
    }
    let refs: Vec<(&str, &[u8])> =
        entries.iter().map(|(name, xml)| (name.as_str(), xml.as_slice())).collect();
    let fake = Fake::open([Ok(fresh(&zip_of(&refs), "over"))]);
    let src = source(&fake);
    // G3 : la recherche textuelle ordinaire réussit sur la même archive sans construire l'index inverse.
    assert!(src.search(&query("T1", AudienceFilter::Particuliers)).await.is_ok());
    let refused =
        src.search(&reverse_id("LEGIARTI000025938454", AudienceFilter::Particuliers, None)).await;
    assert_eq!(
        refused,
        Err(GuidanceError::Decode {
            detail: "reverse index refused: reverse index over budget (100000 keys, 250000 \
                     postings, 8388608 bytes of text at most)"
                .to_owned(),
        })
    );
}

// ---- lecture -----------------------------------------------------------------------------------

#[tokio::test]
async fn a_sheet_or_a_folder_is_read_from_the_archive_in_memory() {
    let fake = Fake::open([Ok(fresh(PART, "p"))]);
    let source = source(&fake);
    let read = source.get(P, &id("F1437")).await.unwrap();
    assert_eq!(read.doc.title, "Solde bancaire insaisissable (SBI)");
    assert_eq!(read.doc.path, ["Justice", "Réparation du préjudice", "Saisies et recouvrements"]);
    assert_eq!(read.doc.kind(), GuidanceKind::Sheet);
    assert_eq!(read.file, ArchiveFile { audience: P, last_modified: None });
    let folder = source.get(P, &id("N31675")).await.unwrap();
    assert!(
        matches!(folder.doc.content, GuidanceContent::Folder(ref entries) if entries.len() == 3)
    );
    // Une seule archive téléchargée pour tout cela.
    assert_eq!(fake.calls(), [call(P, None)]);
}

#[tokio::test]
async fn a_page_absent_from_the_archive_of_its_audience_is_not_found() {
    let fake = Fake::open([Ok(fresh(PART, "p")), Ok(fresh(PRO, "e"))]);
    let source = source(&fake);
    assert_eq!(source.get(P, &id("F9999")).await, Err(GuidanceError::NotFound));
    // F1437 n'est que dans l'archive de Particuliers.
    assert_eq!(source.get(E, &id("F1437")).await, Err(GuidanceError::NotFound));
}

#[tokio::test]
async fn a_page_over_two_mebibytes_is_refused_with_its_address() {
    let huge = publication(
        "F1",
        &format!("<Texte><Paragraphe>{}</Paragraphe></Texte>", "a".repeat(2 << 20)),
    );
    let small = publication("N5", "");
    let fake = Fake::open([Ok(fresh(&zip_of(&[("F1.xml", &huge), ("N5.xml", &small)]), "p"))]);
    let refused = source(&fake).get(E, &id("F1")).await;
    let source_url = ServicePublicUrl::read(None, E, &id("F1"));
    assert_eq!(source_url.as_str(), "https://entreprendre.service-public.gouv.fr/vosdroits/F1");
    assert_eq!(refused, Err(GuidanceError::EntryTooLarge { source_url }));
}

#[tokio::test]
async fn a_corrupt_entry_or_a_refused_page_is_a_decode_error() {
    let navigation = publication("N5", "");
    let elsewhere = publication("F5", "");
    // Octet faussé dans les données de `F6.xml`, après son en-tête local et son nom (36 octets).
    let mut bytes = zip_of(&[
        ("F6.xml", &publication("F6", "")),
        ("F3.xml", b"<pas du XML"),
        ("F4.xml", &elsewhere),
        ("N5.xml", &navigation),
    ]);
    bytes[40] ^= 0xFF;
    let fake = Fake::open([Ok(fresh(&bytes, "p"))]);
    let source = source(&fake);
    let decode = |detail: &str| Err(GuidanceError::Decode { detail: detail.to_owned() });
    assert_eq!(source.get(P, &id("F6")).await, decode("archive entry is corrupt"));
    assert_eq!(
        source.get(P, &id("F3")).await,
        decode("page refused: entry is not well-formed XML")
    );
    assert_eq!(
        source.get(P, &id("F4")).await,
        decode("page refused: publication id is missing, invalid or not the entry's")
    );
    assert_eq!(source.get(P, &id("N5")).await.map(|read| read.doc.title), Ok("Page N5".to_owned()));
}

#[tokio::test]
async fn a_read_fails_with_its_archive() {
    let fake = Fake::open([Err(server_error())]);
    assert_eq!(source(&fake).get(P, &id("F1437")).await, Err(server_error()));
}

// ---- bout en bout ------------------------------------------------------------------------------

async fn dila() -> MockServer {
    let server = MockServer::start().await;
    for (route, body) in [(PART_PATH, PART), (PRO_PATH, PRO)] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
            .mount(&server)
            .await;
    }
    server
}

/// G10 : les requêtes ne portent que les deux adresses fixes et trois en-têtes ; aucun mot de la
/// recherche, aucun numéro lu.
#[tokio::test]
async fn no_request_carries_a_search_word() {
    let server = dila().await;
    let guidance = ServicePublicGuidance::local(&server.uri(), WAIT);
    let found =
        guidance.search(&query("solde bancaire insaisissable", AudienceFilter::All)).await.unwrap();
    assert_eq!(hits(&found)[0], (P, "F1437"));
    assert!(guidance.get(E, &id("F37954")).await.is_ok());
    let requests = server.received_requests().await.unwrap();
    let mut seen: Vec<(&str, Option<&str>)> =
        requests.iter().map(|request| (request.url.path(), request.url.query())).collect();
    seen.sort_unstable();
    assert_eq!(seen, [(PART_PATH, None), (PRO_PATH, None)]);
    for request in &requests {
        let mut names: Vec<&str> =
            request.headers.keys().map(reqwest::header::HeaderName::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["accept", "host", "user-agent"]);
        assert_eq!(request.body, Vec::<u8>::new());
    }
}

#[tokio::test]
async fn a_read_sends_no_request_once_the_archive_is_loaded() {
    let server = dila().await;
    let guidance = ServicePublicGuidance::local(&server.uri(), WAIT);
    for raw in ["F1437", "F1239", "N31675", "F9999"] {
        let _ = guidance.get(P, &id(raw)).await;
    }
    assert!(guidance.search(&query("logement", AudienceFilter::Particuliers)).await.is_ok());
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.path(), PART_PATH);
}

/// G2 + G3 + ADR-0038 sur les fixtures réelles (`F468`, `F1437`, `F1903`, `F2408`, `pro/F37954`) :
/// une recherche textuelle ordinaire ne construit pas l'index inverse ; les recherches inverses par
/// identifiant exact et par article/plage retrouvent les fiches attendues avec 0 requête réseau
/// supplémentaire.
#[tokio::test]
async fn reverse_lookups_on_real_fixtures_find_ids_articles_and_ranges_with_no_extra_http_call() {
    let server = dila().await;
    let guidance = ServicePublicGuidance::local(&server.uri(), WAIT);

    // 1. Recherche textuelle ordinaire sur `all` : télécharge les 2 archives, 0 index inverse (G3).
    assert!(guidance.search(&query("solde bancaire", AudienceFilter::All)).await.is_ok());
    assert_eq!(server.received_requests().await.unwrap().len(), 2);

    // 2. ID exact `LEGIARTI000025938454` → F1437 (Particuliers).
    let by_id = guidance
        .search(&reverse_id("LEGIARTI000025938454", AudienceFilter::Particuliers, None))
        .await
        .unwrap();
    assert_eq!(hits(&by_id), [(P, "F1437")]);
    assert_eq!(by_id.page.hits[0].match_kind, Some(ReverseMatchKind::ExactId));
    assert_eq!(by_id.page.hits[0].matched_range, None);

    // 3. Alias DILA « Code des procédures civiles de l'exécution » + section `LEGISCTA` + plage
    //    `L162-1 à L162-2` → F1437 retrouvée par la forme officielle.
    let by_alias = guidance
        .search(&reverse_article(
            "Code des procédures civiles d'exécution, art. L162-1",
            AudienceFilter::Particuliers,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(hits(&by_alias), [(P, "F1437")]);
    assert_eq!(by_alias.page.hits[0].match_kind, Some(ReverseMatchKind::ExactArticle));

    // 4. `Code de la sécurité sociale, art. L136-2` : F2408 en exact (Particuliers prioritaire
    //    sur `all`) avant F468 en plage simple (`L136-1 à L136-5` derrière `LEGISCTA`).
    let exact_and_range = guidance
        .search(&reverse_article(
            "Code de la sécurité sociale, art. L136-2",
            AudienceFilter::All,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(hits(&exact_and_range), [(P, "F2408"), (P, "F468")]);
    assert_eq!(exact_and_range.page.hits[0].match_kind, Some(ReverseMatchKind::ExactArticle));
    assert_eq!(exact_and_range.page.hits[1].match_kind, Some(ReverseMatchKind::Range));
    assert_eq!(
        exact_and_range.page.hits[1].matched_range.as_deref(),
        Some("Code de la sécurité sociale, art. L136-1 à L136-5")
    );

    // 5. Article dans `F468` derrière `LEGISCTA` (`L136-8`), et plage `L3221-1 à L3221-10` dans
    //    `F2408` (`L3221-3` intermédiaire).
    let f468 = guidance
        .search(&reverse_article(
            "Code de la sécurité sociale, art. L136-8",
            AudienceFilter::Particuliers,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(hits(&f468), [(P, "F468")]);

    let f2408_range = guidance
        .search(&reverse_article(
            "Code du travail, art. L3221-3",
            AudienceFilter::Particuliers,
            Some("avantages"),
        ))
        .await
        .unwrap();
    assert_eq!(hits(&f2408_range), [(P, "F2408")]);
    assert_eq!(f2408_range.page.hits[0].match_kind, Some(ReverseMatchKind::Range));
    assert_eq!(
        f2408_range.page.hits[0].matched_range.as_deref(),
        Some("Code du travail, art. L3221-1 à L3221-10")
    );

    // 6. Fiche `F1903` : plage `L3121-13 à L3121-15` derrière `LEGISCTA` retrouvée par `L3121-14`,
    //    et lecture `get` exposant `complement` et `cited_articles`.
    let f1903_range = guidance
        .search(&reverse_article(
            "Code du travail, art. L3121-14",
            AudienceFilter::Particuliers,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(hits(&f1903_range), [(P, "F1903")]);
    assert_eq!(f1903_range.page.hits[0].match_kind, Some(ReverseMatchKind::Range));
    assert_eq!(
        f1903_range.page.hits[0].matched_range.as_deref(),
        Some("Code du travail, art. L3121-13 à L3121-15")
    );
    let f1903_doc = guidance.get(P, &id("F1903")).await.unwrap().doc;
    let f1903_refs = f1903_doc.legal_references().unwrap();
    assert_eq!(f1903_refs.references()[0].complement(), Some("Heures d'équivalence"));
    let f1903_cited = cited_articles_from_references(f1903_refs);
    assert!(f1903_cited.articles.contains(&"Code du travail, art. L3121-13".to_owned()));
    assert!(f1903_cited.articles.contains(&"Code du travail, art. L3121-15".to_owned()));

    // 7. Fiche `pro/F37954` sur `Entreprendre` par `Code de commerce, art. L611-1`.
    let pro_sheet = guidance
        .search(&reverse_article(
            "Code de commerce, art. L611-1",
            AudienceFilter::Entreprendre,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(hits(&pro_sheet), [(E, "F37954")]);
    assert_eq!(pro_sheet.page.hits[0].match_kind, Some(ReverseMatchKind::ExactArticle));

    // G2 : toujours exactement 2 requêtes HTTP en tout (les 2 archives, 0 requête supplémentaire).
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

/// La source de production se construit sans E/S ni échec.
#[test]
fn the_production_source_is_built_without_io() {
    let config = ServicePublicConfig::new("mcp-legifrance/1.5.0".to_owned(), WAIT);
    let _guidance = ServicePublicGuidance::new(&config, TestWall::at(MIDDAY));
}
