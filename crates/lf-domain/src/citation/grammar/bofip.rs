//! Grammaire des références au BOFiP-Impôts (`BOI-…`, date optionnelle `-AAAAMMJJ`, paragraphe
//! optionnel `§ N`) (ADR-0042, Q31).

use crate::citation::normalize::Normalized;
use crate::citation::scan::{Anchor, AnchorClass};
use crate::citation::types::{BofipCite, CitationRef};
use crate::doctrine::BoiId;

use super::Candidate;

/// Candidats BOFiP tirés des ancres `BOI-…`.
pub(crate) fn scan(n: &Normalized, anchors: &[Anchor]) -> Vec<Candidate> {
    let mut found = Vec::new();
    for anchor in anchors.iter().filter(|a| a.class == AnchorClass::Bofip) {
        let Some(raw) = n.text.get(anchor.range.clone()) else {
            continue;
        };
        let Ok(parsed) = BoiId::parse(raw) else {
            continue;
        };
        let (id, version_date) = parsed.split_version_date();
        let (end, paragraph) = trailing_paragraph(&n.text, anchor.range.end)
            .map_or((anchor.range.end, None), |(end, number)| (end, Some(number)));
        let range = n.orig_range(anchor.range.start..end);
        found.push(Candidate::new(
            range,
            CitationRef::Bofip(BofipCite { id, version_date, paragraph }),
        ));
    }
    found
}

/// Paragraphe facultatif qui suit un identifiant BOFiP : `,? WS+ ("§" | "par." | "paragraphe" |
/// "n°") WS? <1..=5 chiffres>` suivi d'une frontière de mot.
fn trailing_paragraph(text: &str, at: usize) -> Option<(usize, u32)> {
    let base = text.get(at..)?;
    let trimmed = base.trim_start_matches(' ');
    let after_sep = trimmed.strip_prefix(',').map_or(trimmed, |s| s.trim_start_matches(' '));
    // Un séparateur ou une espace est exigé avant le marqueur (`BOI-X-10§40` collé est écarté).
    if after_sep.len() == base.len() {
        return None;
    }
    let after_marker = strip_paragraph_marker(after_sep)?;
    let digits_start = after_marker.trim_start_matches(' ');
    let digit_len = digits_start.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=5).contains(&digit_len) {
        return None;
    }
    let (digits, tail) = digits_start.split_at(digit_len);
    let mut tail_chars = tail.chars();
    let first_tail = tail_chars.next();
    if first_tail.is_some_and(char::is_alphanumeric) {
        return None;
    }
    // Ne pas manger un numéro de pourvoi (`21-23.174`), de RG (`24/15215`) ou QPC (`2024-123`)
    // qui suivrait `BOI-…, n° …`.
    if matches!(first_tail, Some('-' | '/' | '.'))
        && tail_chars.next().is_some_and(|c| c.is_ascii_digit())
    {
        return None;
    }
    let number = digits.parse::<u32>().unwrap_or(0);
    if number == 0 {
        return None;
    }
    let end = at + (base.len() - tail.len());
    Some((end, number))
}

