//! Lecture des versions historiques sur `bofip.impots.gouv.fr` (ADR-0042, V-286).
//!
//! Deux blocs stables du site Drupal `bofip.impots.gouv.fr`, vérifiés sur 14 pages 2012–2026
//! (1 à 15 versions) sans dépendance HTML externe :
//!
//! 1. le sélecteur de versions `id="block-affichageversionsboiblock"` jusqu'au premier
//!    `</fieldset>`, qui liste chaque version publiée (`Version en vigueur du JJ/MM/AAAA à
//!    aujourd'hui` ou `au JJ/MM/AAAA`) et son permalien daté ;
//! 2. l'article `<article class="bofip-content …" data-legalid="…" data-pgpid="…">` portant
//!    le titre `<h1>` (avant le corps) et le corps `<div class="field--name-body">…</div>`,
//!    extrait par comptage de profondeur des `<div>` imbriqués (en ignorant commentaires HTML,
//!    `<script>`/`<style>` et guillemets d'attributs), puis converti par [`LongText::from_html`].
//!
//! Aucune E/S ni réseau : tout est pur.

use crate::date::CivilDate;
use crate::error::DomainError;
use crate::text::LongText;

use super::id::{BoiId, PublicationId};
use super::url::{BofipUrl, Permalink};

/// Premier jour du BOFiP-Impôts opposable (mentions légales § II–III, ADR-0042).
pub const BOFIP_EPOCH_ISO: &str = "2012-09-12";

/// Plafond de versions retenues par page : au-delà, le lecteur s'arrête en temps linéaire
/// (les pages mesurées en comptent 1 à 15 ; 200 laisse une marge large sans allocation libre).
pub const VERSIONS_MAX: usize = 200;

/// Marqueur du bloc Drupal qui liste les versions publiées d'une page du BOFiP.
const VERSIONS_BLOCK_MARKER: &str = r#"id="block-affichageversionsboiblock""#;

/// Une version publiée d'une publication du BOFiP, lue dans le sélecteur de versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctrineVersion {
    /// Début de validité de cette version (inclus).
    pub valid_from: CivilDate,
    /// Fin de validité (exclus : date d'effet de la version suivante) ; `None` pour la version
    /// en vigueur aujourd'hui.
    pub valid_to: Option<CivilDate>,
    /// Permalien daté validé par [`Permalink::parse`].
    pub source_url: BofipUrl,
}

/// Contenu extrait d'une page historique de `bofip.impots.gouv.fr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoricalPage {
    /// Titre de la version lue (`<h1>` avant le corps dans `<article class="bofip-content …">`),
    /// nettoyé sur une ligne ; `None` si la balise manque ou est vide.
    pub title: Option<String>,
    /// Corps canonique converti par [`LongText::from_html`].
    pub text: LongText,
}

/// Vrai si `date` précède le lancement du BOFiP-Impôts (`2012-09-12`).
#[must_use]
pub fn is_before_bofip_epoch(date: CivilDate) -> bool {
    (date.year(), date.month(), date.day()) < (2012, 9, 12)
}

/// Lit les versions publiées dans le bloc `block-affichageversionsboiblock` de `html`, triées de
/// la plus récente à la plus ancienne (la version courante en premier à date égale).
///
/// Ne retient que les liens conformes à [`Permalink::parse`] portant `expected_publication` et
/// une période valide (`du JJ/MM/AAAA à aujourd'hui` ou `du JJ/MM/AAAA au JJ/MM/AAAA`).
#[must_use]
pub fn parse_version_list(html: &str, expected_publication: PublicationId) -> Vec<DoctrineVersion> {
    let Some((_, after_id)) = html.split_once(VERSIONS_BLOCK_MARKER) else {
        return Vec::new();
    };
    let Some((block, _)) = split_once_ascii_ci(after_id, "</fieldset>") else {
        return Vec::new();
    };

    let mut versions = Vec::new();
    let mut pos = 0;
    while let Some((_, tag, after_open)) = next_tag(block, pos) {
        pos = after_open;
        if !is_open_tag(tag, "a") {
            continue;
        }
        let (_, attrs) = tag_parts(tag);
        let after_slice = block.split_at(after_open).1;
        let Some((label, _)) = split_once_ascii_ci(after_slice, "</a>") else {
            break;
        };
        pos = after_open.saturating_add(label.len()).saturating_add(4);

        if let Some(version) = parse_version_link(attrs, label, expected_publication)
            && !versions.iter().any(|existing: &DoctrineVersion| {
                existing.valid_from == version.valid_from && existing.valid_to == version.valid_to
            })
        {
            versions.push(version);
            if versions.len() == VERSIONS_MAX {
                break;
            }
        }
    }

    versions.sort_by(|a, b| {
        b.valid_from
            .cmp(&a.valid_from)
            .then_with(|| a.valid_to.is_some().cmp(&b.valid_to.is_some()))
            .then_with(|| b.valid_to.cmp(&a.valid_to))
    });
    versions
}

