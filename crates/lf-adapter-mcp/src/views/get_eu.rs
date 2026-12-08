//! Vue de sortie de `fr_get_eu` (jalon MEU, ADR-0043) : `EuDocView`.
//!
//! Construite depuis [`GetEuOutput`] : métadonnées canoniques, autorité juridique (`EuAuthorityView`),
//! langue servie et repli éventuel (`fallback_from`), attribution de la source, note juridique
//! (`EU_LAW_NOTE`) et lecture progressive ([`ReadingView`], aplatie).

use lf_application::output::get_eu::GetEuOutput;
use lf_domain::{
    authority,
    eu::{EU_CITATION_TITLE_MAX_CHARS, truncate_eu_chars},
};
use schemars::JsonSchema;
use serde::Serialize;

/// Note ajoutée lorsque la liste d'articles CEDH est raccourcie sous le plafond de 45 000 car.
const ARTICLES_TRUNCATED_NOTE: &str =
    "Articles list was shortened to keep the response under 45,000 characters.";

use super::{
    authority::EuAuthorityView,
    fit::fit_under_cap,
    reading::ReadingView,
    search_eu::{EU_LAW_NOTE, attribution_for_source},
};

/// Vue d'un document EUR-Lex, CJUE ou CEDH lu par `fr_get_eu`.
#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EuDocView {
    id: String,
    source: String,
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "EuAuthorityView")]
    authority: Option<EuAuthorityView>,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    ecli: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    celex: Option<String>,
    language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    fallback_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    respondent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    articles: Vec<String>,
    citation: String,
    source_url: String,
    attribution: String,
    #[schemars(description = "Scope and reuse terms for CELLAR and HUDOC data.")]
    eu_law_note: String,
    #[serde(flatten)]
    reading: ReadingView,
}

impl From<GetEuOutput> for EuDocView {
    fn from(output: GetEuOutput) -> Self {
        let doc = output.doc;
        let auth = authority::for_eu(doc.kind).and_then(EuAuthorityView::from_source);
        let mut view = Self {
            id: doc.id.canonical(),
            source: doc.source.as_str().to_owned(),
            kind: doc.kind.as_str().to_owned(),
            authority: auth,
            title: doc.title,
            date: doc.date.map(|d| d.to_string()),
            ecli: doc.ecli.map(|e| e.as_str().to_owned()),
            celex: doc.celex.map(|c| c.as_str().to_owned()),
            language: doc.language.as_str().to_owned(),
            fallback_from: doc.fallback_from.map(|l| l.as_str().to_owned()),
            respondent: doc.respondent,
            articles: doc.articles,
            citation: doc.citation,
            source_url: doc.source_url.as_str().to_owned(),
            attribution: attribution_for_source(doc.source).to_owned(),
            eu_law_note: EU_LAW_NOTE.to_owned(),
            reading: ReadingView::from(output.reading),
        };
        fit_under_cap(&mut view, Self::degrade);
        view
    }
}

