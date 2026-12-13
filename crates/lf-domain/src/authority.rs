//! Autorité institutionnelle des sources servies par les outils de lecture (`fr_get_*`,
//! ADR-0039, jalon MA).
//!
//! [`SourceAuthority`] est une catégorie purement objective, déduite sans réseau ni heuristique
//! des seuls signaux certains déjà présents dans les réponses amont (nature de texte, préfixe
//! d'article de code, juridiction connue, nature BOFiP). Tout cas ambigu est strictement omis
//! (`None`, Q62) : ce module ne devine jamais un rang et ne déroge jamais à `FR-002`.

use crate::{
    doctrine::DoctrineKind,
    entity::{Act, ArticleText, Decision, JorfAct, ParentNature, fold_label},
    eu::EuResourceKind,
    id::{ArticleId, DecisionId},
    judilibre::Court,
};

/// Catégorie institutionnelle objective d'un document lu par un outil `fr_get_*` (ADR-0039).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceAuthority {
    /// Décision du Conseil constitutionnel (`CONSTEXT`, art. 62 de la Constitution).
    ConstitutionalRuling,
    /// Disposition législative (loi, loi organique, loi constitutionnelle, article `L.` / `LO.`).
    Legislation,
    /// Disposition réglementaire (décret, arrêté, article `R*` / `R.` / `D.` / `A.`).
    Regulation,
    /// Ordonnance de l'article 38 de la Constitution (catégorie dédiée, Q62).
    Ordinance,
    /// Juridiction suprême de son ordre (Cour de cassation ou Conseil d'État).
    SupremeCourt,
    /// Juridiction du fond (cour d'appel, tribunal judiciaire, CAA, TA, CPH, tribunal de commerce…).
    LowerCourt,
    /// Convention ou accord collectif de branche (`KALI`).
    CollectiveAgreement,
    /// Accord d'entreprise (`ACCO`).
    CompanyAgreement,
    /// Décision ou délibération d'une autorité administrative indépendante (CNIL).
    RegulatorDecision,
    /// Doctrine fiscale publiée au BOFiP (`kind == doctrine`).
    TaxDoctrine,
    /// Information administrative grand public (Service-Public, non opposable).
    PublicGuidance,
    /// Droit primaire de l'Union européenne (traités TUE, TFUE, Charte).
    EuPrimaryLaw,
    /// Droit dérivé de l'Union européenne (règlements, directives, décisions, versions consolidées).
    EuLegislation,
    /// Jurisprudence de la Cour de justice de l'Union européenne (CJUE / Tribunal).
    EuCaseLaw,
    /// Jurisprudence de la Cour européenne des droits de l'homme (CEDH).
    EchrCaseLaw,
}

impl SourceAuthority {
    /// Nom sérialisé (`snake_case`) exposé dans les schémas et sorties MCP.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ConstitutionalRuling => "constitutional_ruling",
            Self::Legislation => "legislation",
            Self::Regulation => "regulation",
            Self::Ordinance => "ordinance",
            Self::SupremeCourt => "supreme_court",
            Self::LowerCourt => "lower_court",
            Self::CollectiveAgreement => "collective_agreement",
            Self::CompanyAgreement => "company_agreement",
            Self::RegulatorDecision => "regulator_decision",
            Self::TaxDoctrine => "tax_doctrine",
            Self::PublicGuidance => "public_guidance",
            Self::EuPrimaryLaw => "eu_primary_law",
            Self::EuLegislation => "eu_legislation",
            Self::EuCaseLaw => "eu_case_law",
            Self::EchrCaseLaw => "echr_case_law",
        }
    }
}

/// Préfixes officiels d'articles de code (V-271), ordonnés du plus long au plus court afin que
/// `L. O` / `L.O` / `LO` passent avant `L`, et `R**` / `R*` / `D**` / `D*` avant `R` / `D`.
const CODE_PREFIXES: &[(&str, SourceAuthority)] = &[
    ("L. O", SourceAuthority::Legislation),
    ("L.O", SourceAuthority::Legislation),
    ("LO", SourceAuthority::Legislation),
    ("R**", SourceAuthority::Regulation),
    ("D**", SourceAuthority::Regulation),
    ("R*", SourceAuthority::Regulation),
    ("D*", SourceAuthority::Regulation),
    ("L", SourceAuthority::Legislation),
    ("R", SourceAuthority::Regulation),
    ("D", SourceAuthority::Regulation),
    ("A", SourceAuthority::Regulation),
];

