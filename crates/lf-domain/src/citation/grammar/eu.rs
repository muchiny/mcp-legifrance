//! Grammaire des références européennes résolubles : identifiants `CELEX:…`, `HUDOC:…` et
//! conversion déterministe des actes numérotés de l'Union européenne (`règlement`, `directive`,
//! `décision`) en numéro CELEX.

use crate::citation::normalize::Normalized;
use crate::citation::scan::{Anchor, AnchorClass};
use crate::citation::types::{CitationRef, EuCite};
use crate::eu::{CELEX_MAX_BYTES, CelexId, EuDocId, HUDOC_ID_MAX_BYTES, HudocId};

use super::Candidate;

/// Candidats tirés des ancres `CELEX:` et `HUDOC:`.
pub(crate) fn scan(n: &Normalized, anchors: &[Anchor]) -> Vec<Candidate> {
    let mut found = Vec::new();
    for anchor in anchors.iter().filter(|a| a.class == AnchorClass::EuId) {
        let Some((end, id)) = parse_at(&n.text, anchor.range.start, anchor.range.end) else {
            continue;
        };
        let range = n.orig_range(anchor.range.start..end);
        found.push(Candidate::new(range, CitationRef::Eu(EuCite { id, article_mentioned: false })));
    }
    found
}

/// Lit un identifiant `CELEX:…` ou `HUDOC:…` qui commence à `start` et dont le préfixe s'achève à
/// `after_prefix`.
fn parse_at(text: &str, start: usize, after_prefix: usize) -> Option<(usize, EuDocId)> {
    let (prefix, tail) = text.get(start..)?.split_at_checked(after_prefix - start)?;
    if prefix.eq_ignore_ascii_case("celex:") {
        let raw_len = tail
            .bytes()
            .take(CELEX_MAX_BYTES)
            .take_while(|&b| b.is_ascii_alphanumeric() || matches!(b, b'(' | b')' | b'_' | b'-'))
            .count();
        let len = trim_unbalanced_closing_parens(&tail[..raw_len]);
        let end = after_prefix + len;
        if !word_end(text, end) {
            return None;
        }
        let celex = CelexId::parse(&tail[..len]).ok()?;
        Some((end, EuDocId::Celex(celex)))
    } else {
        let len = tail
            .bytes()
            .take(HUDOC_ID_MAX_BYTES)
            .take_while(|&b| b.is_ascii_digit() || b == b'-')
            .count();
        let end = after_prefix + len;
        if !word_end(text, end) {
            return None;
        }
        let hudoc = HudocId::parse(&tail[..len]).ok()?;
        Some((end, EuDocId::Hudoc(hudoc)))
    }
}

/// Retire en fin de CELEX les `)` qui ferment une parenthèse ouverte avant `CELEX:` (ex.
/// `(CELEX:32016R0679)`), tout en gardant un suffixe équilibré comme `52012XX0630(01)`.
fn trim_unbalanced_closing_parens(s: &str) -> usize {
    let mut len = s.len();
    while s[..len].ends_with(')') {
        let opens = s[..len].bytes().filter(|&b| b == b'(').count();
        let closes = s[..len].bytes().filter(|&b| b == b')').count();
        if closes > opens {
            len -= 1;
        } else {
            break;
        }
    }
    len
}

/// Frontière de mot en fin d'identifiant : fin de texte ou caractère non alphanumérique.
fn word_end(text: &str, at: usize) -> bool {
    text.get(at..).and_then(|s| s.chars().next()).is_none_or(|c| !c.is_alphanumeric())
}