/// Sélectionne la version en vigueur à `target` sur l'intervalle semi-ouvert
/// `[valid_from, valid_to)`.
///
/// Si `versions` est issu de [`parse_version_list`] (trié du plus récent au plus ancien), une
/// correction publiée le même jour (`[d, d)` suivie de `[d, d2)`) sélectionne bien la seconde.
#[must_use]
pub fn select_version(versions: &[DoctrineVersion], target: CivilDate) -> Option<&DoctrineVersion> {
    versions.iter().find(|version| {
        version.valid_from <= target && version.valid_to.is_none_or(|end| target < end)
    })
}

/// Extrait le titre et le corps canonique d'une page historique de `bofip.impots.gouv.fr`.
///
/// Renvoie `Ok(None)` si `<article class="bofip-content …">` ou `<div class="field--name-body">`
/// manque, ou si `data-legalid` ou `data-pgpid` manque ou contredit `expected_id` ou
/// `expected_publication`.
///
/// # Errors
///
/// [`DomainError::TextTooLarge`] si le texte converti dépasse [`LongText::MAX_CHARS`].
pub fn parse_historical_page(
    html: &str,
    expected_id: &BoiId,
    expected_publication: PublicationId,
) -> Result<Option<HistoricalPage>, DomainError> {
    let Some((attrs, article)) = find_bofip_article(html) else {
        return Ok(None);
    };
    let Some(legal_id) = extract_attr(attrs, "data-legalid") else {
        return Ok(None);
    };
    if BoiId::parse(legal_id).ok().as_ref() != Some(expected_id) {
        return Ok(None);
    }
    let Some(pgp_id) = extract_attr(attrs, "data-pgpid") else {
        return Ok(None);
    };
    if pgp_id != format!("{expected_publication}-PGP") {
        return Ok(None);
    }
    let Some((body_start, body_html)) = extract_body_div(article) else {
        return Ok(None);
    };
    let text = LongText::from_html(body_html)?;
    let header = article.split_at(body_start).0;
    let title = extract_h1_title(header)?;
    Ok(Some(HistoricalPage { title, text }))
}

/// Construit une [`DoctrineVersion`] à partir des attributs et du libellé d'un lien `<a>`.
fn parse_version_link(
    attrs: &str,
    label: &str,
    expected_publication: PublicationId,
) -> Option<DoctrineVersion> {
    let href = extract_attr(attrs, "href")?;
    let link = Permalink::parse(href)?;
    if link.publication_id != expected_publication {
        return None;
    }
    let source_url = link.url?;
    let (valid_from, valid_to) = parse_period(label)?;
    Some(DoctrineVersion { valid_from, valid_to, source_url })
}

/// Lit la période d'un libellé de version (`Version en vigueur du JJ/MM/AAAA à aujourd&#039;hui`
/// ou `Version en vigueur du JJ/MM/AAAA au JJ/MM/AAAA`).
fn parse_period(label: &str) -> Option<(CivilDate, Option<CivilDate>)> {
    let (_, after_du) = label.split_once("du ")?;
    let trimmed = after_du.trim_start();
    let (start_token, rest) = trimmed.split_once(char::is_whitespace)?;
    let valid_from = CivilDate::from_french(start_token)?;
    let rest = rest.trim_start();
    if let Some(after_au) = rest.strip_prefix("au ") {
        let end_token = after_au.split_whitespace().next()?;
        let valid_to = CivilDate::from_french(end_token)?;
        return (valid_from <= valid_to).then_some((valid_from, Some(valid_to)));
    }
    rest.contains("aujourd").then_some((valid_from, None))
}

