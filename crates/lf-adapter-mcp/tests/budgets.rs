//! Plafond dur des réponses, mesuré sur le fil (T-M5-04, 05 §6.4, 06 §12.2, D-33) : un vrai
//! client rmcp appelle chaque outil de la v0.1 et du M7 sur des données synthétiques extrêmes, et
//! la taille **exacte** du `structuredContent` (JSON compact, en caractères) ne dépasse jamais
//! 45 000 caractères, bloc texte compris.
//!
//! - `every_tool_response_under_hard_cap` : les combinaisons extrêmes de 05 §6.4 (100 résultats
//!   avec extraits, 100 résultats à citations de 1 000 caractères, 8 fonds de 10 résultats, 500
//!   entrées de table des matières à titres longs, fenêtre de 40 000 caractères riche en
//!   échappements JSON, texte hors BMP). Chaque cas vérifie d'abord qu'il est extrême (sans
//!   dégradation, sa réponse dépasserait le plafond, ou ses octets le dépasseraient alors que ses
//!   caractères non), puis ce que 05 §6.4 prescrit : ordre de dégradation, `note`, `next_*` exacts
//!   et aucun résultat perdu. `case_report` fige ce qui reste de chaque cas.
//! - `a_refusal_names_a_page_size_that_fits`, `escape_rich_text_pages_partition_the_text` et
//!   `toc_pages_partition_the_toc` : les suites des dégradations (la `page_size` proposée tient ; les
//!   pages d'une lecture et d'une table des matières se partitionnent sans perte).
//! - `descriptor_size_budget` : le coût fixe de `tools/list` (06 §12.2).
//!
//! Le harnais en processus n'existe qu'avec la feature `test-support` (`--all-features`). Tout le
//! fichier est sous `cfg(test)` : les aides partagent les règles de lint des tests (`unwrap` et
//! `expect` permis, `clippy.toml`).

#![expect(
    clippy::arithmetic_side_effects,
    reason = "tests : valeurs bornées par les données du test"
)]
#![expect(
    clippy::as_conversions,
    reason = "tests : tailles et indices bornés par les données du test"
)]

// Le harnais en processus n'existe qu'avec la feature `test-support`.
#[cfg(test)]
#[cfg(feature = "test-support")]
mod budgets {
    use std::{collections::BTreeSet, fmt::Write as _};

    use lf_adapter_mcp::testing::Fixture;
    use lf_application::budget::ResponseBudget;
    use lf_domain::{
        contract::Idcc,
        date::CivilDate,
        doctrine::{
            BoiId, DoctrineDoc, DoctrineHit, DoctrineKind, DoctrinePage, Permalink, Serie,
            clean_text, publication_text,
        },
        entity::{
            Act, ArticleText, ArticleVersion, CodeArticleRef, CompanyAgreement, Convention,
            Decision, Deliberation, JorfAct, JorfArticle, OfficialSummary, ParentText, SearchHit,
            SearchPage, SectionDraft, Snippet, TextBody, Toc, TocDraft,
        },
        eu::{
            CelexId, EuDoc, EuDocId, EuLanguage, EuResourceKind, EuSearchHit, EuSearchPage,
            EuSource, EuSourceUrl,
        },
        fond::{Fond, PaginationMode},
        guidance::{
            Audience, Block, GuidanceContent, GuidanceDoc, GuidanceHit, GuidanceKind, GuidancePage,
            Inline, LegalReferences, NavigationEntry, RawLegalLink, ReverseMatchKind,
            ServicePublicUrl, SheetId, legal_references, legal_references_with_complements, render,
        },
        id::{
            AccoTextId, ArticleId, CnilTextId, DecisionId, DocumentId, JorfTextId, KaliTextId,
            LegiArtiId, LegiTextId,
        },
        judilibre::{
            CaseLawDoc, CaseLawHit, CaseLawMention, CaseLawPage, Court, DecisionPart, JudilibreId,
            RelatedDecision, ZoneSpan, Zones,
        },
        status::LegalStatus,
        text::LongText,
    };
    use rmcp::model::{CallToolRequestParams, CallToolResult};
    use serde_json::{Value, json};

    const CAP: usize = ResponseBudget::HARD_CAP_CHARS;
    const TARGET: usize = ResponseBudget::ESTIMATE_TARGET_CHARS;

    /// Note de repli de la vue, quand l'estimation de l'application a été prise en défaut
    /// (`views/search.rs`).
    const FURTHER_NOTE: &str = "Further snippets and details were removed";

    // ---- données synthétiques ------------------------------------------------------------------

    /// Sept caractères qui coûtent treize caractères de JSON : trois guillemets et trois antislash
    /// (deux chacun), et un émoji hors BMP (un seul caractère, mais quatre octets en UTF-8).
    const NASTY: &str = "\"\\\"\\\"\\\u{1F600}";

    /// Un texte riche en échappements de `chars` caractères exactement (un seul mot).
    fn nasty(chars: usize) -> String {
        NASTY.chars().cycle().take(chars).collect()
    }

    /// `paragraphs` paragraphes de [`NASTY`] : 8 caractères canoniques pour 15 de JSON.
    fn nasty_paragraphs(paragraphs: usize) -> String {
        vec![NASTY; paragraphs].join("\n")
    }

    /// `paragraphs` paragraphes de 99 émojis hors BMP : 100 caractères pour 400 octets.
    fn emoji_paragraphs(paragraphs: usize) -> String {
        vec!["\u{1F600}".repeat(99); paragraphs].join("\n")
    }

    /// `sentences` phrases de 74 caractères, en un seul paragraphe.
    fn prose(sentences: usize) -> String {
        "Considérant que l'article L. 1-1 du code civil prévoit une règle précise. "
            .repeat(sentences)
    }

    /// Un titre long et sans échappement, d'environ 340 caractères.
    fn long_title(n: u32) -> String {
        let body = "Des dispositions générales relatives à l'organisation du service public.";
        format!("Titre {n} - {}", [body; 5].join(" "))
    }

    /// Ce que pèserait le contenu extrême, sans aucune dégradation : caractères et octets de son
    /// JSON compact.
    #[derive(Debug, Clone, Copy)]
    struct Raw {
        chars: usize,
        bytes: usize,
    }

    impl Raw {
        /// Le coût des chaînes `parts` sérialisées en JSON (guillemets et échappements compris).
        fn of<'a>(parts: impl IntoIterator<Item = &'a str>) -> Self {
            let mut raw = Self { chars: 0, bytes: 0 };
            for part in parts {
                let json = serde_json::to_string(part).unwrap();
                raw.chars += json.chars().count();
                raw.bytes += json.len();
            }
            raw
        }

        /// Plus le JSON fixe de `hits` résultats (clés, `kind`, `id`, `date`, `nature`, `etat`,
        /// `source_url`).
        fn with_hits(self, hits: usize) -> Self {
            self.with_each(hits, HIT_FIXED_CHARS)
        }

        /// Plus `count` fois `each` caractères de JSON fixe.
        fn with_each(self, count: usize, each: usize) -> Self {
            let fixed = count * each;
            Self { chars: self.chars + fixed, bytes: self.bytes + fixed }
        }