/// Convertit le numéro d'un acte dérivé de l'Union européenne (`kind_letter` vaut `'R'` pour un
/// règlement, `'L'` pour une directive, `'D'` pour une décision) en numéro CELEX du secteur 3.
///
/// Gère les trois formats officiels :
/// - `AAAA/NNNN` (ex. `2016/679`, `2000/31/CE`, `2011/833/UE`) → `3AAAA<kind>NNNN` ;
/// - `NNNN/AAAA` antérieur à 2015 (ex. `593/2008`, `1215/2012`, `44/2001`) → `3AAAA<kind>NNNN` ;
/// - `AA/NNNN` antérieur à 1999 (ex. `85/374/CEE`) → `319AA<kind>NNNN`.
pub(crate) fn eu_act_to_celex(kind_letter: char, raw_number: &str) -> Option<CelexId> {
    let (a, rest) = raw_number.split_once('/')?;
    let b = rest.split_once('/').map_or(rest, |(head, _)| head);
    let a_val = a.parse::<u16>().ok()?;
    let b_val = b.parse::<u16>().ok()?;
    let (year, num) = if a.len() == 4 && (1957..=2100).contains(&a_val) && b_val > 0 {
        (a_val, b_val)
    } else if b.len() == 4 && (1957..=2014).contains(&b_val) && a_val > 0 {
        (b_val, a_val)
    } else if a.len() == 2 && (57..=99).contains(&a_val) && b_val > 0 {
        (1900 + a_val, b_val)
    } else {
        return None;
    };
    CelexId::parse(&format!("3{year:04}{kind_letter}{num:04}")).ok()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::citation::normalize::{Steps, normalize};
    use crate::citation::parse;

    fn eu_hits(input: &str) -> Vec<(&str, EuCite)> {
        parse(input)
            .into_iter()
            .filter_map(|c| match c.value {
                CitationRef::Eu(cite) => Some((&input[c.span.start..c.span.end], cite)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn recognizes_celex_and_hudoc_in_prose_and_parentheses() {
        assert_eq!(
            eu_hits(
                "Voir art. 9 du code civil, (CELEX:32016R0679), CELEX:02006L0112-20250414, CELEX:32016R0679_01, celex:52012XX0630(01) et HUDOC:001-145240."
            ),
            vec![
                (
                    "CELEX:32016R0679",
                    EuCite {
                        id: EuDocId::parse("CELEX:32016R0679").unwrap(),
                        article_mentioned: false,
                    }
                ),
                (
                    "CELEX:02006L0112-20250414",
                    EuCite {
                        id: EuDocId::parse("CELEX:02006L0112-20250414").unwrap(),
                        article_mentioned: false,
                    }
                ),
                (
                    "CELEX:32016R0679_01",
                    EuCite {
                        id: EuDocId::parse("CELEX:32016R0679_01").unwrap(),
                        article_mentioned: false,
                    }
                ),
                (
                    "celex:52012XX0630(01)",
                    EuCite {
                        id: EuDocId::parse("CELEX:52012XX0630(01)").unwrap(),
                        article_mentioned: false,
                    }
                ),
                (
                    "HUDOC:001-145240",
                    EuCite {
                        id: EuDocId::parse("HUDOC:001-145240").unwrap(),
                        article_mentioned: false,
                    }
                ),
            ]
        );
    }

    #[test]
    fn rejects_invalid_or_overlong_eu_ids() {
        assert_eq!(eu_hits("CELEX:1234"), vec![]);
        assert_eq!(eu_hits("HUDOC:01-145240"), vec![]);
        assert_eq!(eu_hits("CELEX:32016R0679_"), vec![]);
        // Identifiant plus long que le plafond (sans frontière de mot à l'offset plafond).
        let overlong_celex = format!("CELEX:32016R{}", "0".repeat(40));
        assert_eq!(eu_hits(&overlong_celex), vec![]);
        let overlong_hudoc = format!("HUDOC:001-{}", "1".repeat(20));
        assert_eq!(eu_hits(&overlong_hudoc), vec![]);
        // Ancre hors bornes ignorée.
        let n = normalize("CELEX:32016R0679", Steps::default());
        assert_eq!(scan(&n, &[Anchor { class: AnchorClass::EuId, range: 999..1000 }]), vec![]);
        assert_eq!(scan(&n, &[Anchor { class: AnchorClass::EuId, range: 0..999 }]), vec![]);
    }

    #[test]
    fn converts_eu_act_numbers_to_celex() {
        assert_eq!(eu_act_to_celex('R', "2016/679"), Some(CelexId::parse("32016R0679").unwrap()));
        assert_eq!(eu_act_to_celex('R', "1957/1"), Some(CelexId::parse("31957R0001").unwrap()));
        assert_eq!(eu_act_to_celex('R', "2100/1"), Some(CelexId::parse("32100R0001").unwrap()));
        assert_eq!(eu_act_to_celex('L', "2000/31/CE"), Some(CelexId::parse("32000L0031").unwrap()));
        assert_eq!(eu_act_to_celex('L', "85/374/CEE"), Some(CelexId::parse("31985L0374").unwrap()));
        assert_eq!(eu_act_to_celex('L', "57/1/CEE"), Some(CelexId::parse("31957L0001").unwrap()));
        assert_eq!(eu_act_to_celex('L', "99/1/CE"), Some(CelexId::parse("31999L0001").unwrap()));
        assert_eq!(eu_act_to_celex('R', "593/2008"), Some(CelexId::parse("32008R0593").unwrap()));
        assert_eq!(eu_act_to_celex('R', "1/1957"), Some(CelexId::parse("31957R0001").unwrap()));
        assert_eq!(eu_act_to_celex('R', "1/2014"), Some(CelexId::parse("32014R0001").unwrap()));
        assert_eq!(
            eu_act_to_celex('D', "2011/833/UE"),
            Some(CelexId::parse("32011D0833").unwrap())
        );
        // Hors bornes ou ambigus -> None.
        assert_eq!(eu_act_to_celex('R', "02016/679"), None);
        assert_eq!(eu_act_to_celex('R', "593/02008"), None);
        assert_eq!(eu_act_to_celex('L', "085/374"), None);
        assert_eq!(eu_act_to_celex('R', "12/34"), None);
        assert_eq!(eu_act_to_celex('R', "56/34"), None);
        assert_eq!(eu_act_to_celex('R', "1956/1"), None);
        assert_eq!(eu_act_to_celex('R', "2101/1"), None);
        assert_eq!(eu_act_to_celex('R', "1/1956"), None);
        assert_eq!(eu_act_to_celex('R', "1/2015"), None);
        assert_eq!(eu_act_to_celex('R', "2016/0"), None);
        assert_eq!(eu_act_to_celex('R', "0/2008"), None);
        assert_eq!(eu_act_to_celex('L', "85/0"), None);
        assert_eq!(eu_act_to_celex('R', "2016"), None);
        assert_eq!(eu_act_to_celex('R', "abc/679"), None);
        assert_eq!(eu_act_to_celex('R', "2016/abc"), None);
    }
}