/// Trouve `<article …bofip-content…>…</article>` et renvoie `(attributs, contenu)`.
fn find_bofip_article(html: &str) -> Option<(&str, &str)> {
    let mut pos = 0;
    while let Some((_, tag, after_open)) = next_tag(html, pos) {
        pos = after_open;
        if !is_open_tag(tag, "article") {
            continue;
        }
        let (_, attrs) = tag_parts(tag);
        if extract_attr(attrs, "class").is_some_and(|class| has_css_class(class, "bofip-content")) {
            let mut end_pos = after_open;
            while let Some((close_start, inner_tag, next_pos)) = next_tag(html, end_pos) {
                if is_close_tag(inner_tag, "article") {
                    let body = html.split_at(close_start).0.split_at(after_open).1;
                    return Some((attrs, body));
                }
                end_pos = next_pos;
            }
            return None;
        }
    }
    None
}

/// Extrait le titre du premier `<h1>…</h1>` dans l'en-tête d'`article`, nettoyé sur une ligne
/// en une seule passe de décodage d'entités (via [`LongText::from_html`]).
fn extract_h1_title(header: &str) -> Result<Option<String>, DomainError> {
    let mut pos = 0;
    while let Some((_, tag, after_open)) = next_tag(header, pos) {
        pos = after_open;
        if !is_open_tag(tag, "h1") {
            continue;
        }
        let mut end_pos = after_open;
        while let Some((close_start, inner_tag, next_pos)) = next_tag(header, end_pos) {
            if is_close_tag(inner_tag, "h1") {
                let inner = header.split_at(close_start).0.split_at(after_open).1;
                let decoded = LongText::from_html(inner)?;
                let cleaned = decoded.as_str().split_whitespace().collect::<Vec<_>>().join(" ");
                return Ok((!cleaned.is_empty()).then_some(cleaned));
            }
            end_pos = next_pos;
        }
        return Ok(None);
    }
    Ok(None)
}

/// Extrait la position et le contenu interne du `<div class="…field--name-body…">…</div>` par
/// comptage de la profondeur des balises `div` imbriquées (insensible à la casse ASCII).
fn extract_body_div(article: &str) -> Option<(usize, &str)> {
    let mut pos = 0;
    while let Some((tag_start, tag, after_open)) = next_tag(article, pos) {
        pos = after_open;
        if !is_open_tag(tag, "div") {
            continue;
        }
        let (_, attrs) = tag_parts(tag);
        if extract_attr(attrs, "class")
            .is_some_and(|class| has_css_class(class, "field--name-body"))
        {
            let inner = balanced_div_inner(article.split_at(after_open).1)?;
            return Some((tag_start, inner));
        }
    }
    None
}

/// Retourne la tranche avant le `</div>` qui ferme le niveau 1 ouvert juste avant `html`, en
/// sautant commentaires HTML, `<script>` et `<style>`.
fn balanced_div_inner(html: &str) -> Option<&str> {
    let mut depth: usize = 1;
    let mut pos: usize = 0;
    while let Some((tag_start, tag, next_pos)) = next_tag(html, pos) {
        pos = next_pos;
        if is_close_tag(tag, "div") {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(html.split_at(tag_start).0);
            }
        } else if is_open_tag(tag, "div") && !tag.trim_end().ends_with('/') {
            depth = depth.saturating_add(1);
        }
    }
    None
}

/// Avance dans `html` depuis `pos` jusqu'à la prochaine balise hors commentaires (`<!-- … -->`)
/// et éléments bruts (`<script>`, `<style>`), en respectant les guillemets d'attributs pour
/// localiser le `>` fermant. Renvoie `(debut_chevron, contenu_balise, apres_chevron)`.
fn next_tag(html: &str, mut pos: usize) -> Option<(usize, &str, usize)> {
    while let Some(rel) = html.split_at(pos).1.find('<') {
        let tag_start = pos.saturating_add(rel);
        let after_lt = html.split_at(tag_start.saturating_add(1)).1;
        if let Some(after_comment) = after_lt.strip_prefix("!--") {
            let end_rel = after_comment.find("-->")?;
            pos = tag_start.saturating_add(4).saturating_add(end_rel).saturating_add(3);
            continue;
        }
        let gt_rel = find_tag_end(after_lt)?;
        let tag = after_lt.split_at(gt_rel).0;
        let next_pos = tag_start.saturating_add(1).saturating_add(gt_rel).saturating_add(1);
        if is_open_tag(tag, "script") {
            let (before, _) = split_once_ascii_ci(html.split_at(next_pos).1, "</script>")?;
            pos = next_pos.saturating_add(before.len()).saturating_add(9);
            continue;
        }
        if is_open_tag(tag, "style") {
            let (before, _) = split_once_ascii_ci(html.split_at(next_pos).1, "</style>")?;
            pos = next_pos.saturating_add(before.len()).saturating_add(8);
            continue;
        }
        return Some((tag_start, tag, next_pos));
    }
    None
}