/// Juridictions judiciaires du fond attestées dans les facettes JURI (V-272), comparées sur
/// frontière de mot après [`fold_court`].
const JURI_LOWER_PREFIXES: &[&str] = &[
    "cour d'appel",
    "tribunal judiciaire",
    "tribunal de grande instance",
    "tribunal d'instance",
    "tribunal de commerce",
    "tribunal des activites economiques",
    "conseil de prud'hommes",
    "tribunal de premiere instance",
    "tribunal superieur d'appel",
    "tribunal paritaire des baux ruraux",
    "tribunal des affaires de securite sociale",
    "tribunal correctionnel",
    "tribunal de police",
    "cour d'assises",
    "juridiction de proximite",
    "juge de proximite",
];

/// Formations indexées dans `JURI` qui ne sont pas la Cour de cassation statuant comme juge
/// suprême judiciaire (V-272, facette `CASSATION_FORMATION` de `search_juri.json`).
const NON_SUPREME_JURI_FORMATIONS: &[&str] = &[
    "TRIBUNAL CONFLIT",
    "COMMISSION REPARATION DETENTION",
    "COMMISSION REVISION",
    "COUR REVISION",
];

/// Juridictions administratives du fond à frontière de mot (V-272).
const CETAT_LOWER_WORD_PREFIXES: &[&str] =
    &["cour administrative d'appel", "tribunal administratif"];

/// Préfixes abrégés de juridictions administratives du fond (`CAA de …`, `CAA d'…`, `TA de …`,
/// `TA d'…`), qui doivent être suivis d'une lettre désignant un siège (V-272).
const CETAT_LOWER_SEAT_PREFIXES: &[&str] = &["caa de ", "caa d'", "ta de ", "ta d'"];

/// Autorité d'un libellé de nature LODA déjà replié par [`fold_label`] (V-271).
///
/// Un code entier (`CODE`), un `DECRET_LOI` ou toute nature hybride/inconnue renvoie `None` (Q62).
#[must_use]
pub(crate) fn for_folded_loda_nature(folded: &str) -> Option<SourceAuthority> {
    match folded {
        "LOI" | "LOI ORGANIQUE" | "LOI CONSTITUTIONNELLE" => Some(SourceAuthority::Legislation),
        "ORDONNANCE" => Some(SourceAuthority::Ordinance),
        "DECRET" | "ARRETE" => Some(SourceAuthority::Regulation),
        _ => None,
    }
}

/// Autorité d'un libellé de nature LODA brut (`Act.body.nature` ou `textTitles[].nature`, V-271).
#[must_use]
pub(crate) fn for_loda_nature(nature_raw: Option<&str>) -> Option<SourceAuthority> {
    nature_raw.and_then(|raw| for_folded_loda_nature(&fold_label(raw)))
}

/// Autorité d'un texte consolidé lu par `fr_get_act` (ADR-0039, V-271).
#[must_use]
pub fn for_act(act: &Act) -> Option<SourceAuthority> {
    for_loda_nature(act.body.nature.as_deref())
}

/// Autorité d'un texte du Journal officiel lu par `fr_get_act` (ADR-0039, ADR-0041).
///
/// Applique la même table fermée que [`for_act`] (`LOI`, `ORDONNANCE`, `DECRET`, `ARRETE`) ;
/// omet strictement (`None`) les avis (`AVIS`), décisions, circulaires et toute nature ambiguë.
#[must_use]
pub fn for_jorf_act(act: &JorfAct) -> Option<SourceAuthority> {
    for_loda_nature(act.body.nature.as_deref())
}

