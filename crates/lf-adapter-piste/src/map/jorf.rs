//! Texte initial du Journal officiel (`/consult/jorf`, ADR-0041) vers [`JorfAct`].
//!
//! Un objet sans identité est un [`CorpusError::NotFound`] (`/consult/jorf`). L'identifiant
//! renvoyé (`JORFTEXT…`, suffixe `_01-01-2999` retiré) est gardé et sa discordance éventuelle
//! comptée. Les métadonnées partagées passent par `text_body` (table des matières laissée vide :
//! les articles `JORFARTI…` ne sont pas consultables par `/consult/getArticle` et sont donc
//! rendus en ligne dans [`JorfAct::articles`]). Les drapeaux `inap` / `dereferenced` (CRPA art.
//! R. 221-15 / R. 221-16, V-283), l'ELI natif et `hasLoda` sont repris fidèlement.

use lf_application::ports::CorpusError;
use lf_domain::DomainError;
use lf_domain::contract::Eli;
use lf_domain::entity::{JorfAct, JorfArticle, TOC_MAX_DEPTH};
use lf_domain::id::JorfTextId;
use lf_domain::text::clean_field;

use super::body::text_body;
use super::endpoint::JORF;
use super::rules::{long_text, require, resolve_id};
use super::{Diagnostics, Field};
use crate::dto::consult_text::{ConsultTextDto, TocArticleDto, TocSectionDto};

/// Champ `id` de la réponse `/consult/jorf`.
const ID: Field = Field { endpoint: JORF, path: "id" };

/// Champ `sections` pour la borne de profondeur.
const SECTIONS: Field = Field { endpoint: JORF, path: "sections" };

/// Champ `articles[].content` pour la borne de longueur de texte.
const ARTICLE_CONTENT: Field = Field { endpoint: JORF, path: "articles[].content" };

/// Texte initial du Journal officiel de `dto`, demandé sous `requested`.
///
/// # Errors
///
/// - [`CorpusError::NotFound`] (`/consult/jorf`) si l'objet n'a ni `id`, ni `cid`, ni titre non
///   blanc ; `diags` n'est alors pas touché.
/// - [`CorpusError::Decode`] si l'identifiant renvoyé n'est pas un `JORFTEXT` lisible, si une
///   date ou le `cid` échoue, si l'arbre de sections dépasse [`TOC_MAX_DEPTH`] ou si le contenu
///   d'un article dépasse la borne de [`LongText`](lf_domain::text::LongText).
pub(crate) fn jorf(
    dto: ConsultTextDto,
    requested: &JorfTextId,
    diags: &mut Diagnostics,
) -> Result<JorfAct, CorpusError> {
    let mut dto = require(Some(dto), JORF)?;
    let text_id = resolve_id(requested, dto.id.as_deref(), ID, diags)?;
    let eli = dto.eli.as_deref().and_then(Eli::parse);
    let has_consolidated_version = dto.has_loda;
    let inap = dto.inap.unwrap_or(false);
    let dereferenced = dto.dereferenced.unwrap_or(false);

    // On extrait les articles et sections avant `text_body` : `toc::build` rejette `JORFARTI…`
    // (article non consultable par `fr_get_text`). Les articles JORF sont lus en ligne ici.
    let raw_articles = std::mem::take(&mut dto.articles);
    let raw_sections = std::mem::take(&mut dto.sections);
    let body = text_body(dto, JORF, None, diags)?;

    let mut articles = Vec::new();
    let mut path = Vec::new();
    collect_articles(&raw_articles, &path, &mut articles, diags)?;
    collect_sections(&raw_sections, 1, &mut path, &mut articles, diags)?;

    Ok(JorfAct { text_id, body, eli, has_consolidated_version, inap, dereferenced, articles })
}

/// Convertit une tranche d'articles JORF en préordre et les ajoute à `out`.
fn collect_articles(
    raw: &[TocArticleDto],
    section_path: &[String],
    out: &mut Vec<JorfArticle>,
    diags: &mut Diagnostics,
) -> Result<(), CorpusError> {
    for article in raw {
        let text = long_text(article.content.as_deref(), None, ARTICLE_CONTENT, diags)?;
        let num = clean_field(article.num.as_deref());
        out.push(JorfArticle { num, section_path: section_path.to_vec(), text });
    }
    Ok(())
}