/// Indice du premier `>` hors guillemets simples ou doubles dans `after_lt`.
fn find_tag_end(after_lt: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (index, &byte) in after_lt.as_bytes().iter().enumerate() {
        if let Some(open) = quote {
            if byte == open {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(index);
        }
    }
    None
}

/// Coupe `haystack` sur la première occurrence de `needle` (ASCII pur, insensible à la casse).
fn split_once_ascii_ci<'a>(haystack: &'a str, needle: &str) -> Option<(&'a str, &'a str)> {
    let pos = haystack
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))?;
    let (before, rest) = haystack.split_at(pos);
    Some((before, rest.split_at(needle.len()).1))
}

/// Sépare le nom de la balise de ses attributs (coupe au premier blanc ASCII ou `/`).
fn tag_parts(tag: &str) -> (&str, &str) {
    let len = tag.bytes().take_while(|b| !b.is_ascii_whitespace() && *b != b'/').count();
    tag.split_at(len)
}

/// Vrai si `tag` (entre `<` et `>`) est une balise ouvrante `name` (insensible à la casse ASCII).
fn is_open_tag(tag: &str, name: &str) -> bool {
    tag_parts(tag).0.eq_ignore_ascii_case(name)
}

/// Vrai si `tag` (entre `<` et `>`) est une balise fermante `/name` (insensible à la casse ASCII).
fn is_close_tag(tag: &str, name: &str) -> bool {
    let Some(rest) = tag.strip_prefix('/') else {
        return false;
    };
    let (found, tail) = tag_parts(rest);
    found.eq_ignore_ascii_case(name) && tail.trim().is_empty()
}

/// Vrai si la liste de classes CSS `classes` (séparées par des blancs) contient exactement `target`.
fn has_css_class(classes: &str, target: &str) -> bool {
    classes.split_whitespace().any(|token| token == target)
}