        fn plus(self, other: Self) -> Self {
            Self { chars: self.chars + other.chars, bytes: self.bytes + other.bytes }
        }
    }

    /// JSON d'un résultat de recherche hors citation et extrait, arrondi bas (environ 200).
    const HIT_FIXED_CHARS: usize = 190;

    /// Le caractère extrême d'un cas, vérifié avant toute autre chose : un cas qui ne l'est pas ne
    /// prouverait rien.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Extreme {
        /// Sans dégradation, la réponse dépasserait le plafond (en caractères de JSON).
        OverTheCap,
        /// Sous le plafond en caractères, au-dessus en octets : la mesure compte des caractères.
        OverTheCapInBytesOnly,
        /// Un appel ordinaire du harnais (couverture) : rien à prouver sur l'extrême.
        Ordinary,
    }

    // ---- appels et mesures ---------------------------------------------------------------------

    async fn call(fixture: &Fixture, tool: &str, arguments: &Value) -> CallToolResult {
        let client = fixture.connect().await;
        let mut params = CallToolRequestParams::new(tool.to_owned());
        params.arguments = arguments.as_object().cloned();
        client.call_tool(params).await.unwrap()
    }

    fn compact_chars(value: &Value) -> usize {
        serde_json::to_string(value).unwrap().chars().count()
    }

    /// Ce qu'un appel a rendu.
    struct Observed {
        /// Le message d'une erreur en bande (`[code] message`).
        error: Option<String>,
        /// Le `structuredContent` d'une réponse réussie.
        value: Value,
        /// Caractères du JSON compact de `value` (0 pour une erreur).
        chars: usize,
    }

    impl Observed {
        fn of(result: &CallToolResult) -> Self {
            let text = &result.content[0].as_text().unwrap().text;
            if result.is_error == Some(true) {
                assert!(result.structured_content.is_none(), "{text}");
                assert!(text.starts_with('['), "{text}");
                return Self { error: Some(text.clone()), value: Value::Null, chars: 0 };
            }
            let value = result.structured_content.clone().expect("a structured content");
            // Le bloc texte porte le même JSON, sous le même plafond (parité des clients sans
            // `structuredContent`).
            assert_eq!(&serde_json::from_str::<Value>(text).unwrap(), &value);
            let chars = compact_chars(&value);
            assert!(text.chars().count() <= CAP, "text block: {} characters", text.chars().count());
            Self { error: None, value, chars }
        }

        fn note(&self) -> &str {
            self.value["note"].as_str().unwrap_or("")
        }
    }

    // ---- les constructeurs d'entités -----------------------------------------------------------

    fn hit(fond: Fond, n: u32, title: &str, snippet: &str) -> SearchHit {
        let id = DocumentId::parse(&format!("{}{n:012}", fond.hit_prefix())).unwrap();
        SearchHit {
            title: Some(title.to_owned()),
            date: CivilDate::new(2024, 1, 2),
            nature: Some("ARRET".to_owned()),
            snippet: Snippet::new(snippet),
            ..SearchHit::new(fond, id, None).unwrap()
        }
    }

    fn page(fond: Fond, hits: Vec<SearchHit>) -> SearchPage {
        SearchPage::new(fond, "bail", Some(5_000), None, hits, 0, PaginationMode::Defaut)
    }

    /// Cent résultats JURI : leurs titres (`title(n)`) et leurs extraits de 280 caractères.
    fn juri_page(hits: u32, title: impl Fn(u32) -> String, snippet: &str) -> (SearchPage, Raw) {
        let hits: Vec<SearchHit> =
            (1..=hits).map(|n| hit(Fond::Juri, n, &title(n), snippet)).collect();
        let raw = Raw::of(hits.iter().flat_map(|hit| {
            [hit.title.as_deref().unwrap_or(""), hit.snippet.as_ref().map_or("", Snippet::as_str)]
        }))
        .with_hits(hits.len());
        (page(Fond::Juri, hits), raw)
    }

    const ARTICLE_ID: &str = "LEGIARTI000006419288";

    fn article(text: &str) -> ArticleText {
        ArticleText {
            article_id: ArticleId::parse(ARTICLE_ID).unwrap(),
            num: Some("9".to_owned()),
            etat: LegalStatus::parse("VIGUEUR"),
            code_title: Some("Code civil".to_owned()),
            parent: Some(ParentText::new(
                DocumentId::parse("LEGITEXT000006070721").unwrap(),
                Some("CODE"),
            )),
            path: vec!["Livre Ier : Des personnes".to_owned()],
            full_sections_titre: None,
            date_debut: CivilDate::new(1970, 7, 19),
            date_fin: None,
            text: LongText::from_plain(text).unwrap(),
            nota: None,
        }
    }

    const DECISION_ID: &str = "CONSTEXT000052555275";

    fn decision(text: &str, summary: OfficialSummary) -> Decision {
        Decision {
            decision_id: DecisionId::parse(DECISION_ID).unwrap(),
            ecli: None,
            num: Some("2025-1173".to_owned()),
            juridiction: Some("Conseil constitutionnel".to_owned()),
            formation: None,
            solution: Some("Conformité".to_owned()),
            numero_affaire: Vec::new(),
            date_texte: CivilDate::new(2025, 11, 7),
            nature: Some("QPC".to_owned()),
            title: Some("Décision 2025-1173 QPC - 07 novembre 2025".to_owned()),
            text: LongText::from_plain(text).unwrap(),
            official_summary: summary,
            cited_case_law: None,
            applied_texts: vec![],
        }
    }

    const DELIBERATION_ID: &str = "CNILTEXT000053352643";

    fn deliberation(text: &str) -> Deliberation {
        Deliberation {
            deliberation_id: CnilTextId::parse(DELIBERATION_ID).unwrap(),
            num: Some("SAN-2026-002".to_owned()),
            nature: Some("Délibération".to_owned()),
            nature_delib: Some("Sanction".to_owned()),
            etat: LegalStatus::parse("VIGUEUR"),
            date_texte: CivilDate::new(2026, 1, 8),
            date_publication: CivilDate::new(2026, 1, 14),
            title: Some("Délibération SAN-2026-002 du 8 janvier 2026".to_owned()),
            title_long: None,
            text: LongText::from_plain(text).unwrap(),
        }
    }

    const ACT_ID: &str = "LEGITEXT000033205014";
    const CONVENTION_ID: &str = "KALITEXT000049878950";

    /// `entries` sections de table des matières, de titres `title(n)` ; rend aussi leur coût brut.
    fn toc(prefix: &str, entries: u32, title: impl Fn(u32) -> String) -> (Toc, Raw) {
        let titles: Vec<String> = (1..=entries).map(title).collect();
        let sections = titles
            .iter()
            .zip(1..=entries)
            .map(|(title, n)| SectionDraft {
                id: Some(format!("{prefix}{n:012}")),
                title: Some(title.clone()),
                ..SectionDraft::default()
            })
            .collect();
        let toc = Toc::build(TocDraft { sections, articles: Vec::new() }).unwrap();
        (toc, Raw::of(titles.iter().map(String::as_str)))
    }

    fn act(toc: Toc) -> Act {
        Act {
            text_id: LegiTextId::parse(ACT_ID).unwrap(),
            body: TextBody {
                title: Some("LOI n° 2016-1321 du 7 octobre 2016".to_owned()),
                nature: Some("LOI".to_owned()),
                etat: LegalStatus::parse("VIGUEUR"),
                toc,
                ..TextBody::default()
            },
        }
    }

    fn convention(toc: Toc) -> Convention {
        Convention {
            text_id: KaliTextId::parse(CONVENTION_ID).unwrap(),
            body: TextBody {
                title: Some("Annexe IX - Stipulations spécifiques".to_owned()),
                etat: LegalStatus::parse("VIGUEUR_ETEN"),
                toc,
                ..TextBody::default()
            },
            idcc: Idcc::parse("2121"),
            container_title: Some("Convention collective nationale de l'édition".to_owned()),
            container_id: Some("KALICONT000005635096".to_owned()),
            bulletin: Some("BO n°2024-20".to_owned()),
        }
    }

    const BOI_ID: &str = "BOI-ENR-DMTG-10-50-20";

    /// Le permalien de la publication `n` de [`BOI_ID`].
    fn bofip_link(n: u32) -> Permalink {
        let raw = format!(
            "https://bofip.impots.gouv.fr/bofip/{n}-PGP.html/identifiant={BOI_ID}-20230524"
        );
        Permalink::parse(&raw).unwrap()
    }

    /// Un résultat de recherche du BOFiP : la publication `n`, de titre `title`.
    fn bofip_hit(n: u32, title: &str) -> DoctrineHit {
        let link = bofip_link(n);
        DoctrineHit {
            id: BoiId::parse(BOI_ID).unwrap(),
            publication_id: link.publication_id,
            title: title.to_owned(),
            kind: DoctrineKind::Doctrine,
            serie: Some(Serie::parse("ENR").unwrap()),
            valid_from: CivilDate::new(2023, 5, 24),
            source_url: link.url,
        }
    }

    /// Une page de `count` résultats du BOFiP et le coût brut de leurs titres.
    fn bofip_page(count: u32, title: impl Fn(u32) -> String) -> (DoctrinePage, Raw) {
        let titles: Vec<String> = (1..=count).map(title).collect();
        let raw = Raw::of(titles.iter().map(String::as_str));
        let hits = (1..=count).zip(&titles).map(|(n, title)| bofip_hit(n, title)).collect();
        (DoctrinePage { total: u64::from(count), hits }, raw)
    }

    /// La publication `n` du BOFiP, de titre `title` et de texte `text`.
    fn bofip_doc(n: u32, title: &str, text: &str) -> DoctrineDoc {
        let link = bofip_link(n);
        DoctrineDoc {
            id: BoiId::parse(BOI_ID).unwrap(),
            publication_id: link.publication_id,
            title: title.to_owned(),
            kind: DoctrineKind::Doctrine,
            serie: Some(Serie::parse("ENR").unwrap()),
            division: Some("DMTG".to_owned()),
            valid_from: CivilDate::new(2023, 5, 24),
            valid_to: None,
            source_url: link.url,
            text: clean_text(text).unwrap().0,
            versions: Vec::new(),
        }
    }

    /// Les publications d'une réponse réelle du portail du BOFiP (`name`, enregistrée pour
    /// `lf-adapter-bofip`), lues comme cet adapter les lit : le texte vient du champ HTML, le
    /// champ brut le garde (ADR-0030). Aucun repli n'est admis sur ces réponses.
    ///
    /// Reprise réduite de `mapping::doc` de l'adapter, que ce crate ne peut pas prendre en
    /// dépendance : seul le texte est fidèle, la nature et la série sont fixées ici.
    fn real_bofip_docs(name: &str) -> Vec<DoctrineDoc> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lf-adapter-bofip/tests/fixtures")
            .join(name);
        let body: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let records = body["results"].as_array().unwrap();
        records
            .iter()
            .map(|record| {
                let link = Permalink::parse(record["permalien"].as_str().unwrap()).unwrap();
                let read =
                    publication_text(record["contenu_html"].as_str(), record["contenu"].as_str())
                        .unwrap();
                assert!(!read.fell_back, "{name}");
                DoctrineDoc {
                    id: BoiId::parse(record["identifiant_juridique"].as_str().unwrap()).unwrap(),
                    publication_id: link.publication_id,
                    title: record["titre"].as_str().unwrap().to_owned(),
                    kind: DoctrineKind::Doctrine,
                    serie: None,
                    division: None,
                    valid_from: record["debut_de_validite"]
                        .as_str()
                        .and_then(|date| CivilDate::parse(date).ok()),
                    valid_to: None,
                    source_url: link.url,
                    text: read.text,
                    versions: Vec::new(),
                }
            })
            .collect()
    }

    /// La fiche ou le dossier `raw` de Particuliers.
    fn sheet_id(raw: &str) -> SheetId {
        SheetId::parse(raw).unwrap()
    }

    /// Un résultat de Service-Public : la fiche `F{n}` de Particuliers, de titre `title`, placée
    /// sous les trois intitulés `path`.
    fn guidance_hit(n: u32, title: &str, path: &[String]) -> GuidanceHit {
        let id = sheet_id(&format!("F{n}"));
        GuidanceHit {
            source_url: ServicePublicUrl::read(None, Audience::Particuliers, &id),
            audience: Audience::Particuliers,
            id,
            kind: GuidanceKind::Sheet,
            title: title.to_owned(),
            path: path.to_vec(),
            updated: CivilDate::new(2026, 4, 1),
            match_kind: None,
            matched_range: None,
        }
    }

    /// Une page de 50 résultats de Service-Public (le plus que permet `page_size`), la réponse du
    /// port qui la porte, et le coût brut de ses titres et chemins.
    fn guidance_page(
        title: impl Fn(u32) -> String,
        path: &[String],
    ) -> (lf_application::ports::GuidanceFound, Raw) {
        let titles: Vec<String> = (1..=50).map(title).collect();
        let parts = titles
            .iter()
            .map(String::as_str)
            .chain(std::iter::repeat_n(path.iter().map(String::as_str), 50).flatten());
        let raw = Raw::of(parts).with_each(50, GUIDANCE_HIT_FIXED_CHARS);
        let hits = (1..=50).zip(&titles).map(|(n, title)| guidance_hit(n, title, path)).collect();
        let page = GuidancePage { total: 50, hits };
        (lf_application::ports::GuidanceFound { page, files: Vec::new() }, raw)
    }

    /// JSON d'un résultat de Service-Public hors titre et chemin, arrondi bas (environ 170).
    const GUIDANCE_HIT_FIXED_CHARS: usize = 150;

    /// La fiche F1437 de Particuliers : le texte `text`, un paragraphe par ligne, et les
    /// références `references`.
    fn guidance_sheet(text: &str, references: LegalReferences) -> GuidanceDoc {
        let id = sheet_id("F1437");
        let blocks: Vec<Block> = text
            .lines()
            .map(|line| Block::Paragraph(vec![Inline::Text(line.to_owned())]))
            .collect();
        GuidanceDoc {
            source_url: ServicePublicUrl::read(None, Audience::Particuliers, &id),
            id,
            audience: Audience::Particuliers,
            sheet_type: Some("Fiche d'information".to_owned()),
            title: "Solde bancaire insaisissable (SBI)".to_owned(),
            description: Some("Somme laissée sur le compte.".to_owned()),
            theme: Some("Argent".to_owned()),
            path: vec!["Justice".to_owned(), "Saisies et recouvrements".to_owned()],
            updated: CivilDate::new(2026, 4, 1),
            content: GuidanceContent::Sheet { text: render(&blocks).unwrap(), references },
        }
    }

    /// La lecture d'une fiche, telle que le port la rend : la page et son archive, sans date.
    fn guidance_read(doc: GuidanceDoc) -> lf_application::ports::GuidanceRead {
        let file =
            lf_application::ports::ArchiveFile { audience: doc.audience, last_modified: None };
        lf_application::ports::GuidanceRead { doc, file }
    }

    /// Les `max_chars` premiers caractères du texte de `doc` : la fenêtre lue sans dégrader.
    fn guidance_window_of(doc: &GuidanceDoc, max_chars: usize) -> String {
        doc.text().unwrap().as_str().chars().take(max_chars).collect()
    }

    /// `count` références à des articles de Légifrance distincts, au titre de 1 000 caractères.
    fn long_references(count: u32) -> (Vec<(String, String)>, LegalReferences) {
        let links: Vec<(String, String)> = (1..=count)
            .map(|n| {
                let title = format!("{n} {}", "x".repeat(995));
                let url =
                    format!("https://www.legifrance.gouv.fr/codes/article_lc/LEGIARTI{n:012}");
                (title, url)
            })
            .collect();
        let references =
            legal_references(links.iter().map(|(title, url)| (Some(title.as_str()), url.as_str())));
        (links, references)
    }

    /// Les titres raccourcis d'une page du BOFiP : 120 caractères, `…` compris.
    fn shortened_titles(hits: &[Value]) -> usize {
        hits.iter()
            .filter(|hit| {
                let title = hit["title"].as_str().unwrap();
                title.ends_with('…') && title.chars().count() == 120
            })
            .count()
    }

    /// Les mentions d'une décision de la cour d'appel de Paris.
    fn appeal_mention() -> CaseLawMention {
        CaseLawMention {
            court: "Cour d'appel de Paris".to_owned(),
            chamber: Some("Pôle 3 - Chambre 1".to_owned()),
            formation: None,
            date: "2023-01-18".to_owned(),
        }
    }

    /// Un résultat de Judilibre de cour d'appel, numéroté `n`, au sommaire `summary`.
    fn case_law_hit(n: u32, summary: String) -> CaseLawHit {
        CaseLawHit {
            id: JudilibreId::parse(&format!("{n:024x}")).unwrap(),
            jurisdiction: Court::Appeal,
            mention: appeal_mention(),
            number: Some("20/17369".to_owned()),
            ecli: None,
            solution: Some("Infirmation".to_owned()),
            publication: None,
            summary: Some(summary),
            excerpt: None,
            themes: vec!["Donation".to_owned()],
        }
    }

    /// Une page de 50 résultats de Judilibre (le plus que permet `page_size`) et le coût brut de
    /// leurs sommaires.
    fn case_law_page(summary: impl Fn(u32) -> String) -> (CaseLawPage, Raw) {
        let summaries: Vec<String> = (1..=50).map(summary).collect();
        let raw =
            Raw::of(summaries.iter().map(String::as_str)).with_each(50, CASE_LAW_HIT_FIXED_CHARS);
        let hits = (1..=50).zip(summaries).map(|(n, summary)| case_law_hit(n, summary)).collect();
        (CaseLawPage { total: 1_000, hits, relaxed: false }, raw)
    }

    /// JSON d'un résultat de Judilibre hors sommaire, arrondi bas (environ 280).
    const CASE_LAW_HIT_FIXED_CHARS: usize = 250;

    /// Une décision de Judilibre : le texte `text`, sans zones, avec les visas et rapprochements
    /// donnés.
    fn case_law_doc(text: String, visa: Vec<String>, related: Vec<RelatedDecision>) -> CaseLawDoc {
        CaseLawDoc {
            id: JudilibreId::parse("63c8eefddc5b777c90992fd8").unwrap(),
            jurisdiction: Court::Appeal,
            mention: appeal_mention(),
            number: Some("20/17369".to_owned()),
            ecli: None,
            solution: Some("Infirmation".to_owned()),
            publication: None,
            themes: Vec::new(),
            summary: None,
            text,
            zones: Zones::default(),
            visa,
            related,
            contested: None,
            updated: None,
            partial: false,
            to_be_deleted: false,
        }
    }

    /// Les sommaires raccourcis d'une page de Judilibre : 300 caractères, `…` compris.
    fn shortened_summaries(hits: &[Value]) -> usize {
        hits.iter()
            .filter(|hit| {
                let summary = hit["summary"].as_str().unwrap();
                summary.ends_with('…') && summary.chars().count() == 300
            })
            .count()
    }

    // ---- les cas -------------------------------------------------------------------------------

    /// Un appel extrême : la donnée programmée dans le corpus factice, l'appel, ce qu'on y attend.
    struct Case {
        name: &'static str,
        tool: &'static str,
        arguments: Value,
        extreme: Extreme,
        /// Programme le corpus et rend le coût brut du contenu extrême.
        setup: fn(&Fixture) -> Raw,
        /// Contrôles propres au cas ; rend ce qui reste de la réponse, pour `case_report`.
        check: fn(&Observed) -> Value,
    }

    /// Les cent résultats gardent un identifiant et une citation : 05 §6.4, « jamais un résultat ».
    fn hits_of(observed: &Observed) -> &Vec<Value> {
        observed.value["hits"].as_array().expect("a hits list")
    }

    fn hits_with_snippet(hits: &[Value]) -> usize {
        hits.iter().filter(|hit| hit.get("snippet").is_some()).count()
    }

    /// Les extraits retirés le sont en partant du dernier résultat, sans trou (05 §6.4, point 2).
    fn snippets_go_from_the_end(hits: &[Value]) {
        let kept = hits_with_snippet(hits);
        assert!(hits[..kept].iter().all(|hit| hit.get("snippet").is_some()));
        assert!(hits[kept..].iter().all(|hit| hit.get("snippet").is_none()));
    }

    fn arguments_of_search(fond: &str) -> Value {
        json!({"query": "bail", "fond": fond, "page_size": 100})
    }

    #[expect(
        clippy::too_many_lines,
        reason = "la table des combinaisons extrêmes de 05 §6.4, un cas par entrée"
    )]
    fn cases() -> Vec<Case> {
        vec![
            // ---- fr_search --------------------------------------------------------------------
            Case {
                name: "search_100_hits_with_snippets",
                tool: "fr_search",
                arguments: arguments_of_search("JURI"),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (page, raw) = juri_page(
                        100,
                        |n| format!("Cour de cassation, chambre civile 1, {n}"),
                        &"mot ".repeat(70),
                    );
                    fixture.corpus.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 100, "aucun résultat n'est retiré");
                    snippets_go_from_the_end(hits);
                    let kept = hits_with_snippet(hits);
                    // L'estimation compte le JSON de la vue : les derniers extraits partent, les
                    // premiers survivent. Ce que la note annonce est exactement ce qui a été retiré.
                    assert!(kept < 100, "{kept}");
                    assert!(
                        observed.note().starts_with(&format!(
                            "Snippets were removed from the last {} hits",
                            100 - kept
                        )),
                        "{}",
                        observed.note()
                    );
                    assert!(!observed.note().contains(FURTHER_NOTE), "{}", observed.note());
                    assert!(observed.chars <= TARGET + 3_000, "{}", observed.chars);
                    json!({"hits": hits.len(), "snippets_kept": kept})
                },
            },
            Case {
                name: "search_100_hits_with_1000_char_citations",
                tool: "fr_search",
                arguments: arguments_of_search("JURI"),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (page, raw) =
                        juri_page(100, |n| format!("{n} {}", "x".repeat(997)), &"mot ".repeat(70));
                    fixture.corpus.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    // 100 citations de 1 000 caractères ne tiennent pas : la page est refusée avec la
                    // `page_size` qui tient (05 §6.4, point 4), jamais tronquée en silence.
                    let message = observed.error.as_deref().expect("a refusal");
                    assert!(message.starts_with("[invalid_arg] page_size=100 would exceed"));
                    let suggested = suggested_page_size(message);
                    assert!((1..100).contains(&suggested), "{message}");
                    json!({"refused": true, "suggested_page_size": suggested})
                },
            },
            Case {
                name: "search_100_hits_with_escape_rich_citations",
                tool: "fr_search",
                arguments: arguments_of_search("JURI"),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (page, raw) = juri_page(100, |_| nasty(300), &nasty(280));
                    fixture.corpus.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    // La longueur écrite en JSON (guillemets et antislash doublés) est comptée
                    // exactement : la page est refusée, avec la `page_size` qui tient, avant toute
                    // mesure de la vue.
                    let message = observed.error.as_deref().expect("a refusal");
                    assert!(message.starts_with("[invalid_arg] page_size=100 would exceed"));
                    let suggested = suggested_page_size(message);
                    assert!((1..100).contains(&suggested), "{message}");
                    json!({"refused": true, "suggested_page_size": suggested})
                },
            },
            Case {
                name: "search_100_hits_with_escape_rich_citations_that_fit",
                tool: "fr_search",
                arguments: arguments_of_search("JURI"),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (page, raw) = juri_page(100, |_| nasty(150), &nasty(280));
                    fixture.corpus.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    // Le titre est dans la citation, donc omis par la vue et non compté : les cent
                    // résultats tiennent, sans extrait ; l'estimation exacte n'a pas besoin du
                    // repli de la vue.
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 100);
                    snippets_go_from_the_end(hits);
                    assert!(!observed.note().contains(FURTHER_NOTE), "{}", observed.note());
                    assert!(observed.chars <= TARGET, "{}", observed.chars);
                    json!({"hits": hits.len(), "snippets_kept": hits_with_snippet(hits)})
                },
            },
            Case {
                name: "search_30_hits_with_non_bmp_citations",
                tool: "fr_search",
                arguments: json!({"query": "bail", "fond": "JURI", "page_size": 30}),
                extreme: Extreme::OverTheCapInBytesOnly,
                setup: |fixture| {
                    let (page, raw) = juri_page(30, |_| "\u{1F600}".repeat(380), "");
                    fixture.corpus.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    // 30 × 380 émojis : 45 600 octets de citations pour 11 400 caractères. La mesure
                    // compte des caractères : rien n'est retiré.
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 30);
                    assert!(observed.value.get("note").is_none(), "{}", observed.note());
                    let bytes = serde_json::to_string(&observed.value).unwrap().len();
                    assert!(observed.chars <= CAP && bytes > CAP, "{} {bytes}", observed.chars);
                    json!({"hits": hits.len(), "note": false})
                },
            },
            Case {
                name: "search_code_100_hits_with_article_lists",
                tool: "fr_search",
                arguments: arguments_of_search("CODE"),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let hits: Vec<SearchHit> = (1..=100)
                        .map(|n| {
                            let articles = (1..=10)
                                .map(|k| {
                                    CodeArticleRef::new(
                                        ArticleId::parse(&format!("LEGIARTI{:012}", n * 100 + k))
                                            .unwrap(),
                                        Some(format!("L. {n}-{k}")),
                                        &"mot ".repeat(70),
                                    )
                                })
                                .collect();
                            SearchHit {
                                articles,
                                nature: Some("CODE".to_owned()),
                                ..hit(Fond::Code, n, &format!("Code du travail {n}"), "")
                            }
                        })
                        .collect();
                    let raw = Raw::of(hits.iter().flat_map(|hit| {
                        hit.articles.iter().map(|a| a.snippet.as_ref().map_or("", Snippet::as_str))
                    }))
                    .with_hits(hits.len());
                    fixture.corpus.push_search(Ok(page(Fond::Code, hits)));
                    raw
                },
                check: |observed| {
                    // Les extraits des articles (280 000 caractères) sont retirés d'abord, puis les
                    // listes d'articles elles-mêmes (05 §6.4) : la page tient alors, et la note dit
                    // les deux retraits. Aucun résultat n'est perdu.
                    assert!(observed.error.is_none(), "{:?}", observed.error);
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 100);
                    let lists = hits.iter().filter(|hit| hit.get("articles").is_some()).count();
                    // Les listes retirées le sont en partant du dernier résultat, sans trou.
                    assert!(hits[..lists].iter().all(|hit| hit.get("articles").is_some()));
                    assert!(hits[lists..].iter().all(|hit| hit.get("articles").is_none()));
                    let articles = hits[0]["articles"].as_array().expect("the first list is kept");
                    assert!(articles.iter().all(|article| article.get("snippet").is_none()));
                    let note = observed.note();
                    assert!(
                        note.starts_with("Snippets were removed from the last 100 hits"),
                        "{note}"
                    );
                    let removed = format!("removed from the last {} hits", 100 - lists);
                    assert!(note.contains(&removed), "{note}");
                    json!({"hits": hits.len(), "snippets_kept": 0, "article_lists_kept": lists})
                },
            },
            // ---- fr_search_all ----------------------------------------------------------------
            Case {
                name: "search_all_8_fonds_x_10_hits",
                tool: "fr_search_all",
                arguments: json!({
                    "query": "bail",
                    "fonds": ["LODA", "CODE", "JURI", "CONSTIT", "CETAT", "CNIL", "KALI", "ACCO"],
                    "per_fond": 10
                }),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let mut raw = Raw { chars: 0, bytes: 0 };
                    for fond in [
                        Fond::Loda,
                        Fond::Code,
                        Fond::Juri,
                        Fond::Constit,
                        Fond::Cetat,
                        Fond::Cnil,
                        Fond::Kali,
                        Fond::Acco,
                    ] {
                        let hits: Vec<SearchHit> = (1..=10)
                            .map(|n| hit(fond, n, &long_title(n), &"mot ".repeat(70)))
                            .collect();
                        let part = Raw::of(hits.iter().flat_map(|hit| {
                            [
                                hit.title.as_deref().unwrap_or(""),
                                hit.snippet.as_ref().map_or("", Snippet::as_str),
                            ]
                        }))
                        .with_hits(hits.len());
                        raw = raw.plus(part);
                        fixture.corpus.push_search(Ok(page(fond, hits)));
                    }
                    raw
                },
                check: search_all_groups,
            },
            Case {
                name: "search_all_8_fonds_x_10_hits_escape_rich",
                tool: "fr_search_all",
                arguments: json!({
                    "query": "bail",
                    "fonds": ["LODA", "CODE", "JURI", "CONSTIT", "CETAT", "CNIL", "KALI", "ACCO"],
                    "per_fond": 10
                }),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let mut raw = Raw { chars: 0, bytes: 0 };
                    for fond in [
                        Fond::Loda,
                        Fond::Code,
                        Fond::Juri,
                        Fond::Constit,
                        Fond::Cetat,
                        Fond::Cnil,
                        Fond::Kali,
                        Fond::Acco,
                    ] {
                        let hits: Vec<SearchHit> =
                            (1..=10).map(|n| hit(fond, n, &nasty(150), &nasty(280))).collect();
                        let part = Raw::of(hits.iter().flat_map(|hit| {
                            [
                                hit.title.as_deref().unwrap_or(""),
                                hit.snippet.as_ref().map_or("", Snippet::as_str),
                            ]
                        }))
                        .with_hits(hits.len());
                        raw = raw.plus(part);
                        fixture.corpus.push_search(Ok(page(fond, hits)));
                    }
                    raw
                },
                check: search_all_groups,
            },
            Case {
                name: "search_all_5_fonds_x_10_hits_typical",
                tool: "fr_search_all",
                arguments: json!({"query": "bail", "per_fond": 10}),
                extreme: Extreme::Ordinary,
                setup: |fixture| {
                    for fond in DEFAULT_FONDS {
                        fixture.corpus.push_search(Ok(typical_page(fond, 10)));
                    }
                    Raw { chars: 0, bytes: 0 }
                },
                check: |observed| {
                    let hits = all_hits_of(observed);
                    assert_eq!(hits.len(), 50);
                    let kept = hits.iter().filter(|hit| has_a_snippet(hit)).count();
                    assert_eq!(kept, 50, "tous les extraits restent");
                    assert!(observed.value.get("note").is_none(), "{}", observed.note());
                    assert!(observed.chars <= TARGET, "{}", observed.chars);
                    json!({"groups": 5, "hits": hits.len(), "snippets_kept": kept})
                },
            },
            // ---- fr_get_act et fr_get_convention ----------------------------------------------
            Case {
                name: "act_500_toc_entries_with_long_titles",
                tool: "fr_get_act",
                arguments: json!({"text_id": ACT_ID, "toc_limit": 500}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (toc, raw) = toc("LEGISCTA", 500, long_title);
                    fixture.corpus.push_get_act(Ok(act(toc)));
                    raw
                },
                check: |observed| toc_page(observed, 500),
            },
            Case {
                name: "act_500_toc_entries_with_escape_rich_titles",
                tool: "fr_get_act",
                arguments: json!({"text_id": ACT_ID, "toc_limit": 500}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (toc, raw) = toc("LEGISCTA", 500, |_| nasty(300));
                    fixture.corpus.push_get_act(Ok(act(toc)));
                    raw
                },
                check: |observed| toc_page(observed, 500),
            },
            Case {
                name: "convention_500_toc_entries_with_long_titles",
                tool: "fr_get_convention",
                arguments: json!({"convention_id": CONVENTION_ID, "toc_limit": 500}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (toc, raw) = toc("KALISCTA", 500, long_title);
                    fixture.corpus.push_get_convention(Ok(convention(toc)));
                    raw
                },
                check: |observed| toc_page(observed, 500),
            },
            Case {
                name: "convention_500_toc_entries_with_escape_rich_titles",
                tool: "fr_get_convention",
                arguments: json!({"convention_id": CONVENTION_ID, "toc_limit": 500}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (toc, raw) = toc("KALISCTA", 500, |_| nasty(300));
                    fixture.corpus.push_get_convention(Ok(convention(toc)));
                    raw
                },
                check: |observed| toc_page(observed, 500),
            },
            // ---- fr_get_text ------------------------------------------------------------------
            Case {
                name: "text_40000_char_escape_rich_window",
                tool: "fr_get_text",
                arguments: json!({"article_id": ARTICLE_ID, "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let text = nasty_paragraphs(6_500);
                    let raw = Raw::of([window_of(&text, 40_000).as_str()]);
                    fixture.corpus.push_get_article(Ok(article(&text)));
                    raw
                },
                check: reading_window,
            },
            Case {
                name: "text_40000_char_non_bmp_window",
                tool: "fr_get_text",
                arguments: json!({"article_id": ARTICLE_ID, "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCapInBytesOnly,
                setup: |fixture| {
                    let text = emoji_paragraphs(600);
                    let raw = Raw::of([window_of(&text, 40_000).as_str()]);
                    fixture.corpus.push_get_article(Ok(article(&text)));
                    raw
                },
                check: |observed| {
                    // 40 000 émojis : 160 000 octets, mais 40 000 caractères : la fenêtre demandée
                    // tient entière, sans note de dégradation.
                    let text = observed.value["text"].as_str().unwrap();
                    assert!(text.chars().count() >= 20_000, "{}", text.chars().count());
                    assert!(observed.value.get("note").is_none());
                    json!({"window_chars": text.chars().count()})
                },
            },
            Case {
                name: "text_40000_char_prose_window",
                tool: "fr_get_text",
                arguments: json!({"article_id": ARTICLE_ID, "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::Ordinary,
                setup: |fixture| {
                    fixture.corpus.push_get_article(Ok(article(&prose(600))));
                    Raw { chars: 0, bytes: 0 }
                },
                check: |observed| {
                    let text = observed.value["text"].as_str().unwrap();
                    assert!(text.chars().count() >= 20_000, "{}", text.chars().count());
                    json!({"window_chars_at_least_half_of_max_chars": true})
                },
            },
            Case {
                name: "text_focus_escape_rich_passages",
                tool: "fr_get_text",
                arguments: json!({
                    "article_id": ARTICLE_ID,
                    "focus": "règle",
                    "passages": 10,
                    "max_chars": 40_000
                }),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    // Dix paragraphes qui contiennent le mot cherché, de 5 000 caractères chacun.
                    let paragraph = format!("règle {}", nasty(4_994));
                    let text = vec![paragraph; 10].join("\n");
                    let raw = Raw::of([text.as_str()]);
                    fixture.corpus.push_get_article(Ok(article(&text)));
                    raw
                },
                check: |observed| {
                    let passages = observed.value["passages"].as_array().expect("passages");
                    assert!(!passages.is_empty() && passages.len() <= 10);
                    json!({"passages": passages.len()})
                },
            },
            // ---- fr_get_decision et fr_get_deliberation ---------------------------------------
            Case {
                name: "decision_40000_char_escape_rich_window",
                tool: "fr_get_decision",
                arguments: json!({"decision_id": DECISION_ID, "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let text = nasty_paragraphs(6_500);
                    let raw = Raw::of([window_of(&text, 40_000).as_str()]);
                    fixture
                        .corpus
                        .push_get_decision(Ok(decision(&text, OfficialSummary::default())));
                    raw
                },
                check: reading_window,
            },
            Case {
                name: "decision_with_a_huge_official_summary",
                tool: "fr_get_decision",
                arguments: json!({"decision_id": DECISION_ID}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let long = nasty(3_000);
                    let analyses: Vec<String> = (0..40).map(|_| long.clone()).collect();
                    let raw = Raw::of(analyses.iter().map(String::as_str));
                    let summary = OfficialSummary::new(analyses, [""; 0]);
                    fixture.corpus.push_get_decision(Ok(decision(&prose(2_000), summary)));
                    raw
                },
                check: |observed| {
                    // Le résumé rendu tient en 1 200 caractères au plus, quelle que soit la source.
                    let summary = observed.value["summary"].as_str().expect("a summary");
                    assert!(summary.chars().count() <= 1_200, "{}", summary.chars().count());
                    json!({"summary_chars_at_most_1200": true})
                },
            },
            Case {
                name: "deliberation_40000_char_escape_rich_window",
                tool: "fr_get_deliberation",
                arguments: json!({
                    "deliberation_id": DELIBERATION_ID,
                    "detail": "full",
                    "max_chars": 40_000
                }),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let text = nasty_paragraphs(6_500);
                    let raw = Raw::of([window_of(&text, 40_000).as_str()]);
                    fixture.corpus.push_get_deliberation(Ok(deliberation(&text)));
                    raw
                },
                check: reading_window,
            },
            // ---- fr_get_company_agreement -----------------------------------------------------
            Case {
                name: "agreement_with_long_metadata",
                tool: "fr_get_company_agreement",
                arguments: json!({"agreement_id": "ACCOTEXT000053643828"}),
                extreme: Extreme::Ordinary,
                setup: |fixture| {
                    fixture.corpus.push_get_company_agreement(Ok(CompanyAgreement {
                        agreement_id: AccoTextId::parse("ACCOTEXT000053643828").unwrap(),
                        nature: Some("ACCORD".to_owned()),
                        title: Some(long_title(1)),
                        raison_sociale: Some(long_title(2)),
                        siret: Some("32862158600143".to_owned()),
                        idcc: Idcc::parse("275"),
                        code_ape: Some("5110Z".to_owned()),
                        secteur: Some(long_title(3)),
                        themes: (1..=20).map(long_title).collect(),
                        syndicats: (1..=20).map(|n| format!("Syndicat {n}")).collect(),
                        date_texte: CivilDate::new(2025, 12, 19),
                        date_effet: CivilDate::new(2025, 12, 20),
                        date_depot: CivilDate::new(2026, 2, 27),
                    }));
                    Raw { chars: 0, bytes: 0 }
                },
                check: |observed| json!({"themes": observed.value["themes"].as_array().map_or(0, Vec::len)}),
            },
            // ---- fr_diff_article --------------------------------------------------------------
            Case {
                name: "diff_500_changes_in_escape_rich_versions",
                tool: "fr_diff_article",
                arguments: json!({
                    "article_id": "LEGIARTI000000000001",
                    "date_a": "2020-01-01",
                    "date_b": "2026-01-01"
                }),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (old, new) = (changing_words('o'), changing_words('n'));
                    fixture.corpus.push_article_versions(Ok(vec![
                        version(1, (2016, 10, 9), Some((2023, 9, 8))),
                        version(2, (2023, 9, 8), None),
                    ]));
                    fixture.corpus.push_get_article(Ok(diff_article(1, &old)));
                    fixture.corpus.push_get_article(Ok(diff_article(2, &new)));
                    // 400 changements au plus, de 120 caractères de JSON chacun (`at`, `context`,
                    // `removed`, `added`) : 48 000, plus les deux versions.
                    Raw::of([old.as_str(), new.as_str()]).with_each(400, 120)
                },
                check: |observed| {
                    let hunks = observed.value["hunks"].as_array().expect("hunks");
                    assert!(hunks.len() > 50, "{}", hunks.len());
                    // Les changements retirés le sont par la fin, et `truncated` le dit (05 §5.12).
                    assert_eq!(observed.value["truncated"], true);
                    json!({"hunks": hunks.len(), "truncated": true})
                },
            },
            // ---- fr_search_bofip et fr_get_bofip ----------------------------------------------
            Case {
                name: "bofip_search_100_hits_with_1000_char_titles",
                tool: "fr_search_bofip",
                arguments: json!({"query": "donation", "page_size": 100}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (page, raw) = bofip_page(100, |n| format!("{n} {}", "x".repeat(996)));
                    fixture.doctrine.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    // Aucun résultat n'est retiré : les titres longs sont raccourcis par la fin,
                    // et la note dit exactement combien (05 §5.14).
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 100, "aucun résultat n'est retiré");
                    let shortened = shortened_titles(hits);
                    assert!((1..100).contains(&shortened), "{shortened}");
                    assert_eq!(shortened_titles(&hits[100 - shortened..]), shortened);
                    assert!(
                        observed
                            .note()
                            .starts_with(&format!("{shortened} long titles were shortened")),
                        "{}",
                        observed.note()
                    );
                    assert!(observed.chars <= TARGET, "{}", observed.chars);
                    json!({"hits": hits.len(), "titles_shortened": shortened})
                },
            },
            Case {
                name: "bofip_search_100_hits_with_escape_rich_titles",
                tool: "fr_search_bofip",
                arguments: json!({"query": "donation", "page_size": 100}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (page, raw) = bofip_page(100, |_| nasty(1_000));
                    fixture.doctrine.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    // Même raccourcis à 120 caractères, cent titres riches en échappements ne
                    // tiennent pas : la page est refusée avec la `page_size` qui tient.
                    let message = observed.error.as_deref().expect("a refusal");
                    assert!(message.starts_with("[invalid_arg] page_size=100 would exceed"));
                    let suggested = suggested_page_size(message);
                    assert!((1..100).contains(&suggested), "{message}");
                    json!({"refused": true, "suggested_page_size": suggested})
                },
            },
            Case {
                name: "bofip_get_40000_char_escape_rich_window",
                tool: "fr_get_bofip",
                arguments: json!({"id": BOI_ID, "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let text = nasty_paragraphs(6_500);
                    let raw = Raw::of([bofip_window_of(&text, 40_000).as_str()]);
                    fixture.doctrine.push_get(Ok(vec![bofip_doc(3369, "Donations", &text)]));
                    raw
                },
                check: reading_window,
            },
            Case {
                name: "bofip_get_40000_char_window_with_60_long_cited_articles",
                tool: "fr_get_bofip",
                arguments: json!({"id": BOI_ID, "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    // ADR-0032 : soixante articles du code au plus long titre en tête du texte,
                    // puis une fenêtre riche en échappements. La liste, plafonnée à 50, reste
                    // entière : seule la fenêtre raccourcit.
                    let text = format!("{}\n{}", long_cited_articles(60), nasty_paragraphs(6_500));
                    let raw = Raw::of([bofip_window_of(&text, 40_000).as_str()]);
                    fixture.doctrine.push_get(Ok(vec![bofip_doc(3369, "Donations", &text)]));
                    raw
                },
                check: |observed| {
                    let kept = reading_window(observed);
                    let cited = observed.value["cited_articles"].as_array().expect("a list");
                    assert_eq!(cited.len(), 50);
                    assert_eq!(observed.value["cited_articles_truncated"], true);
                    json!({"window": kept, "cited_articles": cited.len()})
                },
            },
            Case {
                name: "bofip_get_choice_of_10_publications_with_1000_char_titles",
                tool: "fr_get_bofip",
                arguments: json!({"id": BOI_ID}),
                extreme: Extreme::Ordinary,
                setup: |fixture| {
                    // Dix publications au plus sous un identifiant (plafond du cas d'usage), aux
                    // titres les plus longs que le domaine admette : la liste tient entière.
                    let title = "x".repeat(1_000);
                    let docs = (1..=10).map(|n| bofip_doc(n, &title, "Texte.")).collect();
                    fixture.doctrine.push_get(Ok(docs));
                    Raw { chars: 0, bytes: 0 }
                },
                check: |observed| {
                    let listed = observed.value["publications"].as_array().expect("a list");
                    assert_eq!(listed.len(), 10);
                    assert!(observed.value.get("text").is_none());
                    json!({"publications": listed.len(), "chars": observed.chars})
                },
            },
            // ---- fr_search_service_public et fr_get_service_public ------------------------------
            Case {
                name: "service_public_search_50_hits_with_1000_char_titles",
                tool: "fr_search_service_public",
                arguments: json!({"query": "logement", "page_size": 50}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let path = ["Logement", "Location", "Bail d'habitation"].map(str::to_owned);
                    let (found, raw) = guidance_page(|n| format!("{n} {}", "x".repeat(996)), &path);
                    fixture.guidance.push_search(Ok(found));
                    raw
                },
                check: |observed| {
                    // Aucun résultat n'est retiré : les titres longs sont raccourcis par la fin,
                    // et la note dit exactement combien (05 §5.16) ; les chemins restent.
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 50, "aucun résultat n'est retiré");
                    let shortened = shortened_titles(hits);
                    assert!((1..=50).contains(&shortened), "{shortened}");
                    assert_eq!(shortened_titles(&hits[50 - shortened..]), shortened);
                    assert!(hits.iter().all(|hit| hit.get("path").is_some()));
                    assert!(
                        observed
                            .note()
                            .starts_with(&format!("{shortened} long titles were shortened")),
                        "{}",
                        observed.note()
                    );
                    assert!(observed.chars <= TARGET, "{}", observed.chars);
                    json!({"hits": hits.len(), "titles_shortened": shortened})
                },
            },
            Case {
                name: "service_public_search_50_hits_with_escape_rich_titles_and_paths",
                tool: "fr_search_service_public",
                arguments: json!({"query": "logement", "page_size": 50}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    // Trois intitulés de 120 caractères riches en échappements (le plus que le
                    // menu admette) : même raccourcis, les titres ne suffisent pas, les chemins
                    // des derniers résultats sont retirés, jamais un résultat.
                    let path = [nasty(120), nasty(120), nasty(120)];
                    let (found, raw) = guidance_page(|_| nasty(1_000), &path);
                    fixture.guidance.push_search(Ok(found));
                    raw
                },
                check: |observed| {
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 50, "aucun résultat n'est retiré");
                    assert_eq!(shortened_titles(hits), 50);
                    let placed = hits.iter().filter(|hit| hit.get("path").is_some()).count();
                    assert!((1..50).contains(&placed), "{placed}");
                    // Les chemins retirés le sont en partant du dernier résultat, sans trou.
                    assert!(hits[..placed].iter().all(|hit| hit.get("path").is_some()));
                    let removed = 50 - placed;
                    assert!(
                        observed.note().contains(&format!("The paths of {removed} hits were")),
                        "{}",
                        observed.note()
                    );
                    json!({"hits": hits.len(), "titles_shortened": 50, "paths_removed": removed})
                },
            },
            Case {
                name: "service_public_get_40000_char_escape_rich_window",
                tool: "fr_get_service_public",
                arguments: json!({"id": "F1437", "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let doc = guidance_sheet(&nasty_paragraphs(6_500), LegalReferences::default());
                    let raw = Raw::of([guidance_window_of(&doc, 40_000).as_str()]);
                    fixture.guidance.push_get(Ok(guidance_read(doc)));
                    raw
                },
                check: reading_window,
            },
            Case {
                name: "service_public_get_40000_char_window_with_60_long_references",
                tool: "fr_get_service_public",
                arguments: json!({"id": "F1437", "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    // Soixante références aux titres de 1 000 caractères : la liste, plafonnée à
                    // 50, reste entière, ses derniers titres sont raccourcis pour tenir sous
                    // 20 000 caractères de métadonnées, puis la fenêtre raccourcit.
                    let (links, references) = long_references(60);
                    let doc = guidance_sheet(&nasty_paragraphs(6_500), references);
                    let titles = links.iter().take(50).map(|(title, _)| title.as_str());
                    let raw = Raw::of(titles.chain([guidance_window_of(&doc, 40_000).as_str()]));
                    fixture.guidance.push_get(Ok(guidance_read(doc)));
                    raw
                },
                check: |observed| {
                    let kept = reading_window(observed);
                    let references = observed.value["legal_references"].as_array().expect("a list");
                    assert_eq!(references.len(), 50);
                    assert_eq!(observed.value["legal_references_truncated"], true);
                    let shortened = shortened_titles(references);
                    assert!((1..50).contains(&shortened), "{shortened}");
                    assert!(
                        observed.note().contains(&format!("{shortened} long reference titles")),
                        "{}",
                        observed.note()
                    );
                    json!({"window": kept, "references": 50, "titles_shortened": shortened})
                },
            },
            Case {
                name: "service_public_get_40000_char_window_with_50_references_complements_and_50_cited_articles",
                tool: "fr_get_service_public",
                arguments: json!({"id": "F1437", "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    // Cinquante références à titres longs (chacune citant un article distinct du
                    // Code civil) + compléments de 200 caractères riches en guillemets : les 50
                    // `cited_articles` restent entiers (extraits avant dégradation), titres puis
                    // compléments se dégradent par la fin, puis la fenêtre raccourcit sous 45 000.
                    let complement = "\"".repeat(200);
                    let links: Vec<(String, String)> = (1..=50_u32)
                        .map(|n| {
                            let prefix = "x".repeat(950);
                            let title = format!("{prefix} Code civil : article {n}");
                            let url = format!(
                                "https://www.legifrance.gouv.fr/codes/section_lc/LEGITEXT000006070721/LEGISCTA{n:012}"
                            );
                            (title, url)
                        })
                        .collect();
                    let references =
                        legal_references_with_complements(links.iter().map(|(title, url)| {
                            RawLegalLink {
                                title: Some(title.as_str()),
                                complement: Some(complement.as_str()),
                                url: url.as_str(),
                            }
                        }));
                    let doc = guidance_sheet(&nasty_paragraphs(6_500), references);
                    let titles = links.iter().map(|(title, _)| title.as_str());
                    let raw = Raw::of(titles.chain([guidance_window_of(&doc, 40_000).as_str()]));
                    fixture.guidance.push_get(Ok(guidance_read(doc)));
                    raw
                },
                check: |observed| {
                    let kept = reading_window(observed);
                    let references = observed.value["legal_references"].as_array().expect("a list");
                    assert_eq!(references.len(), 50);
                    let cited = observed.value["cited_articles"].as_array().expect("cited list");
                    assert_eq!(cited.len(), 50);
                    let dropped =
                        references.iter().filter(|r| r.get("complement").is_none()).count();
                    assert!(dropped > 0, "les compléments doivent se dégrader");
                    json!({
                        "window": kept,
                        "references": 50,
                        "cited_articles": 50,
                        "complements_dropped": dropped,
                    })
                },
            },
            Case {
                name: "service_public_reverse_search_50_hits_with_matched_range",
                tool: "fr_search_service_public",
                arguments: json!({"cited_article": "Code civil, art. 1240", "page_size": 50}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let path = vec!["Justice".to_owned(), "Responsabilité".to_owned()];
                    let (mut found, raw) =
                        guidance_page(|n| format!("{n} {}", "é".repeat(995)), &path);
                    for hit in &mut found.page.hits {
                        hit.match_kind = Some(ReverseMatchKind::Range);
                        hit.matched_range = Some(
                            "Code de la construction et de l'habitation, art. L1240-1 à L1240-99"
                                .to_owned(),
                        );
                    }
                    fixture.guidance.push_search(Ok(found));
                    raw
                },
                check: |observed| {
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 50);
                    assert!(hits.iter().all(|h| h["match_kind"] == "range"));
                    assert!(hits.iter().all(|h| h["matched_range"].is_string()));
                    let shortened = shortened_titles(hits);
                    assert!(shortened > 0, "{shortened}");
                    json!({"hits": 50, "titles_shortened": shortened})
                },
            },
            Case {
                name: "service_public_get_folder_with_100_entries",
                tool: "fr_get_service_public",
                arguments: json!({"id": "N31901"}),
                extreme: Extreme::Ordinary,
                setup: |fixture| {
                    // Cent entrées de 60 caractères, groupées : un dossier réel en porte moins
                    // (7 516 caractères d'entrées au plus, N31901, mesure du 2026-11-24).
                    let id = sheet_id("N31901");
                    let entries = (1..=100)
                        .map(|n| NavigationEntry {
                            id: sheet_id(&format!("F{n}")),
                            kind: GuidanceKind::Sheet,
                            title: format!("{n} {}", "y".repeat(57)),
                            group: Some("Salariés".to_owned()),
                        })
                        .collect();
                    let doc = GuidanceDoc {
                        source_url: ServicePublicUrl::read(None, Audience::Particuliers, &id),
                        id,
                        audience: Audience::Particuliers,
                        sheet_type: None,
                        title: "Rémunération".to_owned(),
                        description: None,
                        theme: None,
                        path: vec!["Travail".to_owned()],
                        updated: None,
                        content: GuidanceContent::Folder(entries),
                    };
                    fixture.guidance.push_get(Ok(guidance_read(doc)));
                    Raw { chars: 0, bytes: 0 }
                },
                check: |observed| {
                    let entries = observed.value["entries"].as_array().expect("a list");
                    assert_eq!(entries.len(), 100);
                    assert!(observed.value.get("text").is_none());
                    json!({"entries": entries.len(), "chars": observed.chars})
                },
            },
            // ---- fr_search_judilibre et fr_get_judilibre ---------------------------------------
            Case {
                name: "judilibre_search_50_hits_with_2000_char_summaries",
                tool: "fr_search_judilibre",
                arguments: json!({"query": "donation", "page_size": 50}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (page, raw) = case_law_page(|n| format!("{n} {}", "é".repeat(1_995)));
                    fixture.case_law.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    // Aucun résultat n'est retiré : les derniers sommaires sont raccourcis, et la
                    // note dit exactement combien (05 §5.18, §6.4).
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 50, "aucun résultat n'est retiré");
                    let shortened = shortened_summaries(hits);
                    assert!((1..50).contains(&shortened), "{shortened}");
                    assert_eq!(shortened_summaries(&hits[50 - shortened..]), shortened);
                    assert!(
                        observed
                            .note()
                            .starts_with(&format!("{shortened} long summaries were shortened")),
                        "{}",
                        observed.note()
                    );
                    assert!(observed.chars <= TARGET, "{}", observed.chars);
                    json!({"hits": hits.len(), "summaries_shortened": shortened})
                },
            },
            Case {
                name: "judilibre_search_50_hits_with_escape_rich_summaries",
                tool: "fr_search_judilibre",
                arguments: json!({"query": "donation", "page_size": 50}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let (page, raw) = case_law_page(|_| nasty(2_000));
                    fixture.case_law.push_search(Ok(page));
                    raw
                },
                check: |observed| {
                    // Même raccourcis à 300 caractères, cinquante sommaires riches en
                    // échappements ne tiennent pas : la page est refusée en bande, avec la
                    // `page_size` qui tient, plutôt que de perdre un résultat.
                    let error = observed.error.as_deref().expect("a refusal");
                    assert!(
                        error.starts_with("[invalid_arg] page_size=50 would exceed"),
                        "{error}"
                    );
                    let largest = suggested_page_size(error);
                    assert!((1..50).contains(&largest), "{largest}");
                    json!({"largest_page_size": largest})
                },
            },
            Case {
                name: "judilibre_get_40000_char_escape_rich_window",
                tool: "fr_get_judilibre",
                arguments: json!({
                    "id": "63c8eefddc5b777c90992fd8", "detail": "full", "max_chars": 40_000
                }),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let text = nasty_paragraphs(6_500);
                    let raw = Raw::of([window_of(&text, 40_000).as_str()]);
                    fixture.case_law.push_get(Ok(case_law_doc(text, Vec::new(), Vec::new())));
                    raw
                },
                check: reading_window,
            },
            Case {
                // Une partie sans `detail` se lit en texte (ADR-0036, V-244) : la même fenêtre de
                // 40 000 caractères riches en échappements, prise dans les motifs.
                name: "judilibre_get_part_without_detail_40000_char_escape_rich_window",
                tool: "fr_get_judilibre",
                arguments: json!({
                    "id": "63c8eefddc5b777c90992fd8", "part": "motivations", "max_chars": 40_000
                }),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let text = nasty_paragraphs(6_500);
                    let raw = Raw::of([window_of(&text, 40_000).as_str()]);
                    let end = u32::try_from(text.encode_utf16().count()).unwrap();
                    let mut doc = case_law_doc(text, Vec::new(), Vec::new());
                    doc.zones =
                        Zones::of([(DecisionPart::Motivations, ZoneSpan { start: 0, end })]);
                    fixture.case_law.push_get(Ok(doc));
                    raw
                },
                check: reading_window,
            },
            Case {
                name: "judilibre_get_with_150_long_visas_and_100_long_related",
                tool: "fr_get_judilibre",
                arguments: json!({"id": "63c8eefddc5b777c90992fd8"}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    // Une réponse amont anormale : des liens au-delà du plafond. Les derniers
                    // rapprochements, puis les derniers visas, sont retirés et la note le dit ;
                    // le texte, plus léger que les liens, reste entier.
                    let title = "é".repeat(400);
                    let visa = vec![title.clone(); 150];
                    let related = vec![RelatedDecision::from_html(&title); 100];
                    let raw = Raw::of(visa.iter().chain([&title; 100]).map(String::as_str));
                    let doc = case_law_doc(prose(10), visa, related);
                    fixture.case_law.push_get(Ok(doc));
                    raw
                },
                check: |observed| {
                    let visa = observed.value["visa"].as_array().expect("a list");
                    assert!((1..150).contains(&visa.len()), "{}", visa.len());
                    assert_eq!(observed.value["text"].as_str(), Some(prose(10).trim_end()));
                    assert!(observed.value.get("next_offset").is_none());
                    assert!(observed.value.get("related").is_none());
                    assert!(
                        observed.note().contains(
                            "Some related decisions or applied texts were left out to fit"
                        ),
                        "{}",
                        observed.note()
                    );
                    json!({"visa": visa.len(), "related": 0})
                },
            },
            // ---- fr_coverage ------------------------------------------------------------------
            Case {
                name: "coverage",
                tool: "fr_coverage",
                arguments: json!({}),
                extreme: Extreme::Ordinary,
                setup: |_| Raw { chars: 0, bytes: 0 },
                check: |observed| json!({"fonds_listed": observed.value.is_object()}),
            },
            // ---- fr_compute_deadline (MT) -----------------------------------------------------
            Case {
                name: "compute_deadline_max_working_days",
                tool: "fr_compute_deadline",
                arguments: json!({
                    "start_date": "2026-01-01",
                    "amount": 3650,
                    "unit": "days",
                    "mode": "working_days_6",
                    "territory": "alsace_moselle"
                }),
                extreme: Extreme::Ordinary,
                setup: |_| Raw { chars: 0, bytes: 0 },
                check: |observed| {
                    let holidays = observed.value["holidays_encountered"].as_array().unwrap().len();
                    assert!(holidays > 100, "{holidays} holidays over 3650 working days");
                    json!({"holidays": holidays})
                },
            },
            // ---- fr_search_eu & fr_get_eu (MEU) -----------------------------------------------
            Case {
                name: "eu_search_50_hits_with_1000_char_titles",
                tool: "fr_search_eu",
                arguments: json!({"query": "données", "page_size": 50}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let celex = CelexId::parse("32016R0679").unwrap();
                    let title = "x".repeat(1_000);
                    let hits: Vec<EuSearchHit> = (0..50)
                        .map(|_| EuSearchHit {
                            id: EuDocId::Celex(celex.clone()),
                            source: EuSource::EurLex,
                            kind: EuResourceKind::Regulation,
                            title: title.clone(),
                            date: CivilDate::new(2016, 4, 27),
                            ecli: None,
                            language: EuLanguage::Fr,
                            citation: "EUR-Lex, CELEX 32016R0679, 27 avril 2016".to_owned(),
                            source_url: EuSourceUrl::for_celex(&celex, EuLanguage::Fr),
                        })
                        .collect();
                    let raw = Raw::of(hits.iter().map(|h| h.title.as_str())).with_hits(hits.len());
                    fixture.eu_law.push_search(Ok(EuSearchPage {
                        hits,
                        has_more: true,
                        total: None,
                        note: None,
                    }));
                    raw
                },
                check: |observed| {
                    let hits = hits_of(observed);
                    assert_eq!(hits.len(), 50, "aucun résultat n'est retiré");
                    let shortened = hits
                        .iter()
                        .filter(|h| {
                            let t = h["title"].as_str().unwrap();
                            t.ends_with('…') && t.chars().count() == 160
                        })
                        .count();
                    assert!((1..=50).contains(&shortened), "{shortened}");
                    assert!(
                        observed
                            .note()
                            .starts_with(&format!("{shortened} long titles were shortened")),
                        "{}",
                        observed.note()
                    );
                    assert!(observed.chars <= TARGET, "{}", observed.chars);
                    json!({"hits": hits.len(), "titles_shortened": shortened})
                },
            },
            Case {
                name: "eu_get_40000_char_escape_rich_window",
                tool: "fr_get_eu",
                arguments: json!({"id": "32016R0679", "detail": "full", "max_chars": 40_000}),
                extreme: Extreme::OverTheCap,
                setup: |fixture| {
                    let celex = CelexId::parse("32016R0679").unwrap();
                    let text = nasty_paragraphs(6_500);
                    let raw = Raw::of([window_of(&text, 40_000).as_str()]);
                    fixture.eu_law.push_get(Ok(EuDoc {
                        id: EuDocId::Celex(celex.clone()),
                        source: EuSource::EurLex,
                        kind: EuResourceKind::Regulation,
                        title: "RGPD".to_owned(),
                        date: CivilDate::new(2016, 4, 27),
                        ecli: None,
                        celex: Some(celex.clone()),
                        language: EuLanguage::Fr,
                        fallback_from: None,
                        respondent: None,
                        articles: Vec::new(),
                        citation: "EUR-Lex, CELEX 32016R0679, 27 avril 2016".to_owned(),
                        source_url: EuSourceUrl::for_celex(&celex, EuLanguage::Fr),
                        text: LongText::from_plain(&text).unwrap(),
                    }));
                    raw
                },
                check: reading_window,
            },
        ]
    }

    /// Cinq cents mots qui diffèrent d'une version à l'autre (`tag` : `o` ou `n`), séparés par cinq
    /// cents ancres communes, avec guillemets et antislash : un changement par mot.
    fn changing_words(tag: char) -> String {
        let mut text = String::new();
        for i in 0..500 {
            write!(text, "ancre{i} \"{tag}{i}\\\\\" ").unwrap();
        }
        text
    }

    /// La `page_size` de « use `page_size` <= N. ».
    fn suggested_page_size(message: &str) -> usize {
        let tail = message.split("page_size <= ").nth(1).expect("a suggested page_size");
        tail.trim_end_matches('.').parse().expect("a number")
    }

    /// Les `max_chars` premiers caractères de `text` : la fenêtre que l'outil lirait sans dégrader.
    fn window_of(text: &str, max_chars: usize) -> String {
        LongText::from_plain(text).unwrap().as_str().chars().take(max_chars).collect()
    }

    /// La même fenêtre pour une publication du BOFiP : son texte passe par `clean_text`, comme
    /// dans [`bofip_doc`], qui recolle les sauts de ligne placés au milieu des phrases.
    fn bofip_window_of(text: &str, max_chars: usize) -> String {
        clean_text(text).unwrap().0.as_str().chars().take(max_chars).collect()
    }

    /// `count` articles distincts du code au plus long titre du dictionnaire, un par paragraphe.
    fn long_cited_articles(count: u32) -> String {
        let longest = lf_domain::citation::CODES
            .iter()
            .map(|entry| entry.title)
            .max_by_key(|title| title.chars().count())
            .expect("a dictionary");
        (1..=count)
            .map(|n| format!("Voir l'article R. {n}-123-45 du {}.", longest.to_lowercase()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Une fenêtre de lecture dégradée : elle est plus courte que demandée mais jamais vide,
    /// `next_offset` est exact et la remarque est celle de la lecture.
    fn reading_window(observed: &Observed) -> Value {
        let text = observed.value["text"].as_str().expect("a text window");
        let length = observed.value["text_length"].as_u64().expect("a text_length");
        let next = observed.value["next_offset"].as_u64().expect("a next_offset");
        let chars = text.chars().count() as u64;
        assert!(0 < chars && chars < 40_000, "{chars}");
        // La fenêtre commence à 0 : `next_offset` est exactement ce qui a été rendu (05 §6.4, 4).
        assert_eq!(next, chars, "next_offset must point right after the rendered window");
        assert!(next < length);
        json!({"window_chars": chars, "text_length": length})
    }

    /// Une table des matières coupée : les entrées rendues sont un préfixe, `next_toc_offset` en
    /// est la suite exacte et `toc_total` dit tout ce qui existe (05 §6.4, point 1).
    fn toc_page(observed: &Observed, total: u64) -> Value {
        let toc = observed.value["toc"].as_array().expect("a toc");
        assert!(!toc.is_empty() && (toc.len() as u64) < total, "{}", toc.len());
        assert_eq!(observed.value["toc_total"], total);
        assert_eq!(observed.value["next_toc_offset"], toc.len());
        json!({"toc_entries": toc.len(), "toc_total": total})
    }

    /// Les groupes de `fr_search_all` : tous les fonds répondent, aucun résultat n'est perdu.
    fn search_all_groups(observed: &Observed) -> Value {
        let groups = observed.value["groups"].as_array().expect("groups");
        assert_eq!(groups.len(), 8);
        let hits: usize = groups.iter().map(|g| g["hits"].as_array().map_or(0, Vec::len)).sum();
        assert_eq!(hits, 80, "aucun résultat n'est retiré");
        let snippets: usize = groups
            .iter()
            .flat_map(|g| g["hits"].as_array().unwrap())
            .filter(|hit| hit.get("snippet").is_some())
            .count();
        json!({"groups": groups.len(), "hits": hits, "snippets_kept": snippets})
    }

    fn version(n: u32, from: (u16, u8, u8), to: Option<(u16, u8, u8)>) -> ArticleVersion {
        ArticleVersion {
            id: LegiArtiId::parse(&format!("LEGIARTI{n:012}")).unwrap(),
            num: Some("222-1".to_owned()),
            etat: Some(LegalStatus::Vigueur),
            date_debut: CivilDate::new(from.0, from.1, from.2),
            date_fin: to.and_then(|(y, m, d)| CivilDate::new(y, m, d)),
        }
    }

    fn diff_article(n: u32, text: &str) -> ArticleText {
        ArticleText {
            article_id: ArticleId::Legi(LegiArtiId::parse(&format!("LEGIARTI{n:012}")).unwrap()),
            num: Some("222-1".to_owned()),
            etat: None,
            code_title: Some("Code pénal".to_owned()),
            parent: Some(ParentText::new(
                DocumentId::parse("LEGITEXT000006070719").unwrap(),
                Some("CODE"),
            )),
            path: vec![],
            full_sections_titre: None,
            date_debut: None,
            date_fin: None,
            text: LongText::from_plain(text).unwrap(),
            nota: None,
        }
    }

    // ---- les tests -----------------------------------------------------------------------------

    /// Régression : D-33 (T-M5-04). Chaque combinaison extrême tient sous 45 000 caractères, ou est
    /// refusée en bande avec la `page_size` qui tient ; les outils de la v0.1 et du M7 sont tous
    /// couverts.
    #[tokio::test]
    async fn every_tool_response_under_hard_cap() {
        let mut covered = BTreeSet::new();
        let mut report = Vec::new();
        for case in cases() {
            let fixture = Fixture::default();
            let raw = (case.setup)(&fixture);
            match case.extreme {
                Extreme::OverTheCap => assert!(
                    raw.chars > CAP,
                    "{}: the case is not extreme ({} characters)",
                    case.name,
                    raw.chars
                ),
                Extreme::OverTheCapInBytesOnly => assert!(
                    raw.chars <= CAP && raw.bytes > CAP,
                    "{}: {} characters, {} bytes",
                    case.name,
                    raw.chars,
                    raw.bytes
                ),
                Extreme::Ordinary => {}
            }

            let result = call(&fixture, case.tool, &case.arguments).await;
            let observed = Observed::of(&result);
            assert!(observed.chars <= CAP, "{}: {} characters", case.name, observed.chars);
            let kept = (case.check)(&observed);

            covered.insert(case.tool);
            report.push(json!({
                "case": case.name,
                "tool": case.tool,
                "outcome": if observed.error.is_some() { "refused" } else { "rendered" },
                "under_estimation_target": observed.error.is_none().then_some(observed.chars <= TARGET),
                "kept": kept,
            }));
        }

        // Aucun outil enregistré n'échappe au contrôle, sauf ceux du M6 et du M7 de lecture, que
        // porte V4-01.
        let client = Fixture::default().connect().await;
        let registered: BTreeSet<String> =
            client.list_all_tools().await.unwrap().iter().map(|t| t.name.to_string()).collect();
        let later: BTreeSet<&str> =
            ["fr_verify_citations", "fr_resolve", "fr_get_related"].into_iter().collect();
        for name in &registered {
            assert!(
                covered.contains(name.as_str()) || later.contains(name.as_str()),
                "{name} is registered but no extreme case covers it"
            );
        }

        insta::assert_json_snapshot!("case_report", report);
    }

    /// U06 (AM-80) : une clôture CNIL dont le titre long fait 999 caractères riches en
    /// échappements est citée verbatim (sous les 1 000 caractères de la citation), `title` est
    /// omis, et la réponse, fenêtre de 40 000 caractères comprise, tient sous le plafond dur.
    #[tokio::test]
    async fn closure_with_999_char_long_title_fits_the_cap() {
        let long: String =
            format!("Clôture de la mise en demeure {}", nasty(999)).chars().take(999).collect();
        assert_eq!(long.chars().count(), 999);
        let text = nasty_paragraphs(6_500);
        let closure = Deliberation {
            num: Some("MED-2022-060".to_owned()),
            nature: Some("Décision".to_owned()),
            nature_delib: Some("Cloture".to_owned()),
            title: Some("Décision MED-2022-060 du 16 septembre 2022".to_owned()),
            title_long: Some(long.clone()),
            ..deliberation(&text)
        };
        let fixture = Fixture::default();
        fixture.corpus.push_get_deliberation(Ok(closure));
        let arguments =
            json!({"deliberation_id": DELIBERATION_ID, "detail": "full", "max_chars": 40_000});
        let observed = Observed::of(&call(&fixture, "fr_get_deliberation", &arguments).await);
        assert!(observed.error.is_none(), "{:?}", observed.error);
        assert!(observed.chars <= CAP, "{} characters", observed.chars);
        assert_eq!(observed.value["citation"], long.as_str());
        assert!(observed.value.get("title").is_none(), "{}", observed.value["title"]);
        assert!(!observed.value.to_string().contains("16 septembre"));
        // La fenêtre est raccourcie, `next_offset` reste exact.
        let window = observed.value["text"].as_str().expect("a text window");
        assert_eq!(observed.value["next_offset"], window.chars().count());
    }

    /// L4-06 (search-5). Cent résultats JURI aux citations typiques (une soixantaine de
    /// caractères) ne sont plus refusés : l'estimation à 64 par champ les refusait à partir de
    /// `page_size=97`, alors que la réponse exacte tient largement sous le plafond.
    #[tokio::test]
    async fn search_juri_100_typical() {
        let typical: fn(u32) -> String =
            |n| format!("Cour de cassation, civile, Chambre civile 1, 12 mars 2020, 19-{n:05}");
        // Sans extrait : rien n'est retiré, aucune note.
        let fixture = Fixture::default();
        fixture.corpus.push_search(Ok(juri_page(100, typical, "").0));
        let bare = Observed::of(&call(&fixture, "fr_search", &arguments_of_search("JURI")).await);
        assert!(bare.error.is_none(), "{:?}", bare.error);
        assert_eq!(hits_of(&bare).len(), 100);
        assert!(hits_of(&bare).iter().all(|hit| hit["date"].is_string()), "détails conservés");
        assert!(bare.value.get("note").is_none(), "{}", bare.note());
        assert!(bare.chars < CAP, "{}", bare.chars);

        // Avec des extraits de 280 caractères : les derniers les perdent, les premiers les gardent.
        let fixture = Fixture::default();
        fixture.corpus.push_search(Ok(juri_page(100, typical, &"mot ".repeat(70)).0));
        let rich = Observed::of(&call(&fixture, "fr_search", &arguments_of_search("JURI")).await);
        assert!(rich.error.is_none(), "{:?}", rich.error);
        let hits = hits_of(&rich);
        assert_eq!(hits.len(), 100);
        snippets_go_from_the_end(hits);
        let kept = hits_with_snippet(hits);
        assert!((1..100).contains(&kept), "{kept}");
        assert!(
            rich.note()
                .starts_with(&format!("Snippets were removed from the last {} hits", 100 - kept))
        );
        assert!(!rich.note().contains(FURTHER_NOTE), "{}", rich.note());
        assert!(rich.chars <= CAP, "{}", rich.chars);
    }

    /// Réponses réelles du bac à sable (rejeu E2E de la 1.0.1, search-5) : hits JURI et CODE
    /// recopiés tels quels, extraits retirés par la 1.0.1 complétés.
    const SANDBOX_SEARCH_5: &str = include_str!("fixtures/search-5-sandbox.json");

    /// Les hits `key` (`juri` ou `code`) du relevé, reconstruits comme l'amont les donne : le titre
    /// d'un hit est sa citation (la vue l'omet donc).
    fn sandbox_hits(key: &str, fond: Fond) -> Vec<SearchHit> {
        let relevé: Value = serde_json::from_str(SANDBOX_SEARCH_5).unwrap();
        let text = |hit: &Value, field: &str| hit[field].as_str().map(str::to_owned);
        relevé[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| SearchHit {
                title: text(hit, "citation"),
                date: hit["date"].as_str().map(|date| CivilDate::parse(date).unwrap()),
                nature: text(hit, "nature"),
                etat: hit["etat"].as_str().map(|_| LegalStatus::Vigueur),
                snippet: hit["snippet"].as_str().and_then(Snippet::new),
                articles: hit["articles"]
                    .as_array()
                    .map(|articles| {
                        articles
                            .iter()
                            .map(|article| {
                                CodeArticleRef::new(
                                    ArticleId::parse(article["article_id"].as_str().unwrap())
                                        .unwrap(),
                                    text(article, "num"),
                                    article["snippet"].as_str().unwrap_or_default(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                ..SearchHit::new(
                    fond,
                    DocumentId::parse(hit["id"].as_str().unwrap()).unwrap(),
                    None,
                )
                .unwrap()
            })
            .collect()
    }

    /// L4-06 (search-5, rejeu de la 1.0.1). L'estimation comptait le `title` des hits JURI, que la
    /// vue omet puisqu'il est dans la citation : cent résultats réels étaient rendus sans aucun
    /// extrait (24 394 caractères pour un plafond de 45 000) et le dernier perdait sa `nature`.
    /// Ne part que le nécessaire : des extraits en partant du dernier, jusqu'à la cible, sans
    /// toucher aux détails.
    #[tokio::test]
    async fn search_5_sandbox_juri_100_loses_only_the_snippets_it_must() {
        let fixture = Fixture::default();
        let hits = sandbox_hits("juri", Fond::Juri);
        assert_eq!(hits.len(), 100);
        fixture.corpus.push_search(Ok(page(Fond::Juri, hits)));
        let observed =
            Observed::of(&call(&fixture, "fr_search", &arguments_of_search("JURI")).await);
        assert!(observed.error.is_none(), "{:?}", observed.error);
        let hits = hits_of(&observed);
        assert_eq!(hits.len(), 100);
        snippets_go_from_the_end(hits);
        let kept = hits_with_snippet(hits);
        assert!((50..100).contains(&kept), "{kept} extraits gardés");
        assert!(hits.iter().all(|hit| hit.get("nature").is_some()), "les détails restent");
        assert!(
            observed
                .note()
                .starts_with(&format!("Snippets were removed from the last {} hits", 100 - kept)),
            "{}",
            observed.note()
        );
        assert!(!observed.note().contains("Article lists"), "{}", observed.note());
        assert!(!observed.note().contains(FURTHER_NOTE), "{}", observed.note());
        // Sous la cible, et à moins de deux extraits de la cible : rien n'est retiré pour rien.
        assert!(observed.chars <= TARGET, "{}", observed.chars);
        assert!(observed.chars + 600 > TARGET, "{}", observed.chars);
    }

    /// L4-06 (search-5, CODE `page_size=30`). La page réelle tient sous la cible avec tous ses
    /// extraits (31 376 caractères avec 8 retirés en 1.0.1) : aucun n'est retiré, aucune note.
    #[tokio::test]
    async fn search_5_sandbox_code_30_keeps_every_snippet() {
        let fixture = Fixture::default();
        let hits = sandbox_hits("code", Fond::Code);
        assert_eq!(hits.len(), 30);
        fixture.corpus.push_search(Ok(page(Fond::Code, hits)));
        let arguments = json!({"query": "vie privée", "fond": "CODE", "page_size": 30, "page": 2});
        let observed = Observed::of(&call(&fixture, "fr_search", &arguments).await);
        assert!(observed.error.is_none(), "{:?}", observed.error);
        let hits = hits_of(&observed);
        assert_eq!(hits.len(), 30);
        assert_eq!(hits_with_snippet(hits), 30);
        assert!(hits.iter().all(|hit| {
            hit["articles"].as_array().is_some_and(|articles| {
                articles.iter().all(|article| article.get("snippet").is_some())
            })
        }));
        assert!(observed.value.get("note").is_none(), "{}", observed.note());
        assert!(observed.chars <= TARGET, "{}", observed.chars);
    }

    /// Caractères que l'application réserve aux notes de dégradation dans son estimation
    /// (`DEGRADE_NOTE_RESERVE` de `usecase/search.rs`, privé) : la page n'est dégradée que si son
    /// JSON dépasse la cible moins cette réserve.
    const NOTE_RESERVE: usize = 411;

    /// Une page de `fr_search` dont tous les champs rendus sont présents (titre hors citation, date,
    /// `nature`, `etat`, extrait, et pour CODE une liste d'articles) ; la `nature` du dernier résultat
    /// fait `padding` caractères, ce qui règle la taille au caractère.
    fn full_page(fond: Fond, padding: usize) -> SearchPage {
        let hits = (1..=20)
            .map(|n| {
                let nature = if n == 20 { "n".repeat(padding) } else { "ARRET".to_owned() };
                let articles = if fond == Fond::Code {
                    (1..=3)
                        .map(|a| {
                            CodeArticleRef::new(
                                ArticleId::parse(&format!("LEGIARTI{:012}", n * 10 + a)).unwrap(),
                                Some(format!("L{a}\"")),
                                "Le texte de l'article \"cité\".",
                            )
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                SearchHit {
                    nature: Some(nature),
                    etat: Some(LegalStatus::Vigueur),
                    articles,
                    ..hit(fond, n, &long_title(n), &prose(2))
                }
            })
            .collect();
        page(fond, hits)
    }

    /// Dérive de l'estimateur de l'application (`usecase/search.rs`), qui recopie les champs de
    /// `HitView` et `ArticleView`. Sur une page sans dégradation, la taille mesurée de la réponse
    /// est celle que l'estimateur compte : elle passe tout juste à `cible - réserve` caractères et
    /// un caractère de plus déclenche la note d'extraits retirés. Un champ ajouté à la vue sans
    /// l'estimateur, ou l'inverse, déplace ce seuil.
    #[tokio::test]
    async fn search_estimate_matches_the_measured_size_to_the_character() {
        for (fond, name) in [(Fond::Juri, "JURI"), (Fond::Code, "CODE")] {
            let render = async |padding: usize| {
                let fixture = Fixture::default();
                fixture.corpus.push_search(Ok(full_page(fond, padding)));
                let arguments = json!({"query": "bail", "fond": name, "page_size": 20});
                let observed = Observed::of(&call(&fixture, "fr_search", &arguments).await);
                assert!(observed.error.is_none(), "{name}: {:?}", observed.error);
                observed
            };
            let (one, two) = (render(1_000).await, render(1_001).await);
            assert_eq!(two.chars, one.chars + 1, "{name}: un caractère de nature, un de réponse");
            assert!(one.note().is_empty(), "{name}: {}", one.note());
            let edge = 1_000 + (ResponseBudget::ESTIMATE_TARGET_CHARS - NOTE_RESERVE - one.chars);
            let fits = render(edge).await;
            assert_eq!(fits.chars, ResponseBudget::ESTIMATE_TARGET_CHARS - NOTE_RESERVE, "{name}");
            assert!(fits.note().is_empty(), "{name}: {}", fits.note());
            assert_eq!(hits_with_snippet(hits_of(&fits)), 20, "{name}");
            let over = render(edge + 1).await;
            assert!(over.note().starts_with("Snippets were removed"), "{name}: {}", over.note());
            assert!(!over.note().contains(FURTHER_NOTE), "{name}: {}", over.note());
            assert!(over.chars <= TARGET, "{name}: {}", over.chars);
        }
    }

    // ---- fr_search_all : l'estimation exacte (U16, search_all-2) --------------------------------

    /// Un résultat aux longueurs relevées en production : titre de 60 à 150 caractères, date,
    /// `nature`, `etat`, extrait de 280 caractères ; CODE : trois articles à extrait de 272
    /// caractères, sans extrait propre ; KALI et ACCO : un IDCC. Aucun texte de Légifrance.
    fn typical_hit(fond: Fond, n: u32) -> SearchHit {
        let title = format!("{} n° {n} {}", fond.name(), "c".repeat(60 + 30 * (n as usize % 4)));
        let articles = if fond == Fond::Code {
            (1..=3)
                .map(|a| {
                    CodeArticleRef::new(
                        ArticleId::parse(&format!("LEGIARTI{:012}", n * 10 + a)).unwrap(),
                        Some("L. 145-1".to_owned()),
                        &"article ".repeat(34),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        SearchHit {
            nature: Some("ARRET".to_owned()),
            etat: Some(LegalStatus::Vigueur),
            snippet: (fond != Fond::Code).then(|| Snippet::new(&"extrait ".repeat(35)).unwrap()),
            idcc: matches!(fond, Fond::Kali | Fond::Acco).then(|| Idcc::parse("1486").unwrap()),
            articles,
            ..hit(fond, n, &title, "")
        }
    }

    fn typical_page(fond: Fond, per_fond: u32) -> SearchPage {
        page(fond, (1..=per_fond).map(|n| typical_hit(fond, n)).collect())
    }

    /// Appelle `fr_search_all` sur `fonds`, `per_fond` résultats chacun, aux données typiques.
    async fn search_all_typical(fonds: &[Fond], per_fond: u32) -> Observed {
        let fixture = Fixture::default();
        for fond in fonds {
            fixture.corpus.push_search(Ok(typical_page(*fond, per_fond)));
        }
        let names: Vec<&str> = fonds.iter().map(|fond| fond.name()).collect();
        let arguments = json!({"query": "bail", "fonds": names, "per_fond": per_fond});
        let observed = Observed::of(&call(&fixture, "fr_search_all", &arguments).await);
        assert!(observed.error.is_none(), "{:?}", observed.error);
        observed
    }

    fn all_hits_of(observed: &Observed) -> Vec<&Value> {
        observed.value["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["hits"].as_array().into_iter().flatten())
            .collect()
    }

    /// Un résultat garde un extrait, le sien ou celui d'un de ses articles.
    fn has_a_snippet(hit: &Value) -> bool {
        hit.get("snippet").is_some()
            || hit["articles"]
                .as_array()
                .is_some_and(|articles| articles.iter().any(|a| a.get("snippet").is_some()))
    }

    const DEFAULT_FONDS: [Fond; 5] =
        [Fond::Loda, Fond::Code, Fond::Juri, Fond::Cetat, Fond::Constit];

    /// V1 (search_all-2). Cinq fonds de dix résultats aux longueurs de production : le JSON exact
    /// tient sous la cible, donc tous les extraits et tous les champs restent, sans note (la 1.1.0
    /// retirait tous les extraits et rendait moins que `per_fond=5`).
    #[tokio::test]
    async fn search_all_5_fonds_x_10_hits_keeps_every_snippet_and_etat() {
        let observed = search_all_typical(&DEFAULT_FONDS, 10).await;
        let hits = all_hits_of(&observed);
        assert_eq!(hits.len(), 50);
        assert!(hits.iter().all(|hit| has_a_snippet(hit)));
        assert!(hits.iter().all(|hit| hit["etat"] == "VIGUEUR" && hit.get("date").is_some()));
        assert!(observed.value.get("note").is_none(), "{}", observed.note());
        assert!(observed.chars <= TARGET, "{}", observed.chars);
    }

    /// V8 (plan). CNIL, CODE et KALI x 10 tiennent sous la cible : aucune dégradation.
    #[tokio::test]
    async fn search_all_cnil_code_kali_x_10_is_not_degraded() {
        let observed = search_all_typical(&[Fond::Cnil, Fond::Code, Fond::Kali], 10).await;
        let hits = all_hits_of(&observed);
        assert_eq!(hits.len(), 30);
        assert!(hits.iter().all(|hit| has_a_snippet(hit)));
        assert!(observed.value.get("note").is_none(), "{}", observed.note());
    }

    /// V2 (search_all-2). Huit fonds x 10 : seuls les derniers extraits partent, jamais `etat`,
    /// `date` ni `nature` (la 1.1.0 les retirait dès le 4e résultat), et la réponse approche la
    /// cible au lieu d'en rester très loin.
    #[tokio::test]
    async fn search_all_8_fonds_x_10_strips_only_the_last_snippets_and_keeps_etat() {
        let observed = search_all_typical(&Fond::ALL, 10).await;
        let hits = all_hits_of(&observed);
        assert_eq!(hits.len(), Fond::ALL.len() * 10);
        assert!(hits.iter().all(|hit| hit["etat"] == "VIGUEUR" && hit.get("date").is_some()));
        assert!(hits.iter().all(|hit| hit.get("nature").is_some()));
        assert!(has_a_snippet(hits[0]), "le premier résultat garde son extrait");
        assert!(!has_a_snippet(hits[hits.len() - 1]), "le dernier perd le sien");
        assert!(observed.note().starts_with("Snippets were removed from the last "));
        assert!(!observed.note().contains("Article lists"), "{}", observed.note());
        assert!(!observed.note().contains(FURTHER_NOTE), "{}", observed.note());
        assert!(observed.chars <= TARGET && observed.chars + 1_500 > TARGET, "{}", observed.chars);
    }

    /// La non-monotonie de la 1.1.0 : `per_fond=10` rendait 15,6 k, moins que `per_fond=5`
    /// (17,8 k). Grille `per_fond` 1 à 10 sur trois jeux de fonds : sous le plafond, sans le repli
    /// de la vue, et la taille ne baisse (presque) jamais quand `per_fond` monte.
    #[tokio::test]
    async fn search_all_per_fond_grid_is_bounded_and_nearly_monotone() {
        let sets: [Vec<Fond>; 3] =
            [DEFAULT_FONDS.to_vec(), vec![Fond::Code, Fond::Kali, Fond::Acco], Fond::ALL.to_vec()];
        for fonds in &sets {
            let mut previous = 0;
            for per_fond in 1..=10 {
                let observed = search_all_typical(fonds, per_fond).await;
                assert!(observed.chars <= TARGET, "{fonds:?} x {per_fond}: {}", observed.chars);
                assert!(!observed.note().contains(FURTHER_NOTE), "{}", observed.note());
                // Un extrait de 280 caractères de tolérance au plus, à la cible.
                assert!(
                    observed.chars + 700 >= previous,
                    "{fonds:?} x {per_fond}: {} after {previous}",
                    observed.chars
                );
                previous = observed.chars;
            }
        }
        // Le cas rapporté : `per_fond=10` rend plus que `per_fond=5` sur les cinq fonds.
        let five = search_all_typical(&DEFAULT_FONDS, 5).await;
        let ten = search_all_typical(&DEFAULT_FONDS, 10).await;
        assert!(five.value.get("note").is_none() && ten.value.get("note").is_none());
        assert!(ten.chars > five.chars, "{} <= {}", ten.chars, five.chars);
    }

    /// Réserve des notes de dégradation dans l'estimation de `fr_search_all` (la même que celle de
    /// `fr_search`).
    const SEARCH_ALL_NOTE_RESERVE: usize = NOTE_RESERVE;

    /// L'estimation de `fr_search_all` est la longueur du JSON mesuré, au caractère : une réponse
    /// qui fait pile `cible - réserve` caractères passe sans note, un caractère de plus retire un
    /// extrait. Avec un groupe en erreur, des IDCC (KALI) et un CODE à articles.
    #[tokio::test]
    async fn search_all_estimate_matches_the_measured_size_to_the_character() {
        use lf_application::ports::CorpusError;

        let render = async |padding: usize| {
            let fixture = Fixture::default();
            fixture.corpus.push_search(Ok(typical_page(Fond::Loda, 10)));
            fixture.corpus.push_search(Err(CorpusError::Timeout));
            fixture.corpus.push_search(Ok(typical_page(Fond::Code, 10)));
            let mut kali = typical_page(Fond::Kali, 10);
            if let Some(last) = kali.hits.last_mut() {
                last.nature = Some("n".repeat(padding));
            }
            fixture.corpus.push_search(Ok(kali));
            let arguments = json!({
                "query": "bail", "fonds": ["LODA", "JURI", "CODE", "KALI"], "per_fond": 10
            });
            let observed = Observed::of(&call(&fixture, "fr_search_all", &arguments).await);
            assert!(observed.error.is_none(), "{:?}", observed.error);
            observed
        };
        let (one, two) = (render(1_000).await, render(1_001).await);
        assert_eq!(two.chars, one.chars + 1, "un caractère de nature, un de réponse");
        assert!(one.note().is_empty(), "{}", one.note());
        let edge = 1_000 + (TARGET - SEARCH_ALL_NOTE_RESERVE - one.chars);
        let fits = render(edge).await;
        assert_eq!(fits.chars, TARGET - SEARCH_ALL_NOTE_RESERVE);
        assert!(fits.note().is_empty(), "{}", fits.note());
        assert!(all_hits_of(&fits).iter().all(|hit| has_a_snippet(hit)));
        let over = render(edge + 1).await;
        assert!(over.note().starts_with("Snippets were removed"), "{}", over.note());
        assert!(!over.note().contains(FURTHER_NOTE), "{}", over.note());
        assert!(over.chars <= TARGET, "{}", over.chars);
    }

    /// Une réponse riche en échappements (43,6 k de JSON exact, entre la cible et le plafond) est amputée de ses derniers
    /// extraits, avec la note de l'application et sans le repli de la vue ; elle n'est pas refusée.
    #[tokio::test]
    async fn an_escape_rich_response_between_the_target_and_the_cap_is_trimmed_not_refused() {
        let fixture = Fixture::default();
        for fond in DEFAULT_FONDS {
            let hits = (1..=10).map(|n| hit(fond, n, &nasty(90), &nasty(280))).collect();
            fixture.corpus.push_search(Ok(page(fond, hits)));
        }
        let arguments = json!({"query": "bail", "per_fond": 10});
        let observed = Observed::of(&call(&fixture, "fr_search_all", &arguments).await);
        assert!(observed.error.is_none(), "{:?}", observed.error);
        assert_eq!(all_hits_of(&observed).len(), 50);
        assert!(observed.note().starts_with("Snippets were removed"), "{}", observed.note());
        assert!(!observed.note().contains(FURTHER_NOTE), "{}", observed.note());
        assert!(observed.chars <= TARGET, "{}", observed.chars);
    }

    /// Garde : cinq fonds x 5 (relevé c1030, 17 800 caractères) sont rendus sans note, comme en
    /// 1.1.0 : l'ancienne et la nouvelle estimation s'accordent à ne rien retirer.
    #[tokio::test]
    async fn search_all_unchanged_when_the_1_1_0_estimate_and_the_exact_size_agree() {
        let observed = search_all_typical(&DEFAULT_FONDS, 5).await;
        let hits = all_hits_of(&observed);
        assert_eq!(hits.len(), 25);
        assert!(hits.iter().all(|hit| has_a_snippet(hit)));
        assert!(observed.value.get("note").is_none(), "{}", observed.note());
        assert!(observed.chars < 25_000, "{}", observed.chars);
    }

    /// Garde (hors domaine, comportement 1.1.0) : des citations pathologiques (1 000 caractères x
    /// 80 résultats) ne font perdre aucun résultat, même si la réponse dépasse le plafond.
    #[tokio::test]
    async fn search_all_with_pathological_citations_keeps_every_hit_and_may_exceed_the_cap() {
        let fixture = Fixture::default();
        for fond in Fond::ALL {
            let hits = (1..=10)
                .map(|n| hit(fond, n, &format!("{n} {}", "x".repeat(997)), &"mot ".repeat(70)))
                .collect();
            fixture.corpus.push_search(Ok(page(fond, hits)));
        }
        let arguments = json!({
            "query": "bail",
            "fonds": ["LODA", "CODE", "JURI", "CONSTIT", "CETAT", "CNIL", "KALI", "ACCO", "JORF"],
            "per_fond": 10
        });
        let result = call(&fixture, "fr_search_all", &arguments).await;
        assert_ne!(result.is_error, Some(true));
        let value = result.structured_content.clone().expect("a structured content");
        let hits: usize = value["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| group["hits"].as_array().map_or(0, Vec::len))
            .sum();
        assert_eq!(hits, Fond::ALL.len() * 10, "aucun résultat n'est retiré");
    }

    /// Régression : D-33. La `page_size` proposée par un refus tient : la page ainsi demandée est
    /// rendue sous le plafond, sans remarque de repli.
    #[tokio::test]
    async fn a_refusal_names_a_page_size_that_fits() {
        let plain: fn(u32) -> String = |n| format!("{n} {}", "x".repeat(997));
        let escape_rich: fn(u32) -> String = |_| nasty(300);
        for (title, snippet) in [(plain, "mot ".repeat(70)), (escape_rich, nasty(280))] {
            let page_of = |hits: usize| {
                let hits = u32::try_from(hits).unwrap();
                Ok(juri_page(hits, title, &snippet).0)
            };
            let ask = |size: usize| async move {
                let fixture = Fixture::default();
                fixture.corpus.push_search(page_of(size));
                let arguments = json!({"query": "bail", "fond": "JURI", "page_size": size});
                Observed::of(&call(&fixture, "fr_search", &arguments).await)
            };

            let message = ask(100).await.error.expect("a refusal");
            let suggested = suggested_page_size(&message);

            // La `page_size` proposée tient, sans le repli de la vue...
            let fits = ask(suggested).await;
            assert!(fits.error.is_none(), "page_size={suggested}: {:?}", fits.error);
            assert_eq!(hits_of(&fits).len(), suggested);
            assert!(fits.chars <= CAP, "{} characters for page_size={suggested}", fits.chars);
            assert!(!fits.note().contains(FURTHER_NOTE), "{}", fits.note());
            // ... et c'est la plus grande : la suivante est refusée à son tour.
            let next = ask(suggested + 1).await;
            assert!(next.error.is_some(), "page_size={} should be refused too", suggested + 1);
        }
    }

    /// Régression : D-33. Les pages d'un texte riche en échappements se partitionnent : suivre
    /// `next_offset` redonne le texte entier, et chaque page tient sous le plafond.
    #[tokio::test]
    async fn escape_rich_text_pages_partition_the_text() {
        let raw = nasty_paragraphs(3_000);
        let canonical = LongText::from_plain(&raw).unwrap().as_str().to_owned();
        let fixture = Fixture::default();
        let mut rebuilt = String::new();
        let mut offset = 0_u64;
        let mut pages = 0;
        loop {
            fixture.corpus.push_get_article(Ok(article(&raw)));
            let arguments = json!({
                "article_id": ARTICLE_ID,
                "detail": "full",
                "offset": offset,
                "max_chars": 40_000
            });
            let observed = Observed::of(&call(&fixture, "fr_get_text", &arguments).await);
            assert!(observed.error.is_none(), "{:?}", observed.error);
            assert!(observed.chars <= CAP, "page {pages}: {} characters", observed.chars);
            rebuilt.push_str(observed.value["text"].as_str().unwrap());
            pages += 1;
            match observed.value.get("next_offset") {
                Some(next) => offset = next.as_u64().unwrap(),
                None => break,
            }
            assert!(pages < 20, "the reading does not end");
        }
        assert_eq!(rebuilt, canonical, "the pages must rebuild the text without loss");
        assert!(pages >= 2, "{pages}");
    }

    /// Régression : ADR-0030. Les publications réelles du BOFiP, lues dans leur champ HTML, se
    /// lisent page par page sous le plafond dur, sans perte : suivre `next_offset` redonne le
    /// texte entier. Aucune balise du portail n'arrive dans une réponse.
    #[tokio::test]
    async fn real_bofip_publications_read_from_html_fit_and_partition() {
        let rows = [
            ("get-longest.json", 162, 5),
            ("get-single.json", 160, 1),
            ("get-wrapped.json", 26, 1),
            ("get-recent-table.json", 28, 1),
            ("get-header.json", 11, 1),
        ];
        for (name, paragraphs, expected_pages) in rows {
            let docs = real_bofip_docs(name);
            assert_eq!(docs.len(), 1, "{name}");
            let canonical = docs[0].text.as_str().to_owned();
            assert_eq!(docs[0].text.paragraphs().count(), paragraphs, "{name}");
            let fixture = Fixture::default();
            let mut rebuilt = String::new();
            let mut offset = 0_u64;
            let mut pages = 0;
            loop {
                fixture.doctrine.push_get(Ok(docs.clone()));
                let arguments = json!({
                    "id": docs[0].id.as_str(),
                    "detail": "full",
                    "offset": offset,
                    "max_chars": 40_000
                });
                let observed = Observed::of(&call(&fixture, "fr_get_bofip", &arguments).await);
                assert!(observed.error.is_none(), "{name}: {:?}", observed.error);
                assert!(observed.chars <= CAP, "{name}, page {pages}: {}", observed.chars);
                assert_eq!(
                    observed.value["text_length"].as_u64(),
                    Some(canonical.chars().count() as u64),
                    "{name}"
                );
                let text = observed.value["text"].as_str().unwrap();
                for markup in ["<p", "</", "class=", "<table", "<td", "[node:", "\"\""] {
                    assert!(!text.contains(markup), "{name}: {markup}");
                }
                rebuilt.push_str(text);
                pages += 1;
                match observed.value.get("next_offset") {
                    Some(next) => offset = next.as_u64().unwrap(),
                    None => break,
                }
                assert!(pages < 20, "{name}: the reading does not end");
            }
            assert_eq!(rebuilt, canonical, "{name}: the pages must rebuild the text");
            assert_eq!(pages, expected_pages, "{name}");
        }
    }

    /// Régression : ADR-0030. Une publication de 2026, dont le champ brut tient en un seul
    /// paragraphe : lue dans le champ HTML, ses numéros de paragraphe sont seuls dans leur
    /// paragraphe, son barème se lit ligne par ligne, et une lecture ciblée rend des passages,
    /// plus le texte entier.
    #[tokio::test]
    async fn a_recent_bofip_publication_is_served_in_paragraphs_and_passages() {
        let docs = real_bofip_docs("get-recent-table.json");
        let whole = docs[0].text.as_str().chars().count();
        let fixture = Fixture::default();
        fixture.doctrine.push_get(Ok(docs.clone()));
        let arguments = json!({"id": "BOI-IR-LIQ-20-10", "detail": "full", "max_chars": 40_000});
        let observed = Observed::of(&call(&fixture, "fr_get_bofip", &arguments).await);
        let text = observed.value["text"].as_str().unwrap();
        assert!(text.starts_with("Actualité liée : 07/04/2026 : IR - Indexation du barème"));
        for alone in ["\n\n1\n\n", "\n\n10\n\n", "\n\n30\n\n", "\n\n40\n\n"] {
            assert!(text.contains(alone), "{alone:?}");
        }
        assert!(text.contains(
            "\n\nFraction de revenu imposable par part | Taux\n\nN’excédant pas 11 600 € | 0 \
             %\n\nSupérieure à 11 600 € et inférieure ou égale à 29 579 € | 11 %\n\n"
        ));

        fixture.doctrine.push_get(Ok(docs));
        let arguments = json!({"id": "BOI-IR-LIQ-20-10", "focus": "taux tranche 29 579"});
        let observed = Observed::of(&call(&fixture, "fr_get_bofip", &arguments).await);
        assert!(observed.error.is_none(), "{:?}", observed.error);
        let passages = observed.value["passages"].as_array().expect("passages");
        assert!(!passages.is_empty() && observed.value.get("text").is_none());
        let texts: Vec<&str> =
            passages.iter().map(|passage| passage["text"].as_str().unwrap()).collect();
        assert!(texts.iter().any(|text| text.contains("29 579 €")), "{texts:?}");
        // Avant ADR-0030, le seul passage possible était la publication entière.
        let longest = texts.iter().map(|text| text.chars().count()).max().unwrap();
        assert!(longest < whole / 2, "{longest} of {whole}");
    }

    /// Régression : D-47, D-33. Les pages d'une table des matières coupée se partitionnent :
    /// suivre `next_toc_offset` redonne les 500 entrées, dans l'ordre, sans doublon.
    #[tokio::test]
    async fn toc_pages_partition_the_toc() {
        let fixture = Fixture::default();
        let mut seen = Vec::new();
        let mut offset = 0_u64;
        let mut pages = 0;
        loop {
            fixture.corpus.push_get_act(Ok(act(toc("LEGISCTA", 500, long_title).0)));
            let arguments = json!({"text_id": ACT_ID, "toc_offset": offset, "toc_limit": 500});
            let observed = Observed::of(&call(&fixture, "fr_get_act", &arguments).await);
            assert!(observed.error.is_none(), "{:?}", observed.error);
            assert!(observed.chars <= CAP, "page {pages}: {} characters", observed.chars);
            seen.extend(observed.value["toc"].as_array().unwrap().iter().cloned());
            pages += 1;
            match observed.value.get("next_toc_offset") {
                Some(next) => offset = next.as_u64().unwrap(),
                None => break,
            }
            assert!(pages < 20, "the table of contents does not end");
        }
        assert_eq!(seen.len(), 500);
        let titles: Vec<&str> = seen.iter().map(|entry| entry["title"].as_str().unwrap()).collect();
        let expected: Vec<String> = (1..=500).map(long_title).collect();
        assert!(titles.iter().zip(&expected).all(|(a, b)| a == b), "entries out of order");
        assert!(pages >= 3, "{pages}");
    }

    /// Régression : D-33. Le coût fixe de `tools/list` reste sous le budget de 06 §12.2 de la plus
    /// riche des surfaces (v0.3), et aucune description ne dépasse 1 000 caractères. Le budget
    /// initial de 29 000 octets avait été recalibré sur la mesure plus 10 % (05 §6.6) ; F1 le pose
    /// une dernière fois sur la surface finale, les treize outils : 31 853 octets mesurés, plus 3 %
    /// (32 808,6), arrondis à la centaine supérieure, soit 32 900 octets ; la 1.1.0 le relève à
    /// 34 500 (Q27 = A, 05 §6.6) : 32 608 octets mesurés à la vague V2b, 34 229 avec les
    /// descriptions de D-12, 34 482 avec les remarques de revue de la vague V3 (marge de 18
    /// octets). La revue finale de la PR 2 (AM-73) applique la règle d'AM-63 à la mesure finale,
    /// 35 424 octets (35 395 au premier tour, 35 424 au second) : plus 3 % (36 486,72), arrondi à la
    /// centaine supérieure, soit 36 500. Le jalon MB (AM-93) ajoute les deux outils du BOFiP :
    /// 41 878 octets mesurés sur les quinze outils, plus 3 % (43 134,34), soit 43 200. Le jalon
    /// MS (ADR-0033, décision 14) ajoute les deux outils de Service-Public : 49 792 octets mesurés
    /// sur les dix-sept outils, plus 3 % (51 285,76), soit 51 300. Le jalon MJ (ADR-0035,
    /// décision 13) ajoute les deux outils de Judilibre : 57 244 octets mesurés sur les dix-neuf
    /// outils, plus 3 % (58 961,32), soit 59 000. Le jalon MA (ADR-0039, AM-107, V-275) ajoute le
    /// champ optionnel `authority` aux neuf outils `fr_get_*` et `ETAT_GLOSSARY_SHORT` sur
    /// `fr_get_convention`, après ML (58 792 octets) : 59 603 octets mesurés, plus 3 % (61 391,09),
    /// soit 61 400. Le jalon MT (ADR-0040, AM-108) ajoute `fr_compute_deadline` (20ᵉ outil,
    /// `openWorldHint: false`) : 62 843 octets mesurés, plus 3 % (64 728,29), soit 64 800. Le jalon
    /// MEU (ADR-0043) ajoute `fr_search_eu` et `fr_get_eu` (21ᵉ et 22ᵉ outils) : 70 159 octets
    /// mesurés, plus 3 % (72 263,77), soit 72 300. La même valeur est dans `TOOLS_LIST_BUDGETS` de
    /// `xtask` (`lock-descriptors`), qui mesure le même JSON canonique.
    #[tokio::test]
    async fn descriptor_size_budget() {
        let client = Fixture::default().connect().await;
        let tools = client.list_all_tools().await.unwrap();
        let bytes = serde_json::to_vec(&tools).unwrap().len();
        assert!(bytes <= 72_300, "tools/list: {bytes} bytes");
        for tool in &tools {
            let description = tool.description.as_deref().unwrap_or("");
            assert!(description.chars().count() <= 1_000, "{}: {description}", tool.name);
        }
    }

    /// Jalon MEU (ADR-0043) : pires cas `fr_search_eu` (50 résultats à titres longs) et `fr_get_eu`
    /// (fenêtre riche en échappements JSON) restent sous le plafond dur de 45 000 caractères.
    #[tokio::test]
    async fn eu_tools_stay_under_hard_cap() {
        let celex = CelexId::parse("32016R0679").unwrap();
        let hits: Vec<EuSearchHit> = (0..50)
            .map(|n| EuSearchHit {
                id: EuDocId::Celex(celex.clone()),
                source: EuSource::EurLex,
                kind: EuResourceKind::Regulation,
                title: long_title(n),
                date: CivilDate::new(2016, 4, 27),
                ecli: None,
                language: EuLanguage::Fr,
                citation: "EUR-Lex, CELEX 32016R0679, 27 avril 2016".to_owned(),
                source_url: EuSourceUrl::for_celex(&celex, EuLanguage::Fr),
            })
            .collect();
        let fixture = Fixture::default();
        fixture.eu_law.push_search(Ok(EuSearchPage {
            hits,
            has_more: true,
            total: None,
            note: None,
        }));
        let search = Observed::of(
            &call(&fixture, "fr_search_eu", &json!({"query": "données", "page_size": 50})).await,
        );
        assert!(search.error.is_none(), "{:?}", search.error);
        assert!(search.chars <= CAP, "fr_search_eu: {} chars", search.chars);
        assert_eq!(search.value["hits"].as_array().unwrap().len(), 50);

        // Cas extrême CEDH (50 arrêts HUDOC aux titres longs + citation tronquée via `eu_citation`).
        let hid = lf_domain::eu::HudocId::parse("001-145240").unwrap();
        let ecli = lf_domain::eu::EuEcli::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap();
        let cedh_hits: Vec<EuSearchHit> = (0..50)
            .map(|n| {
                let title = long_title(n);
                let id = EuDocId::Hudoc(hid.clone());
                let citation = lf_domain::eu::eu_citation(
                    EuSource::Cedh,
                    &id,
                    &title,
                    CivilDate::new(2014, 7, 1),
                    Some(&ecli),
                    None,
                );
                EuSearchHit {
                    id,
                    source: EuSource::Cedh,
                    kind: EuResourceKind::EchrJudgment,
                    title,
                    date: CivilDate::new(2014, 7, 1),
                    ecli: Some(ecli.clone()),
                    language: EuLanguage::Fr,
                    citation,
                    source_url: EuSourceUrl::for_hudoc(&hid, EuLanguage::Fr),
                }
            })
            .collect();
        fixture.eu_law.push_search(Ok(EuSearchPage {
            hits: cedh_hits,
            has_more: true,
            total: Some(500),
            note: None,
        }));
        let cedh_search = Observed::of(
            &call(
                &fixture,
                "fr_search_eu",
                &json!({"query": "propriété", "source": "cedh", "page_size": 50}),
            )
            .await,
        );
        assert!(cedh_search.error.is_none(), "{:?}", cedh_search.error);
        assert!(cedh_search.chars <= CAP, "fr_search_eu cedh: {} chars", cedh_search.chars);
        assert_eq!(cedh_search.value["hits"].as_array().unwrap().len(), 50);

        let doc = EuDoc {
            id: EuDocId::Celex(celex.clone()),
            source: EuSource::EurLex,
            kind: EuResourceKind::Regulation,
            title: "RGPD".to_owned(),
            date: CivilDate::new(2016, 4, 27),
            ecli: None,
            celex: Some(celex.clone()),
            language: EuLanguage::Fr,
            fallback_from: None,
            respondent: None,
            articles: Vec::new(),
            citation: "EUR-Lex, CELEX 32016R0679, 27 avril 2016".to_owned(),
            source_url: EuSourceUrl::for_celex(&celex, EuLanguage::Fr),
            text: LongText::from_plain(&nasty_paragraphs(3_000)).unwrap(),
        };
        fixture.eu_law.push_get(Ok(doc));
        let got = Observed::of(
            &call(
                &fixture,
                "fr_get_eu",
                &json!({"id": "32016R0679", "detail": "full", "max_chars": 40_000}),
            )
            .await,
        );
        assert!(got.error.is_none(), "{:?}", got.error);
        assert!(got.chars <= CAP, "fr_get_eu: {} chars", got.chars);
        assert!(got.value.get("next_offset").is_some());
    }

    /// Jalon MJO (ADR-0041) : un texte JORF riche en échappements JSON reste sous le plafond dur
    /// de 45 000 caractères sur `fr_get_act`.
    #[tokio::test]
    async fn jorf_act_stays_under_hard_cap() {
        let fixture = Fixture::default();
        let jorf = JorfAct {
            text_id: JorfTextId::parse("JORFTEXT000054341315").unwrap(),
            body: TextBody {
                title: Some("Arrêté du 26 juin 2026".to_owned()),
                nature: Some("ARRETE".to_owned()),
                date_parution: CivilDate::new(2026, 6, 30),
                ..TextBody::default()
            },
            eli: None,
            has_consolidated_version: Some(true),
            inap: false,
            dereferenced: false,
            articles: vec![
                JorfArticle {
                    section_path: Vec::new(),
                    num: Some("1".to_owned()),
                    text: LongText::from_plain(&nasty_paragraphs(5_000)).unwrap(),
                },
                JorfArticle {
                    section_path: Vec::new(),
                    num: Some("2".to_owned()),
                    text: LongText::from_plain("Second article.").unwrap(),
                },
            ],
        };
        fixture.corpus.push_get_jorf(Ok(jorf));
        let got = Observed::of(
            &call(&fixture, "fr_get_act", &json!({"text_id": "JORFTEXT000054341315"})).await,
        );
        assert!(got.error.is_none(), "{:?}", got.error);
        assert!(got.chars <= CAP, "fr_get_act JORF: {} chars", got.chars);
        assert_eq!(got.value["next_toc_offset"], 1);
    }
}