impl EuDocView {
    /// Dégrade la vue par crans géométriques `O(log N)` sous le plafond dur de 45 000 caractères :
    /// lecture progressive, puis division par deux de `articles` (avec note), puis `respondent`,
    /// puis troncature de secours de `title` et `citation`.
    fn degrade(&mut self) -> bool {
        if self.reading.degrade() {
            return true;
        }
        if !self.articles.is_empty() {
            let keep = self.articles.len() / 2;
            self.articles.truncate(keep);
            match &mut self.reading.note {
                Some(existing) if !existing.contains(ARTICLES_TRUNCATED_NOTE) => {
                    existing.push(' ');
                    existing.push_str(ARTICLES_TRUNCATED_NOTE);
                }
                None => self.reading.note = Some(ARTICLES_TRUNCATED_NOTE.to_owned()),
                Some(_) => {}
            }
            return true;
        }
        if self.respondent.take().is_some() {
            return true;
        }
        if self.title.chars().count() > EU_CITATION_TITLE_MAX_CHARS {
            self.title = truncate_eu_chars(&self.title, EU_CITATION_TITLE_MAX_CHARS);
            return true;
        }
        if self.citation.chars().count() > EU_CITATION_TITLE_MAX_CHARS {
            self.citation = truncate_eu_chars(&self.citation, EU_CITATION_TITLE_MAX_CHARS);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use lf_application::budget::{Reading, ResponseBudget};
    use lf_domain::{
        date::CivilDate,
        eu::{
            CelexId, EuDoc, EuDocId, EuEcli, EuLanguage, EuResourceKind, EuSource, EuSourceUrl,
            HudocId,
        },
        text::LongText,
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        schema::output_schema,
        views::search_eu::{ATTRIBUTION_CELLAR, ATTRIBUTION_HUDOC},
    };

    fn reading(text: &str) -> Reading {
        Reading {
            summary: None,
            text: Some(text.to_owned()),
            text_length: u32::try_from(text.chars().count()).unwrap(),
            next_offset: None,
            passages: None,
            note: None,
            summary_truncated: false,
        }
    }

    fn eurlex_doc() -> EuDoc {
        let celex = CelexId::parse("12012E063").unwrap();
        EuDoc {
            id: EuDocId::Celex(celex.clone()),
            source: EuSource::EurLex,
            kind: EuResourceKind::Treaty,
            title: "TFUE art. 63".to_owned(),
            date: CivilDate::new(2012, 10, 26),
            ecli: None,
            celex: Some(celex.clone()),
            language: EuLanguage::Fr,
            fallback_from: None,
            respondent: None,
            articles: Vec::new(),
            citation: "EUR-Lex, CELEX 12012E063, 26 octobre 2012".to_owned(),
            source_url: EuSourceUrl::for_celex(&celex, EuLanguage::Fr),
            text: LongText::default(),
        }
    }

    fn hudoc_doc() -> EuDoc {
        let hid = HudocId::parse("001-145466").unwrap();
        let ecli = EuEcli::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap();
        EuDoc {
            id: EuDocId::Hudoc(hid.clone()),
            source: EuSource::Cedh,
            kind: EuResourceKind::EchrJudgment,
            title: "CASE OF S.A.S. v. FRANCE".to_owned(),
            date: CivilDate::new(2014, 7, 1),
            ecli: Some(ecli),
            celex: None,
            language: EuLanguage::En,
            fallback_from: Some(EuLanguage::Fr),
            respondent: Some("FRA".to_owned()),
            articles: vec!["8".to_owned(), "9".to_owned()],
            citation: "CEDH, CASE OF S.A.S. v. FRANCE, 1er juillet 2014".to_owned(),
            source_url: EuSourceUrl::for_hudoc(&hid, EuLanguage::En),
            text: LongText::default(),
        }
    }

    #[test]
    fn renders_eurlex_and_hudoc_views_with_authority_fallback_and_attribution() {
        let eu = serde_json::to_value(EuDocView::from(GetEuOutput {
            doc: eurlex_doc(),
            reading: reading("Les restrictions aux mouvements de capitaux sont interdites."),
        }))
        .unwrap();
        assert_eq!(eu["authority"], "eu_primary_law");
        assert_eq!(eu["attribution"], ATTRIBUTION_CELLAR);
        assert_eq!(eu["celex"], "12012E063");
        assert!(eu.get("fallback_from").is_none());
        assert!(eu.get("articles").is_none());

        let echr = serde_json::to_value(EuDocView::from(GetEuOutput {
            doc: hudoc_doc(),
            reading: reading("The Court holds..."),
        }))
        .unwrap();
        assert_eq!(echr["authority"], "echr_case_law");
        assert_eq!(echr["attribution"], ATTRIBUTION_HUDOC);
        assert_eq!(echr["fallback_from"], "fr");
        assert_eq!(echr["respondent"], "FRA");
        assert_eq!(echr["articles"], json!(["8", "9"]));
    }

    /// Test à part de `z_degrades_escape_rich_window_under_hard_cap` : un mutant qui renvoie
    /// toujours `true` dans `degrade` ferait boucler `fit_under_cap` sans fin, et ce test rapide
    /// (exécuté en premier) le tue immédiatement.
    #[test]
    fn a_degrade_steps_and_returns_false_when_exhausted() {
        let mut many_articles = hudoc_doc();
        many_articles.articles =
            vec!["1".to_owned(), "2".to_owned(), "3".to_owned(), "4".to_owned()];
        many_articles.title = "T".repeat(EU_CITATION_TITLE_MAX_CHARS + 50);
        many_articles.citation = "C".repeat(EU_CITATION_TITLE_MAX_CHARS + 50);
        let mut quiet = EuDocView::from(GetEuOutput {
            doc: many_articles,
            reading: Reading {
                summary: None,
                text: None,
                text_length: 0,
                next_offset: None,
                passages: None,
                note: None,
                summary_truncated: false,
            },
        });
        // Dégradation géométrique de `articles` (4 -> 2 -> 1 -> 0) + note posée une seule fois.
        assert!(quiet.degrade());
        assert_eq!(quiet.articles, ["1", "2"]);
        assert_eq!(quiet.reading.note.as_deref(), Some(ARTICLES_TRUNCATED_NOTE));
        assert!(quiet.degrade());
        assert_eq!(quiet.articles, ["1"]);
        assert_eq!(quiet.reading.note.as_deref(), Some(ARTICLES_TRUNCATED_NOTE));
        assert!(quiet.degrade());
        assert_eq!(quiet.articles, Vec::<String>::new());
        // `respondent`, puis `title`, puis `citation`, puis fin.
        assert!(quiet.degrade());
        assert_eq!(quiet.respondent, None);
        assert!(quiet.degrade());
        assert_eq!(quiet.title.chars().count(), EU_CITATION_TITLE_MAX_CHARS);
        assert!(quiet.degrade());
        assert_eq!(quiet.citation.chars().count(), EU_CITATION_TITLE_MAX_CHARS);
        assert!(!quiet.degrade());

        // Concaténation sur note préexistante.
        let mut with_note = hudoc_doc();
        with_note.articles = vec!["8".to_owned()];
        let mut noted = EuDocView::from(GetEuOutput {
            doc: with_note,
            reading: Reading {
                summary: None,
                text: None,
                text_length: 0,
                next_offset: None,
                passages: None,
                note: Some("Existing.".to_owned()),
                summary_truncated: false,
            },
        });
        assert!(noted.degrade());
        assert_eq!(
            noted.reading.note.as_deref(),
            Some(format!("Existing. {ARTICLES_TRUNCATED_NOTE}").as_str())
        );
    }

    #[test]
    fn z_degrades_escape_rich_window_under_hard_cap() {
        let big = "\"".repeat(ResponseBudget::MAX_CHARS_MAX);
        let shown = EuDocView::from(GetEuOutput { doc: eurlex_doc(), reading: reading(&big) });
        let size = serde_json::to_string(&shown).unwrap().chars().count();
        assert!(size <= ResponseBudget::HARD_CAP_CHARS, "{size}");
        assert!(shown.reading.next_offset.is_some());
    }

    #[test]
    fn output_schema_lists_required_fields_and_authority_enum() {
        let schema = Value::Object(output_schema::<EuDocView>().as_ref().clone());
        assert_eq!(
            schema["required"],
            json!([
                "id",
                "source",
                "kind",
                "title",
                "language",
                "citation",
                "source_url",
                "attribution",
                "eu_law_note",
                "text_length"
            ])
        );
        assert_eq!(
            schema["properties"]["authority"]["enum"],
            json!(["eu_primary_law", "eu_legislation", "eu_case_law", "echr_case_law"])
        );
        assert!(schema.get("$schema").is_none());
    }
}