/// Autorité d'un article lu par `fr_get_text` (ADR-0039, V-271).
///
/// - `KALIARTI` ou parent `KALITEXT` → [`SourceAuthority::CollectiveAgreement`] ;
/// - article de code (`ParentNature::Code`) → déduit du seul préfixe officiel suivi d'un chiffre ;
///   un article sans préfixe (Code civil, CGI…) ou une annexe renvoie `None` ;
/// - article d'un texte non codifié (`ParentNature::Text`) → nature fine du texte parent (`LOI`,
///   `ORDONNANCE`, `DECRET`, `ARRETE`) ;
/// - parent absent ou inconnu → `None`.
#[must_use]
pub fn for_article(article: &ArticleText) -> Option<SourceAuthority> {
    if matches!(article.article_id, ArticleId::Kali(_)) {
        return Some(SourceAuthority::CollectiveAgreement);
    }
    let parent = article.parent.as_ref()?;
    match parent.nature {
        ParentNature::Kali => Some(SourceAuthority::CollectiveAgreement),
        ParentNature::Code => for_code_article_num(article.num.as_deref()?),
        ParentNature::Text => parent.text_authority,
        ParentNature::Unknown => None,
    }
}

/// Autorité d'un numéro d'article à l'intérieur d'un code (V-271).
///
/// Exige un préfixe officiel de [`CODE_PREFIXES`], suivi éventuellement d'un point unique et
/// d'espaces, puis impérativement d'un chiffre ASCII (`0..=9`) pour écarter `"Annexe 4-7"`,
/// `"Annexe à l'article R231-13"`, `"Article 1"` ou `"Livre I"`.
fn for_code_article_num(raw: &str) -> Option<SourceAuthority> {
    let trimmed = raw.trim_start();
    for &(prefix, authority) in CODE_PREFIXES {
        let Some(rest) = strip_ascii_prefix(trimmed, prefix) else { continue };
        let after_dot = rest.strip_prefix('.').unwrap_or(rest).trim_start();
        if after_dot.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return Some(authority);
        }
    }
    None
}

/// Retire `prefix` en tête de `text` (comparaison ASCII insensible à la casse), sans découpe hors
/// frontière UTF-8 ni indexation.
fn strip_ascii_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let (head, rest) = text.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(rest)
}

/// Autorité d'une décision lue par `fr_get_decision` (ADR-0039, V-272).
///
/// Omission stricte (`None`) sur toute juridiction absente ou hors liste blanche (Tribunal des
/// conflits, juridictions financières, Cour nationale du droit d'asile, commissions spécialisées…).
#[must_use]
pub fn for_decision(decision: &Decision) -> Option<SourceAuthority> {
    match decision.decision_id {
        DecisionId::Constit(_) => {
            match decision.juridiction.as_deref().map(fold_court).as_deref() {
                None | Some("conseil constitutionnel") => {
                    Some(SourceAuthority::ConstitutionalRuling)
                }
                Some(_) => None,
            }
        }
        DecisionId::Juri(_) => {
            let court = fold_court(decision.juridiction.as_deref()?);
            if court == "cour de cassation" {
                let excluded =
                    decision.formation.as_deref().map(fold_label).is_some_and(|formation| {
                        NON_SUPREME_JURI_FORMATIONS.contains(&formation.as_str())
                    });
                (!excluded).then_some(SourceAuthority::SupremeCourt)
            } else if starts_with_word_prefix(&court, JURI_LOWER_PREFIXES)
                && !starts_with_word_prefix(&court, &["cour d'appel financiere"])
            {
                Some(SourceAuthority::LowerCourt)
            } else {
                None
            }
        }
        DecisionId::Cetat(_) => {
            let court = fold_court(decision.juridiction.as_deref()?);
            if court == "conseil d'etat" {
                let conflict = decision
                    .formation
                    .as_deref()
                    .map(fold_label)
                    .is_some_and(|formation| formation == "TRIBUNAL CONFLIT");
                (!conflict).then_some(SourceAuthority::SupremeCourt)
            } else if starts_with_word_prefix(&court, CETAT_LOWER_WORD_PREFIXES)
                || starts_with_seat_prefix(&court, CETAT_LOWER_SEAT_PREFIXES)
            {
                Some(SourceAuthority::LowerCourt)
            } else {
                None
            }
        }
    }
}