/// Parcourt récursivement les sections d'un texte JORF en bornant la profondeur à
/// [`TOC_MAX_DEPTH`].
fn collect_sections(
    sections: &[TocSectionDto],
    depth: u16,
    path: &mut Vec<String>,
    out: &mut Vec<JorfArticle>,
    diags: &mut Diagnostics,
) -> Result<(), CorpusError> {
    for section in sections {
        if depth > TOC_MAX_DEPTH {
            return Err(SECTIONS.domain(&DomainError::TocTooDeep { max: TOC_MAX_DEPTH }));
        }
        let pushed = clean_field(section.title.as_deref());
        if let Some(title) = pushed.as_ref() {
            path.push(title.clone());
        }
        collect_articles(&section.articles, path, out, diags)?;
        collect_sections(&section.sections, depth.saturating_add(1), path, out, diags)?;
        if pushed.is_some() {
            path.pop();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use lf_domain::contract::{Citable, Nor};
    use lf_domain::status::LegalStatus;

    use super::*;
    use crate::map::fixtures::{d, read, text};

    const LOI_FINANCES: &str = include_str!(
        "../../tests/fixtures/recorded/consult/jorf/mjo/consult-jorf-loi-finances.json"
    );
    const ARRETE_TAUX: &str = include_str!(
        "../../tests/fixtures/recorded/consult/jorf/mjo/consult-jorf-arrete-taux.json"
    );
    const SANS_LODA: &str =
        include_str!("../../tests/fixtures/recorded/consult/jorf/mjo/consult-jorf-sans-loda.json");

    fn jorf_id(raw: &str) -> JorfTextId {
        JorfTextId::parse(raw).unwrap()
    }

    fn map_raw(raw: &str, requested: &str) -> (Result<JorfAct, CorpusError>, Diagnostics) {
        let mut diags = Diagnostics::default();
        let dto: ConsultTextDto = read(raw, JORF);
        let mapped = jorf(dto, &jorf_id(requested), &mut diags);
        (mapped, diags)
    }

    #[test]
    fn recorded_jorf_fixtures_map_with_metadata_eli_has_loda_and_articles() {
        // 1. Loi spéciale de finances 2025 (hasLoda = true, ELI natif, 3 articles).
        let (act, diags) = map_raw(LOI_FINANCES, "JORFTEXT000053173986");
        let act = act.unwrap();
        assert_eq!(act.text_id.as_str(), "JORFTEXT000053173986");
        assert_eq!(act.body.nature.as_deref(), Some("LOI"));
        assert_eq!(act.body.nor.as_ref().map(Nor::as_str), Some("CPPX2535679L"));
        assert_eq!(act.body.date_parution, Some(d(2025, 12, 27)));
        assert_eq!(act.body.num_parution.as_deref(), Some("0303"));
        assert_eq!(act.body.jo_reference.as_deref(), Some("JORF n°0303 du 27 décembre 2025"));
        assert_eq!(act.body.etat, Some(LegalStatus::Other("Sans état juridique".to_owned())));
        assert_eq!(act.has_consolidated_version, Some(true));
        assert!(!act.inap && !act.dereferenced);
        assert_eq!(
            act.eli.as_ref().map(Eli::as_str),
            Some("https://www.legifrance.gouv.fr/eli/loi/2025/12/26/CPPX2535679L/jo/texte")
        );
        assert_eq!(act.articles.len(), 3);
        assert_eq!(act.articles[0].num.as_deref(), Some("1"));
        assert!(!act.articles[0].text.is_empty());
        assert_eq!(
            act.contract().source_url.as_str(),
            "https://www.legifrance.gouv.fr/jorf/id/JORFTEXT000053173986"
        );
        // `id` porte `_01-01-2999`, compté une fois comme suffixe amont retiré.
        assert_eq!(diags.upstream_suffix_stripped, 1);
        assert_eq!((diags.id_mismatch, diags.toc_dropped), (0, 0));

        // 2. Arrêté taux d'intérêt légal (hasLoda = true, 3 articles).
        let (act, _) = map_raw(ARRETE_TAUX, "JORFTEXT000054341315");
        let act = act.unwrap();
        assert_eq!(act.body.nature.as_deref(), Some("ARRETE"));
        assert_eq!(act.has_consolidated_version, Some(true));
        assert_eq!(act.articles.len(), 3);

        // 3. Avis usure sans LODA (hasLoda = false, ELI null, 1 article non numéroté).
        let (act, _) = map_raw(SANS_LODA, "JORFTEXT000055064545");
        let act = act.unwrap();
        assert_eq!(act.body.nature.as_deref(), Some("AVIS"));
        assert_eq!(act.has_consolidated_version, Some(false));
        assert_eq!(act.eli, None);
        assert_eq!(act.articles.len(), 1);
        assert_eq!(act.articles[0].num, None);
        assert!(!act.articles[0].text.is_empty());
    }

    #[test]
    fn sections_preserve_path_and_enforce_depth_cap() {
        let dto = ConsultTextDto {
            id: text!("JORFTEXT000054341315"),
            inap: Some(true),
            dereferenced: Some(true),
            sections: vec![TocSectionDto {
                title: text!("Titre Ier"),
                articles: vec![TocArticleDto {
                    num: text!("1"),
                    content: text!("<p>Texte 1.</p>"),
                    ..Default::default()
                }],
                sections: vec![TocSectionDto {
                    title: text!("  "),
                    articles: vec![TocArticleDto {
                        num: text!("2"),
                        content: text!("<p>Texte 2.</p>"),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut diags = Diagnostics::default();
        let mapped = jorf(dto, &jorf_id("JORFTEXT000054341315"), &mut diags).unwrap();
        assert!(mapped.inap && mapped.dereferenced);
        assert_eq!(mapped.articles.len(), 2);
        assert_eq!(mapped.articles[0].section_path, ["Titre Ier"]);
        assert_eq!(mapped.articles[0].text.as_str(), "Texte 1.");
        assert_eq!(mapped.articles[1].section_path, ["Titre Ier"]);
        assert_eq!(mapped.articles[1].text.as_str(), "Texte 2.");

        // Profondeur exacte `TOC_MAX_DEPTH` : acceptée.
        let mut exact_sections = Vec::new();
        for _ in 0..TOC_MAX_DEPTH {
            exact_sections = vec![TocSectionDto {
                title: text!("S"),
                sections: exact_sections,
                ..Default::default()
            }];
        }
        let exact = ConsultTextDto {
            id: text!("JORFTEXT000054341315"),
            sections: exact_sections,
            ..Default::default()
        };
        assert!(jorf(exact, &jorf_id("JORFTEXT000054341315"), &mut Diagnostics::default()).is_ok());

        // Profondeur au-delà de `TOC_MAX_DEPTH` : `Decode`.
        let mut sections = Vec::new();
        for _ in 0..=TOC_MAX_DEPTH {
            sections = vec![TocSectionDto { title: text!("S"), sections, ..Default::default() }];
        }
        let deep =
            ConsultTextDto { id: text!("JORFTEXT000054341315"), sections, ..Default::default() };
        let err =
            jorf(deep, &jorf_id("JORFTEXT000054341315"), &mut Diagnostics::default()).unwrap_err();
        assert_eq!(
            err,
            CorpusError::Decode {
                detail: "/consult/jorf: sections: table of contents too deep".to_owned()
            }
        );
        // Garde active à toute profondeur strictement supérieure à `TOC_MAX_DEPTH`.
        let deeper = collect_sections(
            &[TocSectionDto::default()],
            TOC_MAX_DEPTH + 2,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Diagnostics::default(),
        )
        .unwrap_err();
        assert_eq!(deeper, err);
    }

    #[test]
    fn empty_or_invalid_jorf_responses_map_to_not_found_or_decode() {
        let mut diags = Diagnostics::default();
        assert_eq!(
            jorf(ConsultTextDto::default(), &jorf_id("JORFTEXT000054341315"), &mut diags),
            Err(CorpusError::NotFound { what: JORF.to_owned() })
        );
        assert_eq!(diags, Diagnostics::default());

        let bad_id = ConsultTextDto { id: text!("LEGITEXT000033205014"), ..Default::default() };
        assert_eq!(
            jorf(bad_id, &jorf_id("JORFTEXT000054341315"), &mut Diagnostics::default()),
            Err(CorpusError::Decode { detail: "/consult/jorf: id: invalid identifier".to_owned() })
        );

        let invalid_chronicle = ConsultTextDto {
            id: text!("JORFTEXT000054341315"),
            cid: text!("NOT_AN_ID"),
            ..Default::default()
        };
        assert_eq!(
            jorf(invalid_chronicle, &jorf_id("JORFTEXT000054341315"), &mut Diagnostics::default()),
            Err(CorpusError::Decode {
                detail: "/consult/jorf: cid: invalid identifier".to_owned()
            })
        );

        let too_big = "a".repeat(16_000_001);
        let root_too_big = ConsultTextDto {
            id: text!("JORFTEXT000054341315"),
            articles: vec![TocArticleDto {
                num: text!("1"),
                content: Some(too_big),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            jorf(root_too_big, &jorf_id("JORFTEXT000054341315"), &mut Diagnostics::default()),
            Err(CorpusError::Decode {
                detail: "/consult/jorf: articles[].content: text too large".to_owned()
            })
        );

        let section_too_big = ConsultTextDto {
            id: text!("JORFTEXT000054341315"),
            sections: vec![TocSectionDto {
                title: text!("Titre"),
                articles: vec![TocArticleDto {
                    num: text!("1"),
                    content: Some("a".repeat(16_000_001)),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            jorf(section_too_big, &jorf_id("JORFTEXT000054341315"), &mut Diagnostics::default()),
            Err(CorpusError::Decode {
                detail: "/consult/jorf: articles[].content: text too large".to_owned()
            })
        );
    }
}