/// Retire le marqueur de paragraphe (`§`, `n°`, `N°`, `par.` ou `paragraphe `) en tête de `s`.
fn strip_paragraph_marker(s: &str) -> Option<&str> {
    if let Some(rest) =
        s.strip_prefix('§').or_else(|| s.strip_prefix("n°")).or_else(|| s.strip_prefix("N°"))
    {
        return Some(rest);
    }
    let len = s.bytes().take_while(|b| b.is_ascii_alphabetic() || *b == b'.').count();
    let (head, rest) = s.split_at(len);
    if head.eq_ignore_ascii_case("par.") {
        return Some(rest);
    }
    if head.eq_ignore_ascii_case("paragraphe") && rest.starts_with(' ') {
        return Some(rest);
    }
    None
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::citation::normalize::{Steps, normalize};
    use crate::citation::parse;
    use crate::date::CivilDate;

    fn d(y: u16, m: u8, day: u8) -> CivilDate {
        CivilDate::new(y, m, day).unwrap()
    }

    fn bofip_hits(input: &str) -> Vec<(&str, BofipCite)> {
        parse(input)
            .into_iter()
            .filter_map(|c| match c.value {
                CitationRef::Bofip(cite) => Some((&input[c.span.start..c.span.end], cite)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn recognizes_undated_dated_and_paragraph_bofip_references() {
        assert_eq!(
            bofip_hits("Voir art. 9 du code civil et BOI-ENR-DMTG-10-50-20."),
            vec![(
                "BOI-ENR-DMTG-10-50-20",
                BofipCite {
                    id: BoiId::parse("BOI-ENR-DMTG-10-50-20").unwrap(),
                    version_date: None,
                    paragraph: None,
                },
            )]
        );
        assert_eq!(
            bofip_hits("Selon BOI-SJ-RES-10-10-10-20130718, § 120."),
            vec![(
                "BOI-SJ-RES-10-10-10-20130718, § 120",
                BofipCite {
                    id: BoiId::parse("BOI-SJ-RES-10-10-10").unwrap(),
                    version_date: Some(d(2013, 7, 18)),
                    paragraph: Some(120),
                },
            )]
        );
        for (input, want_span, want_para) in [
            ("BOI-CTX-PREA-10-20 § 40", "BOI-CTX-PREA-10-20 § 40", Some(40)),
            ("BOI-CTX-PREA-10-20 n° 50", "BOI-CTX-PREA-10-20 n° 50", Some(50)),
            ("BOI-CTX-PREA-10-20 N° 60", "BOI-CTX-PREA-10-20 N° 60", Some(60)),
            ("BOI-CTX-PREA-10-20, n° 40. Fin", "BOI-CTX-PREA-10-20, n° 40", Some(40)),
            ("BOI-CTX-PREA-10-20, par. 70", "BOI-CTX-PREA-10-20, par. 70", Some(70)),
            ("BOI-CTX-PREA-10-20 paragraphe 80", "BOI-CTX-PREA-10-20 paragraphe 80", Some(80)),
            ("BOI-BAREME-000001", "BOI-BAREME-000001", None),
        ] {
            let hits = bofip_hits(input);
            assert_eq!(hits.len(), 1, "{input}");
            assert_eq!((hits[0].0, hits[0].1.paragraph), (want_span, want_para), "{input}");
        }
    }

    #[test]
    fn rejects_non_bofip_tokens_and_invalid_paragraph_tails() {
        // Ni mots français ni minuscules ni segment unique.
        for non in ["bois", "boi-ir-10", "BOI-10", "BOI-IR"] {
            assert_eq!(bofip_hits(non), vec![], "{non}");
        }
        // Queues de paragraphe invalides : la référence BOI reste lue sans paragraphe.
        for input in [
            "BOI-IR-LIQ-20-10§40",
            "BOI-IR-LIQ-20-10 § 0",
            "BOI-IR-LIQ-20-10 § 123456",
            "BOI-IR-LIQ-20-10 § 40a",
            "BOI-IR-LIQ-20-10 paragraphe40",
            "BOI-IR-LIQ-20-10 texte 40",
            "BOI-IR-LIQ-20-10 § ",
            // Numéros de pourvoi, de RG ou QPC adjacents après `n°` : jamais absorbés.
            "BOI-IR-LIQ-20-10, n° 21-23.174",
            "BOI-IR-LIQ-20-10, n° 24/15215",
            "BOI-IR-LIQ-20-10, n° 12.345",
        ] {
            let hits = bofip_hits(input);
            assert_eq!(hits.len(), 1, "{input}");
            assert_eq!(hits[0].0, "BOI-IR-LIQ-20-10", "{input}");
            assert_eq!(hits[0].1.paragraph, None, "{input}");
        }
        // Un numéro de pourvoi adjacent reste lu comme décision de la Cour de cassation.
        let both = parse("BOI-ENR-DMTG-10-50-20, n° 21-23.174");
        assert_eq!(both.len(), 2);
        assert_eq!(
            both[0].value,
            CitationRef::Bofip(BofipCite {
                id: BoiId::parse("BOI-ENR-DMTG-10-50-20").unwrap(),
                version_date: None,
                paragraph: None,
            })
        );
        assert_eq!(both[1].value.kind(), crate::citation::CitationKind::Decision);
    }

    #[test]
    fn defensive_guards_ignore_bad_anchors_and_overlong_ids() {
        let n = normalize("BOI-IR-LIQ-20-10", Steps::default());
        assert_eq!(scan(&n, &[Anchor { class: AnchorClass::Bofip, range: 999..1000 }]), vec![]);
        let huge = format!("BOI-IR-{}", "10-".repeat(30));
        let n_huge = normalize(&huge, Steps::default());
        assert_eq!(
            scan(&n_huge, &[Anchor { class: AnchorClass::Bofip, range: 0..n_huge.text.len() }]),
            vec![]
        );
        assert_eq!(trailing_paragraph("abc", 99), None);
    }
}