/// Autorité d'une décision lue par `fr_get_judilibre` à partir de sa juridiction typée
/// [`CaseLawDoc::jurisdiction`](crate::judilibre::CaseLawDoc::jurisdiction) (ADR-0039, V-272).
#[must_use]
pub const fn for_judilibre(court: Court) -> SourceAuthority {
    match court {
        Court::Cassation => SourceAuthority::SupremeCourt,
        Court::Appeal | Court::Judicial | Court::Commercial | Court::Labour => {
            SourceAuthority::LowerCourt
        }
    }
}

/// Autorité d'une publication lue par `fr_get_bofip` (ADR-0039, V-274, Q62).
///
/// Seules les fiches doctrinales (`DoctrineKind::Doctrine`) reçoivent [`SourceAuthority::TaxDoctrine`] ;
/// les actualités (`DoctrineKind::News`, qui mêlent brèves, consultations publiques et tutoriels)
/// sont strictement omises (`None`).
#[must_use]
pub const fn for_bofip(kind: DoctrineKind) -> Option<SourceAuthority> {
    match kind {
        DoctrineKind::Doctrine => Some(SourceAuthority::TaxDoctrine),
        DoctrineKind::News => None,
    }
}

/// Autorité d'un document européen lu par `fr_get_eu` à partir de sa nature typée
/// [`EuResourceKind`] (ADR-0039, ADR-0043) ; `None` sur `EuResourceKind::Other`.
#[must_use]
pub const fn for_eu(kind: EuResourceKind) -> Option<SourceAuthority> {
    kind.authority()
}

/// Normalise un libellé de juridiction pour la liste blanche de [`for_decision`] : minuscules,
/// accents retirés (précomposés et combinants), apostrophe typographique ramenée à `'`, blancs
/// repliés en une passe sans allocation intermédiaire.
fn fold_court(raw: &str) -> String {
    let mut out = String::new();
    let mut need_space = false;
    for ch in raw.chars().flat_map(char::to_lowercase) {
        if ('\u{300}'..='\u{36f}').contains(&ch) {
            continue;
        }
        if ch.is_whitespace() {
            need_space = !out.is_empty();
            continue;
        }
        if need_space {
            out.push(' ');
            need_space = false;
        }
        out.push(match ch {
            '\u{2019}' => '\'',
            'à' | 'â' | 'ä' => 'a',
            'ç' => 'c',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            other => other,
        });
    }
    out
}

/// Vrai si `text` commence par un préfixe de `prefixes` suivi de la fin de chaîne ou d'une espace.
fn starts_with_word_prefix(text: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        text.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    })
}