/// Lit la valeur d'un attribut HTML `target` dans `attrs` (borné à une balise), en sautant les
/// valeurs entre guillemets des attributs précédents pour qu'une valeur d'attribut ne puisse pas
/// usurper un nom d'attribut.
fn extract_attr<'a>(attrs: &'a str, target: &str) -> Option<&'a str> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let name_len = rest
            .bytes()
            .take_while(|b| !b.is_ascii_whitespace() && *b != b'=' && *b != b'/')
            .count();
        if name_len == 0 {
            // Premier octet garanti ASCII (`=` ou `/`) car `rest` est non vide et sans blanc initial.
            rest = rest.split_at(1).1;
            continue;
        }
        let (name, after_name) = rest.split_at(name_len);
        let after_ws = after_name.trim_start();
        let Some(after_eq) = after_ws.strip_prefix('=') else {
            rest = after_ws;
            continue;
        };
        let val_start = after_eq.trim_start();
        let (value, tail) = if let Some(inner) = val_start.strip_prefix('"') {
            inner.split_once('"')?
        } else if let Some(inner) = val_start.strip_prefix('\'') {
            inner.split_once('\'')?
        } else {
            let len = val_start.bytes().take_while(|b| !b.is_ascii_whitespace()).count();
            val_start.split_at(len)
        };
        if name.eq_ignore_ascii_case(target) {
            return Some(value);
        }
        rest = tail;
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    use super::*;

    fn d(y: u16, m: u8, day: u8) -> CivilDate {
        CivilDate::new(y, m, day).unwrap()
    }

    fn pub_id(n: u32) -> PublicationId {
        PublicationId::new(n).unwrap()
    }

    fn boi(s: &str) -> BoiId {
        BoiId::parse(s).unwrap()
    }

    fn version(from: CivilDate, to: Option<CivilDate>, suffix: &str) -> DoctrineVersion {
        let raw = format!(
            "https://bofip.impots.gouv.fr/bofip/3369-PGP.html/identifiant=BOI-ENR-DMTG-10-50-20-{suffix}"
        );
        DoctrineVersion {
            valid_from: from,
            valid_to: to,
            source_url: Permalink::parse(&raw).unwrap().url.unwrap(),
        }
    }

    #[test]
    fn bofip_epoch_boundary_is_2012_09_12() {
        assert!(is_before_bofip_epoch(d(2012, 9, 11)));
        assert!(is_before_bofip_epoch(d(2011, 12, 31)));
        assert!(!is_before_bofip_epoch(d(2012, 9, 12)));
        assert!(!is_before_bofip_epoch(d(2026, 4, 7)));
    }

    #[test]
    fn parse_version_list_reads_current_and_past_periods_and_sorts_newest_first() {
        let html = r#"
          <div id="block-affichageversionsboiblock">
            <fieldset>
              <ul>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html/identifiant%3DBOI-ENR-DMTG-10-50-20-20120912">Version en vigueur du 12/09/2012 au 21/01/2013</a></li>
                <li><a href='https://bofip.impots.gouv.fr/bofip/3369-PGP.html/identifiant%3DBOI-ENR-DMTG-10-50-20-20230524'>Version en vigueur du 24/05/2023 à aujourd&#039;hui</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html/identifiant%3DBOI-ENR-DMTG-10-50-20-20130121">Version en vigueur du 21/01/2013 au 24/05/2023</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html/identifiant%3DBOI-ENR-DMTG-10-50-20-20130121">Version en vigueur du 21/01/2013 au 24/05/2023</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/9999-PGP.html/identifiant%3DBOI-AUTRE-20130121">Version en vigueur du 21/01/2013 au 24/05/2023</a></li>
                <li><a href="https://evil.example/bofip/3369-PGP.html">Version en vigueur du 01/01/2015 au 01/01/2016</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html?bad=1">Version en vigueur du 01/01/2015 au 01/01/2016</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html">Version inversée du 24/05/2023 au 21/01/2013</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html">Texte sans date</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html">du 99/99/2020 au 01/01/2021</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html">du 01/01/2020 au 99/99/2021</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html">du 01/01/2020 au   </a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html">du 01/01/2020</a></li>
                <li><a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html">du 01/01/2020 autre texte</a></li>
                <li><a class="no-href">Version en vigueur du 01/01/2020 au 01/01/2021</a></li>
              </ul>
            </fieldset>
            <a href="https://bofip.impots.gouv.fr/bofip/3369-PGP.html">Version en vigueur du 01/01/2025 au 01/01/2026</a>
          </div>
        "#;
        let versions = parse_version_list(html, pub_id(3369));
        assert_eq!(versions.len(), 3);
        assert_eq!((versions[0].valid_from, versions[0].valid_to), (d(2023, 5, 24), None));
        assert_eq!(
            (versions[1].valid_from, versions[1].valid_to),
            (d(2013, 1, 21), Some(d(2023, 5, 24)))
        );
        assert_eq!(
            (versions[2].valid_from, versions[2].valid_to),
            (d(2012, 9, 12), Some(d(2013, 1, 21)))
        );
    }

    #[test]
    fn parse_version_list_handles_missing_truncated_and_capped_blocks() {
        assert_eq!(parse_version_list("<html></html>", pub_id(1)), Vec::new());
        assert_eq!(
            parse_version_list(r#"<div id="block-affichageversionsboiblock">sans fin"#, pub_id(1)),
            Vec::new()
        );
        let broken_tag =
            r#"<div id="block-affichageversionsboiblock"><fieldset><a href="x"</fieldset>"#;
        assert_eq!(parse_version_list(broken_tag, pub_id(1)), Vec::new());
        let broken_close = r#"<div id="block-affichageversionsboiblock"><fieldset><a href="x">non fermé</fieldset>"#;
        assert_eq!(parse_version_list(broken_close, pub_id(1)), Vec::new());

        // Plafond VERSIONS_MAX : au-delà de 200 versions distinctes, s'arrête proprement.
        let mut many = String::from(r#"<div id="block-affichageversionsboiblock"><fieldset>"#);
        for i in 0..(VERSIONS_MAX + 5) {
            let year = 2013_u16 + u16::try_from(i / 12).unwrap();
            let month = 1_u8 + u8::try_from(i % 12).unwrap();
            let day = 1_u8;
            let next = year + 1;
            let _ = write!(
                many,
                r#"<a href="https://bofip.impots.gouv.fr/bofip/1-PGP.html/v{i}">Version en vigueur du {day:02}/{month:02}/{year} au {day:02}/{month:02}/{next}</a>"#
            );
        }
        many.push_str("</fieldset>");
        assert_eq!(parse_version_list(&many, pub_id(1)).len(), VERSIONS_MAX);
    }

    #[test]
    fn parse_version_list_tie_breaks_same_day_republications() {
        let html = r#"
          <div id="block-affichageversionsboiblock"><fieldset>
            <a href="https://bofip.impots.gouv.fr/bofip/1-PGP.html/v1">Version en vigueur du 10/06/2020 au 10/06/2020</a>
            <a href="https://bofip.impots.gouv.fr/bofip/1-PGP.html/v2">Version en vigueur du 10/06/2020 au 15/06/2020</a>
            <a href="https://bofip.impots.gouv.fr/bofip/1-PGP.html/v3">Version en vigueur du 10/06/2020 à aujourd&#039;hui</a>
          </fieldset>
        "#;
        let versions = parse_version_list(html, pub_id(1));
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[0].valid_to, None);
        assert_eq!(versions[1].valid_to, Some(d(2020, 6, 15)));
        assert_eq!(versions[2].valid_to, Some(d(2020, 6, 10)));
    }

    #[test]
    fn select_version_uses_half_open_intervals() {
        let versions = vec![
            version(d(2023, 5, 24), None, "20230524"),
            version(d(2013, 1, 21), Some(d(2023, 5, 24)), "20130121"),
            version(d(2012, 9, 12), Some(d(2013, 1, 21)), "20120912"),
        ];
        // Avant la première publication : None ; borne haute `valid_to` strictement exclue.
        assert_eq!(select_version(&versions, d(2012, 9, 11)), None);
        assert_eq!(select_version(&versions[2..], d(2013, 1, 21)), None);
        // Jour exact de début (inclus).
        assert_eq!(select_version(&versions, d(2012, 9, 12)), Some(&versions[2]));
        // Jour de transition : appartient à la nouvelle version (valid_to exclu).
        assert_eq!(select_version(&versions, d(2013, 1, 21)), Some(&versions[1]));
        assert_eq!(select_version(&versions, d(2023, 5, 23)), Some(&versions[1]));
        assert_eq!(select_version(&versions, d(2023, 5, 24)), Some(&versions[0]));
        assert_eq!(select_version(&versions, d(2026, 12, 8)), Some(&versions[0]));
    }

    #[test]
    fn parse_historical_page_extracts_title_and_balanced_body_and_guards_identity() {
        let html = r#"
            <html><head>
              <script>var x = '<article class="bofip-content" data-legalid="BOI-SJ-RES-10-10-10" data-pgpid="627-PGP"><div class="field--name-body">leurre</div></article>';</script>
              <style>/* <article class="bofip-content"> */</style>
            </head><body>
              <!-- <article class="bofip-content" data-legalid="BOI-SJ-RES-10-10-10" data-pgpid="627-PGP"><div class="field--name-body">commentaire</div></article> -->
              <article-fake class="bofip-content"></article-fake>
              <article class="other">autre</article>
              <article checked data-class="bofip-content" title='> data-legalid="BOI-LEURRE" ' class="bofip-content full" data-legalid="BOI-SJ-RES-10-10-10" id=article data-pgpid="627-PGP">
                <h10>pas un h1</h10>
                <h1 class="titre">SJ - Garantie &amp; &amp;lt;rescrit&amp;gt;</h1>
                <divider>ignore</divider>
                <div class="meta">ignore</div>
                <div class="field--name-body" title="a > b">
                  <p>Premier paragraphe.</p>
                  <!-- </div> commentaire piégé -->
                  <script>var y = "</div>";</script>
                  <div class="encadre"><p>Texte encadré.</p></DIV>
                  <div/>
                  <p>Dernier paragraphe.</p>
                </div>
                <div class="content-permalien">Permalien à exclure</div>
                <div class="div_serie_precedent">Document précédent</div>
              </article>
            </body></html>
        "#;
        let page =
            parse_historical_page(html, &boi("BOI-SJ-RES-10-10-10"), pub_id(627)).unwrap().unwrap();
        // Une seule passe de décodage d'entités : `&amp;lt;` reste `&lt;`, pas `<`.
        assert_eq!(page.title.as_deref(), Some("SJ - Garantie & &lt;rescrit&gt;"));
        assert_eq!(
            page.text.as_str(),
            "Premier paragraphe.\n\nTexte encadré.\n\nDernier paragraphe."
        );
        assert!(!page.text.as_str().contains("Permalien"));
        assert!(!page.text.as_str().contains("Document précédent"));

        // Garde d'identité : autre legalid ou autre pgpid -> None.
        assert_eq!(parse_historical_page(html, &boi("BOI-AUTRE-10"), pub_id(627)).unwrap(), None);
        assert_eq!(
            parse_historical_page(html, &boi("BOI-SJ-RES-10-10-10"), pub_id(999)).unwrap(),
            None
        );
    }

    #[test]
    fn parse_historical_page_handles_missing_and_malformed_markup() {
        let id_attrs = r#"class="bofip-content" data-legalid="BOI-X" data-pgpid="1-PGP""#;
        // Sans article, identité absente/usurpée, commentaire non fermé, script/style non fermé,
        // article sans fin, sans body div, div non fermé, balise coupée.
        for bad in [
            "<html></html>".to_owned(),
            "<article".to_owned(),
            "<!-- commentaire non fermé".to_owned(),
            "<script>non fermé".to_owned(),
            "<style>non fermé".to_owned(),
            r#"<article class="bofip-content""#.to_owned(),
            // Identité manquante (fail-closed, SA #3) : data-legalid ou data-pgpid absent.
            r#"<article class="bofip-content"><div class="field--name-body"><p>Ok.</p></div></article>"#.to_owned(),
            r#"<article class="bofip-content" data-legalid="BOI-X"><div class="field--name-body"><p>Ok.</p></div></article>"#.to_owned(),
            // Attribut usurpé dans une valeur entre guillemets d'un autre attribut.
            r#"<article class="bofip-content" title=' data-legalid="BOI-X" data-pgpid="1-PGP" '><div class="field--name-body"><p>Ok.</p></div></article>"#.to_owned(),
            // Attributs mal formés (`/` ou `=` orphelins, guillemet non fermé).
            r#"<article / = class="bofip-content" data-legalid="BOI-X" data-pgpid="1-PGP"><div class="sans-fermeture></div></article>"#.to_owned(),
            format!("<article {id_attrs}>sans fin"),
            format!(r#"<article {id_attrs}><div class="autre">x</div></article>"#),
            format!(r#"<article {id_attrs}><div class="field--name-body"</article>"#),
            format!(r#"<article {id_attrs}><div class="field--name-body"><p>non fermé</article>"#),
            format!(r#"<article {id_attrs}><div class="field--name-body"><p>coupé<</article>"#),
            format!("<article {id_attrs}><div</article>"),
            format!("<article {id_attrs}><div class=sans-guillemets></div></article>"),
            format!(r#"<article {id_attrs}><div class="sans-fermeture></div></article>"#),
            format!("<article {id_attrs}><div class='sans-fermeture></div></article>"),
        ] {
            assert_eq!(
                parse_historical_page(&bad, &boi("BOI-X"), pub_id(1)).unwrap(),
                None,
                "{bad}"
            );
        }

        // Sans h1 dans l'en-tête (même si le corps porte un `<h1>`) : accepté, title = None.
        let minimal = format!(
            r#"<article / = {id_attrs}><div class="field--name-body"><h1>Interne</h1><p>Ok.</p><span class="a">x</span></div></article>"#
        );
        let page = parse_historical_page(&minimal, &boi("BOI-X"), pub_id(1)).unwrap().unwrap();
        assert_eq!(page.title, None);
        assert_eq!(page.text.as_str(), "Interne\n\nOk.\n\nx");

        // h1 vide, en fin d'en-tête ou non fermé avant le corps -> title = None.
        for h1_case in [
            format!(
                r#"<article {id_attrs}><h1>   </h1><div class="field--name-body"><p>Ok.</p></div></article>"#
            ),
            format!(
                r#"<article {id_attrs}><h1 class="t"><b>x</b><div class="field--name-body"><p>Ok.</p></div></article>"#
            ),
        ] {
            let p = parse_historical_page(&h1_case, &boi("BOI-X"), pub_id(1)).unwrap().unwrap();
            assert_eq!(p.title, None, "{h1_case}");
            assert_eq!(p.text.as_str(), "Ok.", "{h1_case}");
        }
        assert_eq!(extract_h1_title("<h1"), Ok(None));
        assert_eq!(extract_h1_title("<h1><span>x</span></h1>"), Ok(Some("x".to_owned())));
        assert_eq!(extract_attr(r#"a="non fermé"#, "a"), None);
        assert_eq!(extract_attr("a='non fermé", "a"), None);
        assert_eq!(extract_attr("id=article data-x=42", "id"), Some("article"));
        assert_eq!(extract_attr("id=article data-x=42", "data-x"), Some("42"));

        // Texte ou titre dépassant LongText::MAX_CHARS -> DomainError::TextTooLarge.
        let huge = "a".repeat(usize::try_from(LongText::MAX_CHARS).unwrap() + 1);
        let expected_too_large =
            Err(DomainError::TextTooLarge { chars: u64::from(LongText::MAX_CHARS) + 1 });
        let huge_body = format!(
            r#"<article {id_attrs}><div class="field--name-body"><p>{huge}</p></div></article>"#
        );
        assert_eq!(parse_historical_page(&huge_body, &boi("BOI-X"), pub_id(1)), expected_too_large);
        let huge_h1 = format!(
            r#"<article {id_attrs}><h1>{huge}</h1><div class="field--name-body"><p>Ok.</p></div></article>"#
        );
        assert_eq!(parse_historical_page(&huge_h1, &boi("BOI-X"), pub_id(1)), expected_too_large);

        // `<div` court (balise de 1 ou 2 octets `<a`, `</p>`) et `</divx>` dans le corps.
        let short_tags = format!(
            r#"<article {id_attrs}><div class="field--name-body"><b>gras</b></divx><p>fin</p></div></article>"#
        );
        let p = parse_historical_page(&short_tags, &boi("BOI-X"), pub_id(1)).unwrap().unwrap();
        assert_eq!(p.text.as_str(), "gras\n\nfin");
    }

    #[test]
    fn real_bofip_html_fixtures_parse_cleanly() {
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lf-adapter-bofip/tests/fixtures");
        let cases = [
            ("site-pat-ifi-20180608.html", "BOI-PAT-IFI-20-20-10", 11_303, 1, "PAT - IFI"),
            ("site-enr-dmtg-20230524.html", "BOI-ENR-DMTG-10-50-20", 3_369, 3, "ENR - Mutations"),
            ("site-enr-dmtg-20130121.html", "BOI-ENR-DMTG-10-50-20", 3_369, 3, "ENR - Mutations"),
            ("site-ir-liq-20260407.html", "BOI-IR-LIQ-20-10", 2_491, 15, "IR - Liquidation"),
            ("site-ir-liq-20180126.html", "BOI-IR-LIQ-20-10", 2_491, 15, "IR - Liquidation"),
        ];
        for (file, id, number, count, title_prefix) in cases {
            let html = std::fs::read_to_string(fixtures.join(file)).unwrap();
            let versions = parse_version_list(&html, pub_id(number));
            assert_eq!(versions.len(), count, "{file}");
            assert_eq!(versions[0].valid_to, None, "{file}");
            let page = parse_historical_page(&html, &boi(id), pub_id(number)).unwrap().unwrap();
            assert!(
                page.title.as_deref().unwrap_or_default().starts_with(title_prefix),
                "{file}: {:?}",
                page.title
            );
            assert!(!page.text.is_empty(), "{file}");
            assert!(!page.text.as_str().contains("Permalien du document"), "{file}");
            assert!(!page.text.as_str().contains("Document précédent"), "{file}");
        }
    }

    proptest! {
        /// Sur toute entrée arbitraire, les parseurs ne paniquent jamais et gardent leurs bornes.
        #[test]
        fn html_parsers_never_panic(html in "\\PC{0,300}") {
            let versions = parse_version_list(&html, pub_id(1));
            prop_assert!(versions.len() <= VERSIONS_MAX);
            let _ = parse_historical_page(&html, &boi("BOI-X"), pub_id(1));
        }
    }
}