/// Vrai si `text` commence par un préfixe abrégé (`caa de `, `caa d'`, `ta de `, `ta d'`) suivi
/// d'une lettre désignant le siège.
fn starts_with_seat_prefix(text: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        text.strip_prefix(prefix)
            .and_then(|rest| rest.chars().next())
            .is_some_and(char::is_alphabetic)
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        entity::{OfficialSummary, ParentText, TextBody},
        id::{DocumentId, LegiTextId},
        text::LongText,
    };

    fn act_with_nature(nature: Option<&str>) -> Act {
        Act {
            text_id: LegiTextId::parse("LEGITEXT000033205014").unwrap(),
            body: TextBody { nature: nature.map(str::to_owned), ..TextBody::default() },
        }
    }

    fn article(id: &str, num: Option<&str>, parent: Option<ParentText>) -> ArticleText {
        ArticleText {
            article_id: ArticleId::parse(id).unwrap(),
            num: num.map(str::to_owned),
            etat: None,
            code_title: None,
            parent,
            path: Vec::new(),
            full_sections_titre: None,
            date_debut: None,
            date_fin: None,
            text: LongText::default(),
            nota: None,
        }
    }

    fn decision(id: &str, juridiction: Option<&str>, formation: Option<&str>) -> Decision {
        Decision {
            decision_id: DecisionId::parse(id).unwrap(),
            ecli: None,
            num: None,
            juridiction: juridiction.map(str::to_owned),
            formation: formation.map(str::to_owned),
            solution: None,
            numero_affaire: Vec::new(),
            date_texte: None,
            nature: None,
            title: None,
            text: LongText::default(),
            official_summary: OfficialSummary::default(),
            cited_case_law: None,
            applied_texts: Vec::new(),
        }
    }

    #[test]
    fn as_str_covers_every_authority_variant() {
        let pairs = [
            (SourceAuthority::ConstitutionalRuling, "constitutional_ruling"),
            (SourceAuthority::Legislation, "legislation"),
            (SourceAuthority::Regulation, "regulation"),
            (SourceAuthority::Ordinance, "ordinance"),
            (SourceAuthority::SupremeCourt, "supreme_court"),
            (SourceAuthority::LowerCourt, "lower_court"),
            (SourceAuthority::CollectiveAgreement, "collective_agreement"),
            (SourceAuthority::CompanyAgreement, "company_agreement"),
            (SourceAuthority::RegulatorDecision, "regulator_decision"),
            (SourceAuthority::TaxDoctrine, "tax_doctrine"),
            (SourceAuthority::PublicGuidance, "public_guidance"),
            (SourceAuthority::EuPrimaryLaw, "eu_primary_law"),
            (SourceAuthority::EuLegislation, "eu_legislation"),
            (SourceAuthority::EuCaseLaw, "eu_case_law"),
            (SourceAuthority::EchrCaseLaw, "echr_case_law"),
        ];
        for (authority, expected) in pairs {
            assert_eq!(authority.as_str(), expected);
        }
    }

    #[test]
    fn act_authority_classifies_loda_and_omits_ambiguous_natures() {
        let cases = [
            (Some("LOI"), Some(SourceAuthority::Legislation)),
            (Some("loi"), Some(SourceAuthority::Legislation)),
            (Some("LOI_ORGANIQUE"), Some(SourceAuthority::Legislation)),
            (Some("LOI CONSTITUTIONNELLE"), Some(SourceAuthority::Legislation)),
            (Some("ORDONNANCE"), Some(SourceAuthority::Ordinance)),
            (Some("DECRET"), Some(SourceAuthority::Regulation)),
            (Some("Décret"), Some(SourceAuthority::Regulation)),
            (Some("ARRETE"), Some(SourceAuthority::Regulation)),
            (Some("ARRÊTÉ"), Some(SourceAuthority::Regulation)),
            // Omissions strictes Q62 / V-271.
            (Some("CODE"), None),
            (Some("DECRET_LOI"), None),
            (Some("CONSTITUTION"), None),
            (Some("DELIBERATION"), None),
            (Some("DECISION"), None),
            (Some("CONVENTION"), None),
            (Some("DECLARATION"), None),
            (Some("ACCORD_FONCTION_PUBLIQUE"), None),
            (Some("INCONNU"), None),
            (None, None),
        ];
        for (nature, expected) in cases {
            assert_eq!(for_act(&act_with_nature(nature)), expected, "{nature:?}");
        }
    }

    #[test]
    fn article_authority_handles_kali_code_prefixes_loda_and_omissions() {
        let code_parent =
            ParentText::new(DocumentId::parse("LEGITEXT000006070721").unwrap(), Some("CODE"));
        let kali_parent = ParentText::new(DocumentId::parse("KALITEXT000005635534").unwrap(), None);

        // KALIARTI toujours `collective_agreement`, même sans parent.
        assert_eq!(
            for_article(&article("KALIARTI000049886059", Some("19"), None)),
            Some(SourceAuthority::CollectiveAgreement)
        );
        // LEGIARTI rattaché à un KALITEXT → `collective_agreement`.
        assert_eq!(
            for_article(&article("LEGIARTI000006419288", Some("1"), Some(kali_parent))),
            Some(SourceAuthority::CollectiveAgreement)
        );

        // Préfixes officiels de code (formes collées PISTE et formes ponctuées/espacées).
        let code_cases = [
            (Some("L145-16-2"), Some(SourceAuthority::Legislation)),
            (Some("  L. 145-16-2"), Some(SourceAuthority::Legislation)),
            (Some("l1234-1"), Some(SourceAuthority::Legislation)),
            (Some("LO111-3"), Some(SourceAuthority::Legislation)),
            (Some("LO. 111-3"), Some(SourceAuthority::Legislation)),
            (Some("L.O. 111-3"), Some(SourceAuthority::Legislation)),
            (Some("L. O. 111-3"), Some(SourceAuthority::Legislation)),
            (Some("R**12-1"), Some(SourceAuthority::Regulation)),
            (Some("R*300-13"), Some(SourceAuthority::Regulation)),
            (Some("R* 61"), Some(SourceAuthority::Regulation)),
            (Some("R214-12"), Some(SourceAuthority::Regulation)),
            (Some("R. 214-12"), Some(SourceAuthority::Regulation)),
            (Some("D**12-1"), Some(SourceAuthority::Regulation)),
            (Some("D*12-1"), Some(SourceAuthority::Regulation)),
            (Some("D6114-1"), Some(SourceAuthority::Regulation)),
            (Some("D. 6114-1"), Some(SourceAuthority::Regulation)),
            (Some("A444-69-1"), Some(SourceAuthority::Regulation)),
            (Some("A. 444-69-1"), Some(SourceAuthority::Regulation)),
            // Omissions strictes Q62 / V-271 : articles nus, annexes, faux amis, UTF-8.
            (Some("1240"), None),
            (Some("9"), None),
            (Some("150-0 B ter"), None),
            (Some("Annexe 4-7"), None),
            (Some("Annexe à l'article R231-13"), None),
            (Some("Article 1"), None),
            (Some("Livre I"), None),
            (Some("Tableau I"), None),
            (Some("CONTRAT COMMERCIAL"), None),
            (Some("L.. 1"), None),
            (Some("L"), None),
            (Some("R*"), None),
            (Some("É123"), None),
            (Some(""), None),
            (None, None),
        ];
        for (num, expected) in code_cases {
            let art = article("LEGIARTI000006419288", num, Some(code_parent.clone()));
            assert_eq!(for_article(&art), expected, "code num={num:?}");
        }

        // Articles de textes non codifiés (LOI, ORDONNANCE, DECRET, ARRETE, DECRET_LOI).
        let text_cases = [
            (Some("LOI"), Some("19"), Some(SourceAuthority::Legislation)),
            (Some("ORDONNANCE"), Some("10"), Some(SourceAuthority::Ordinance)),
            (Some("DECRET"), Some("1"), Some(SourceAuthority::Regulation)),
            (Some("ARRETE"), Some("Tableau I"), Some(SourceAuthority::Regulation)),
            (Some("DECRET_LOI"), Some("1"), None),
            (Some("INCONNU"), Some("L123"), None),
            (None, Some("L123"), None),
        ];
        for (nature, num, expected) in text_cases {
            let parent =
                ParentText::new(DocumentId::parse("JORFTEXT000032004939").unwrap(), nature);
            let art = article("LEGIARTI000032006589", num, Some(parent));
            assert_eq!(for_article(&art), expected, "parent nature={nature:?}");
        }

        // Sans parent → `None` (même si `num` commence par `L`).
        assert_eq!(for_article(&article("LEGIARTI000006419288", Some("L123-1"), None)), None);
    }

    const JURI: &str = "JURITEXT000048465611";
    const CETAT: &str = "CETATEXT000051655317";
    const CONSTIT: &str = "CONSTEXT000052555275";

    type DecisionCase<'a> = (&'a str, Option<&'a str>, Option<&'a str>, Option<SourceAuthority>);

    fn assert_decision_cases(cases: &[DecisionCase<'_>]) {
        for &(id, court, formation, expected) in cases {
            assert_eq!(
                for_decision(&decision(id, court, formation)),
                expected,
                "{id} court={court:?} formation={formation:?}"
            );
        }
    }

    #[test]
    fn decision_authority_for_constit_and_juri_guards() {
        assert_decision_cases(&[
            // CONSTIT
            (CONSTIT, None, None, Some(SourceAuthority::ConstitutionalRuling)),
            (
                CONSTIT,
                Some("Conseil constitutionnel"),
                None,
                Some(SourceAuthority::ConstitutionalRuling),
            ),
            (CONSTIT, Some("Autre organe"), None, None),
            // JURI suprême et gardes de formations spéciales
            (
                JURI,
                Some("Cour de cassation"),
                Some("CHAMBRE_CIVILE_1"),
                Some(SourceAuthority::SupremeCourt),
            ),
            (JURI, Some("Cour de cassation"), None, Some(SourceAuthority::SupremeCourt)),
            (
                JURI,
                Some("  Cour   de   cassation  "),
                Some("CHAMBRE_CIVILE_1"),
                Some(SourceAuthority::SupremeCourt),
            ),
            (JURI, Some("Cour de cassation"), Some("TRIBUNAL_CONFLIT"), None),
            (JURI, Some("Cour de cassation"), Some("Tribunal-conflit"), None),
            (JURI, Some("Cour de cassation"), Some("COMMISSION_REPARATION_DETENTION"), None),
            (JURI, Some("Cour de cassation"), Some("COMMISSION_REVISION"), None),
            (JURI, Some("Cour de cassation"), Some("COUR_REVISION"), None),
            // JURI hors liste / frontière de mot / absent
            (JURI, Some("Cour d'appel financière"), None, None),
            (JURI, Some("Cour d'appelx"), None, None),
            (JURI, Some("Tribunal des conflits"), None, None),
            (JURI, Some("Cour de révision"), None, None),
            (JURI, None, None, None),
        ]);
    }

    #[test]
    fn decision_authority_for_juri_lower_courts() {
        assert_decision_cases(&[
            (JURI, Some("Cour d'appel"), None, Some(SourceAuthority::LowerCourt)),
            (JURI, Some("Cour d’appel de Paris"), None, Some(SourceAuthority::LowerCourt)),
            (JURI, Some("Tribunal judiciaire de Paris"), None, Some(SourceAuthority::LowerCourt)),
            (
                JURI,
                Some("Tribunal de grande instance de Lyon"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (JURI, Some("Tribunal d'instance de Lille"), None, Some(SourceAuthority::LowerCourt)),
            (
                JURI,
                Some("Tribunal de commerce de Nanterre"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (
                JURI,
                Some("Tribunal des activités économiques de Lyon"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (
                JURI,
                Some("Conseil de prud'hommes de Paris"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (
                JURI,
                Some("Tribunal de première instance de Nouméa"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (
                JURI,
                Some("Tribunal supérieur d'appel de Mamoudzou"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (
                JURI,
                Some("Tribunal paritaire des baux ruraux de Meaux"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (
                JURI,
                Some("Tribunal des affaires de sécurité sociale de Paris"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (
                JURI,
                Some("Tribunal correctionnel de Bobigny"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (JURI, Some("Tribunal de police de Paris"), None, Some(SourceAuthority::LowerCourt)),
            (JURI, Some("Cour d'assises de Paris"), None, Some(SourceAuthority::LowerCourt)),
            (
                JURI,
                Some("Juridiction de proximité de Paris"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (JURI, Some("Juge de proximité de Lyon"), None, Some(SourceAuthority::LowerCourt)),
        ]);
    }

    #[test]
    fn decision_authority_for_cetat_supreme_and_lower_courts() {
        assert_decision_cases(&[
            // CETAT suprême (avec accent, sans accent, combinant, apostrophe typographique)
            (CETAT, Some("Conseil d'État"), None, Some(SourceAuthority::SupremeCourt)),
            (CETAT, Some("Conseil d'Etat"), None, Some(SourceAuthority::SupremeCourt)),
            (CETAT, Some("Conseil d’E\u{301}tat"), None, Some(SourceAuthority::SupremeCourt)),
            (CETAT, Some("Conseil d'État"), Some("TRIBUNAL_CONFLIT"), None),
            // CETAT fond (frontières de mot et formes abrégées `CAA de` / `CAA d'` / `TA de` / `TA d'`)
            (CETAT, Some("CAA de PARIS"), None, Some(SourceAuthority::LowerCourt)),
            (
                CETAT,
                Some("cour administrative d'appel de Toulouse"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (CETAT, Some("CAA d'Aix-en-Provence"), None, Some(SourceAuthority::LowerCourt)),
            (
                CETAT,
                Some("Tribunal administratif de Lyon"),
                None,
                Some(SourceAuthority::LowerCourt),
            ),
            (CETAT, Some("TA de Paris"), None, Some(SourceAuthority::LowerCourt)),
            (CETAT, Some("TA d'Amiens"), None, Some(SourceAuthority::LowerCourt)),
            (CETAT, Some("TA d’Orléans"), None, Some(SourceAuthority::LowerCourt)),
            // CETAT hors liste / préfixe sans siège / élision invalide / cours financières
            (CETAT, Some("CAA de"), None, None),
            (CETAT, Some("TA de"), None, None),
            (CETAT, Some("TA d'"), None, None),
            (CETAT, Some("TA d'123"), None, None),
            (CETAT, Some("TA d' 123"), None, None),
            (CETAT, Some("TA deParis"), None, None),
            (CETAT, Some("Tribunal des conflits"), None, None),
            (CETAT, Some("Cour des comptes"), None, None),
            (CETAT, Some("Cour nationale du droit d'asile"), None, None),
            (CETAT, None, None, None),
        ]);
    }

    #[test]
    fn fold_court_folds_all_french_diacritics_apostrophes_and_blanks() {
        assert_eq!(fold_court("  ÇàÂä ÉèÊë Îï Ôö Ùûü\t’E\u{301}  "), "caaa eeee ii oo uuu 'e");
    }

    #[test]
    fn judilibre_and_bofip_authorities_match_closed_rules() {
        assert_eq!(for_judilibre(Court::Cassation), SourceAuthority::SupremeCourt);
        for lower in [Court::Appeal, Court::Judicial, Court::Commercial, Court::Labour] {
            assert_eq!(for_judilibre(lower), SourceAuthority::LowerCourt);
        }
        assert_eq!(for_bofip(DoctrineKind::Doctrine), Some(SourceAuthority::TaxDoctrine));
        assert_eq!(for_bofip(DoctrineKind::News), None);
        assert_eq!(for_eu(EuResourceKind::Treaty), Some(SourceAuthority::EuPrimaryLaw));
        assert_eq!(for_eu(EuResourceKind::Regulation), Some(SourceAuthority::EuLegislation));
        assert_eq!(for_eu(EuResourceKind::CjueJudgment), Some(SourceAuthority::EuCaseLaw));
        assert_eq!(for_eu(EuResourceKind::EchrJudgment), Some(SourceAuthority::EchrCaseLaw));
        assert_eq!(for_eu(EuResourceKind::Other), None);
    }

    #[test]
    fn jorf_act_authority_uses_closed_table_and_omits_avis() {
        let jorf = |nature: Option<&str>| JorfAct {
            text_id: crate::id::JorfTextId::parse("JORFTEXT000053173986").unwrap(),
            body: TextBody { nature: nature.map(str::to_owned), ..TextBody::default() },
            eli: None,
            has_consolidated_version: None,
            inap: false,
            dereferenced: false,
            articles: Vec::new(),
        };
        assert_eq!(for_jorf_act(&jorf(Some("LOI"))), Some(SourceAuthority::Legislation));
        assert_eq!(for_jorf_act(&jorf(Some("ORDONNANCE"))), Some(SourceAuthority::Ordinance));
        assert_eq!(for_jorf_act(&jorf(Some("DECRET"))), Some(SourceAuthority::Regulation));
        assert_eq!(for_jorf_act(&jorf(Some("ARRETE"))), Some(SourceAuthority::Regulation));
        assert_eq!(for_jorf_act(&jorf(Some("AVIS"))), None);
        assert_eq!(for_jorf_act(&jorf(None)), None);
    }
}
