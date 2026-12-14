//! Contrôle des citations d'un texte (annexe B §7.7, `fr_verify_citations`).
//!
//! `verify_text` enchaîne les étapes de l'algorithme : analyse du texte, tri hors ligne,
//! dédoublonnage par clé de résolution, résolution quatre à la fois sous un budget de 80 % du
//! délai de l'outil, puis composition des contrôles dans l'ordre du texte. Il ne connaît ni la
//! validation de l'entrée (le cas d'usage) ni le plafond de réponse (le cas d'usage et la vue).
//!
//! # Garanties
//!
//! - Les citations de même clé partagent leur résolution : une répétition ne coûte aucun appel.
//! - La liste des codes n'est lue qu'une fois, et seulement si une citation la demande.
//! - Au plus `CONCURRENCY` résolutions sont en vol. Passé le budget, les citations restantes
//!   sont `unresolvable` (« time budget ») sans appel au corpus.
//! - Si **toutes** les citations soumises au corpus ont échoué, l'erreur de la première est
//!   rendue : un résultat fait uniquement de « not checked » laisserait croire à une vérification.

use std::{collections::HashMap, time::Duration};

use futures::{StreamExt, stream};
use lf_domain::{
    citation::{
        CitationRef, Flag, ParseOptions, Span, Spanned, adjacent_quote, parse_with,
        quoted_passages, unread_article_mentions,
    },
    date::VersionDate,
};
use tokio::time::{Instant, timeout_at};

use super::{
    CheckStatus, CitationCheck, Note, QuoteCheck,
    notes::reading_gaps,
    policy::{CONCURRENCY, budget_of, check_quote},
    resolve::{CodeTable, Outcome, Proof, Resolution, Resolver, needs_codes, offline},
};
use crate::{
    messages,
    ports::{CorpusError, EuropeanLaw, LegalCorpus, TaxDoctrine},
};

/// Longueur maximale, en caractères, de l'extrait d'origine rendu pour une citation.
const RAW_MAX_CHARS: usize = 300;

/// Réglages d'un contrôle.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    /// Source interrogée : l'absence n'est `not_found` que si elle la prouve (ni bac à sable, ni
    /// instantané local).
    pub(crate) proof: Proof,
    /// Jour de Paris.
    pub(crate) today: VersionDate,
    /// Temps restant de l'appel : le budget en est 80 %.
    pub(crate) remaining: Duration,
    /// Nombre maximal de citations contrôlées.
    pub(crate) max_citations: usize,
}

/// Résultat du contrôle d'un texte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verification {
    /// Citations reconnues dans le texte, y compris celles qui dépassent `max_citations`.
    pub(crate) found: usize,
    /// Les `max_citations` premières citations, contrôlées, dans l'ordre du texte.
    pub(crate) checks: Vec<CitationCheck>,
    /// Le texte a un passage entre guillemets que ne jouxte aucune citation : il n'est pas
    /// contrôlé (L2-17).
    pub(crate) unattached_quote: bool,
    /// Le texte a une mention d'article (mot-clé puis numéro) hors de toute citation lue : le
    /// parseur l'a refusée en entier, elle n'est pas contrôlée (revue finale I3).
    pub(crate) unread_article: bool,
}

/// Une citation et un passage se recouvrent-ils ?
const fn overlaps(cite: Span, passage: Span) -> bool {
    cite.start < passage.end && passage.start < cite.end
}

/// `text` a-t-il un passage entre guillemets que ni une citation ne jouxte (même celle que
/// `max_citations` laisse de côté), ni ne recouvre (un titre cité entre guillemets) ? L'extrait
/// jouxtant une citation est un passage au même span que celui de [`adjacent_quote`].
fn has_unattached_quote(text: &str, parsed: &[Spanned<CitationRef>]) -> bool {
    let attached: Vec<Span> = parsed.iter().filter_map(|c| adjacent_quote(text, c.span)).collect();
    quoted_passages(text).into_iter().any(|passage| {
        !attached.contains(&passage) && !parsed.iter().any(|c| overlaps(c.span, passage))
    })
}

/// `text` a-t-il une mention d'article que le parseur n'a pas lue ? Sans objet quand l'analyse a
/// atteint son garde-fou (les citations au-delà ne sont pas rendues, donc pas « illisibles »).
fn has_unread_article(text: &str, parsed: &[Spanned<CitationRef>]) -> bool {
    let spans: Vec<Span> = parsed.iter().map(|cite| cite.span).collect();
    parsed.len() < ParseOptions::default().max_citations && unread_article_mentions(text, &spans)
}

/// Clé de résolution d'une citation : tout ce qui peut changer le résultat de la recherche. Deux
/// citations de même clé (énumérations, répétitions) partagent leur résolution.
///
/// Le drapeau `TeteDecisionNonLue` n'entre pas dans la clé : il ne change pas la recherche, seulement
/// la note de la citation qui le porte (posée dans [`compose`]). Sinon deux mentions du même
/// pourvoi, l'une à tête non lue, l'autre nue, seraient résolues deux fois.
fn key_of(item: &Spanned<CitationRef>) -> String {
    let flags: Vec<&Flag> =
        item.flags.iter().filter(|flag| **flag != Flag::TeteDecisionNonLue).collect();
    format!("{:?}|{:?}|{:?}", item.value, item.ambiguity, flags)
}

/// Résout `item` avant `limit` ; passé ce délai, la citation n'est pas contrôlée.
async fn resolve_within<C: LegalCorpus, D: TaxDoctrine, E: EuropeanLaw>(
    resolver: &Resolver<'_, C, D, E>,
    item: &Spanned<CitationRef>,
    limit: Instant,
) -> Resolution {
    if Instant::now() >= limit {
        return Resolution::out_of_time();
    }
    timeout_at(limit, resolver.resolve_ref(item, None))
        .await
        .unwrap_or_else(|_| Resolution::out_of_time())
}

/// Contrôle les citations de `text`.
///
/// # Errors
///
/// L'erreur du corpus de la première citation résolue, si toutes les citations soumises au corpus
/// ont échoué.
#[expect(
    clippy::indexing_slicing,
    reason = "`slot` est le rang d'un élément unique : `outcomes` en compte autant"
)]
pub(crate) async fn verify_text<C: LegalCorpus, D: TaxDoctrine, E: EuropeanLaw>(
    corpus: &C,
    doctrine: &D,
    eu_law: &E,
    run: Run,
    text: &str,
) -> Result<Verification, CorpusError> {
    // Le garde-fou de l'analyse est la borne par défaut du domaine (1 000) : l'application borne
    // ensuite à `max_citations` (annexe B §7.7).
    let options = ParseOptions { today: Some(run.today.as_civil()), ..ParseOptions::default() };
    let parsed = parse_with(text, &options);
    let found = parsed.len();
    let unattached_quote = has_unattached_quote(text, &parsed);
    let unread_article = has_unread_article(text, &parsed);
    let kept: Vec<Spanned<CitationRef>> = parsed.into_iter().take(run.max_citations).collect();

    // Tri hors ligne (`Ok`), puis une résolution par clé (`Err` : le rang de la résolution).
    let mut slots: HashMap<String, usize> = HashMap::new();
    let mut unique: Vec<Spanned<CitationRef>> = Vec::new();
    let mut routes: Vec<Result<Resolution, usize>> = Vec::with_capacity(kept.len());
    for item in &kept {
        if let Some(done) = offline(item) {
            routes.push(Ok(done));
            continue;
        }
        let slot = *slots.entry(key_of(item)).or_insert_with(|| {
            unique.push(item.clone());
            unique.len().saturating_sub(1)
        });
        routes.push(Err(slot));
    }

    #[expect(
        clippy::arithmetic_side_effects,
        reason = "`run.remaining` est le délai restant de la requête (secondes), jamais proche du débordement d'`Instant`"
    )]
    let limit = Instant::now() + budget_of(run.remaining);
    let codes = if unique.iter().any(needs_codes) {
        let listed = timeout_at(limit, corpus.list_codes()).await;
        CodeTable::from_result(listed.unwrap_or(Err(CorpusError::Timeout)))
    } else {
        CodeTable::empty()
    };
    let resolver = Resolver::with_sources(corpus, doctrine, eu_law, run.today, &codes);
    let resolver = &resolver;
    let mut arrived: Vec<(usize, Resolution)> = stream::iter(unique.into_iter().enumerate())
        .map(|(slot, item)| async move { (slot, resolve_within(resolver, &item, limit).await) })
        .buffer_unordered(CONCURRENCY)
        .collect()
        .await;
    arrived.sort_by_key(|(slot, _)| *slot);
    let outcomes: Vec<Resolution> = arrived.into_iter().map(|(_, resolution)| resolution).collect();

    if !outcomes.is_empty() {
        let failures: Vec<&CorpusError> = outcomes
            .iter()
            .filter_map(|resolution| match &resolution.outcome {
                Outcome::Failed(error) => Some(error),
                _ => None,
            })
            .collect();
        if let Some(first) = failures.first().filter(|_| failures.len() == outcomes.len()) {
            return Err((*first).clone());
        }
    }

    let checks = kept
        .iter()
        .zip(routes)
        .map(|(item, route)| {
            let resolution = route.unwrap_or_else(|slot| outcomes[slot].clone());
            compose(run.proof, text, item, resolution)
        })
        .collect();
    Ok(Verification { found, checks, unattached_quote, unread_article })
}

/// Note finale : l'écart d'extrait passe toujours en tête d'une note de statut `verified`
/// (version en vigueur, sigle lu par défaut, chambre non comparée), qu'elle ne masque plus. Pour un
/// autre statut, la note du statut reste en tête : c'est la vraie raison, qu'un écart d'extrait
/// ne doit ni précéder ni faire rogner par la borne de 200 caractères. Un extrait trop long pour
/// être comparé (`too_long`, budget d'états épuisé) est signalé de la même façon, en tête : le
/// champ `quote` reste absent, ni `match` ni `quote_mismatch`.
fn with_quote_gap(
    status: CheckStatus,
    note: Option<Note>,
    quote: Option<QuoteCheck>,
    too_long: bool,
) -> Option<Note> {
    if status != CheckStatus::Verified {
        return note;
    }
    if too_long {
        return Some(note.map_or(Note::QuoteTooLong, |inner| Note::QuoteTooLong.then(inner)));
    }
    if quote != Some(QuoteCheck::QuoteMismatch) {
        return note;
    }
    Some(note.map_or(Note::QuoteMismatch, |inner| Note::WithQuoteMismatch(Box::new(inner))))
}

/// Écarts de lecture d'une décision `verified` (tête non lue, pourvois joints) : leurs notes
/// suivent la note du statut. Un autre statut garde sa note seule.
fn with_reading_gaps(
    status: CheckStatus,
    note: Option<Note>,
    item: &Spanned<CitationRef>,
) -> Option<Note> {
    if status != CheckStatus::Verified {
        return note;
    }
    reading_gaps(item)
        .into_iter()
        .fold(note, |acc, gap| Some(acc.map_or(gap.clone(), |inner| inner.then(gap))))
}

/// Contrôle d'une citation : statut, enregistrement, extrait cité et note, span en points de code.
fn compose(
    proof: Proof,
    text: &str,
    item: &Spanned<CitationRef>,
    resolution: Resolution,
) -> CitationCheck {
    let Resolution { outcome, official } = resolution;
    // `Some(None)` : un extrait jouxte la citation, mais il est trop long pour être comparé.
    let verdict = official.as_deref().and_then(|official| {
        let span = adjacent_quote(text, item.span)?;
        text.get(span.start..span.end).map(|quoted| check_quote(quoted, official))
    });
    let quote = verdict.flatten();
    let status = outcome.status(proof);
    let note = with_quote_gap(status, outcome.note(proof), quote, verdict == Some(None));
    let note = with_reading_gaps(status, note, item);
    let raw = text.get(item.span.start..item.span.end).unwrap_or_default();
    CitationCheck {
        span: item.span.to_chars(text),
        raw: messages::clip(raw, RAW_MAX_CHARS),
        kind: item.value.kind(),
        status,
        resolved: outcome.record().cloned(),
        quote,
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        citation::CheckStatus,
        ports::{ArticleAt, PisteEnvironment},
        testing::{FakeCorpus, PortRequest},
    };
    use lf_domain::{
        date::CivilDate,
        ecli::Ecli,
        entity::{
            Act, ArticleDraft, ArticleText, CodeListing, Decision, OfficialSummary, SearchHit,
            TextBody, Toc, TocDraft,
        },
        fond::Fond,
        id::{ArticleId, DecisionId, DocumentId, LegiTextId},
        status::LegalStatus,
        text::LongText,
    };
    use pretty_assertions::assert_eq;

    const CIVIL: &str = "LEGITEXT000006070721";
    const TRAVAIL: &str = "LEGITEXT000006072050";

    /// Spans semi-ouverts : une citation et un passage qui se touchent ne se recouvrent pas (L2-17).
    #[test]
    fn a_citation_and_a_passage_that_only_touch_do_not_overlap() {
        let span = |start, end| Span { start, end };
        assert!(overlaps(span(0, 6), span(5, 10)));
        assert!(overlaps(span(5, 10), span(0, 6)));
        assert!(!overlaps(span(0, 5), span(5, 10)));
        assert!(!overlaps(span(5, 10), span(0, 5)));
    }

    /// Revue finale I3 : quand l'analyse atteint son garde-fou, la mention illisible qui suit n'est
    /// pas signalée (les citations au-delà ne sont pas rendues) ; une citation de moins, elle l'est.
    #[test]
    fn the_unread_article_check_stops_at_the_parse_cap() {
        let cap = ParseOptions::default().max_citations;
        let text_with = |count: usize| {
            let cites: Vec<String> =
                (0..count).map(|i| format!("article {} du code civil.", 1000 + i)).collect();
            format!("{} CGI, art. 885-0 V bis A.", cites.join(" "))
        };
        let full = text_with(cap);
        let parsed = parse_with(&full, &ParseOptions::default());
        assert_eq!(parsed.len(), cap);
        assert!(!has_unread_article(&full, &parsed));
        let short = text_with(cap - 1);
        let parsed = parse_with(&short, &ParseOptions::default());
        assert_eq!(parsed.len(), cap - 1);
        assert!(has_unread_article(&short, &parsed));
    }

    fn today() -> VersionDate {
        VersionDate::parse("2026-10-29").unwrap()
    }

    fn run(env: PisteEnvironment) -> Run {
        run_with(Proof::of(env, false))
    }

    fn run_with(proof: Proof) -> Run {
        Run { proof, today: today(), remaining: Duration::from_secs(60), max_citations: 50 }
    }

    fn listing(id: &str, title: &str) -> CodeListing {
        CodeListing {
            id: LegiTextId::parse(id).unwrap(),
            title: title.to_owned(),
            etat: Some(LegalStatus::Vigueur),
        }
    }

    fn codes(corpus: &FakeCorpus) {
        corpus.push_list_codes(Ok(vec![
            listing(CIVIL, "Code civil"),
            listing(TRAVAIL, "Code du travail"),
        ]));
    }

    fn article(n: u32, num: Option<&str>, since: Option<CivilDate>, text: &str) -> ArticleText {
        ArticleText {
            article_id: ArticleId::parse(&format!("LEGIARTI{n:012}")).unwrap(),
            num: num.map(str::to_owned),
            etat: Some(LegalStatus::Vigueur),
            code_title: Some("Code civil".to_owned()),
            parent: None,
            path: vec![],
            full_sections_titre: None,
            date_debut: since,
            date_fin: None,
            text: LongText::from_plain(text).unwrap(),
            nota: None,
        }
    }

    fn not_found() -> CorpusError {
        CorpusError::NotFound { what: "/consult".to_owned() }
    }

    fn upstream() -> CorpusError {
        CorpusError::Upstream { status: Some(503), retryable: true, detail: "down".to_owned() }
    }

    fn hit(fond: Fond, id: &str) -> SearchHit {
        SearchHit::new(fond, DocumentId::parse(id).unwrap(), None).unwrap()
    }

    fn note_text(check: &CitationCheck) -> String {
        check.note.as_ref().map(Note::text).unwrap_or_default()
    }

    fn statuses(verification: &Verification) -> Vec<CheckStatus> {
        verification.checks.iter().map(|check| check.status).collect()
    }

    async fn verify(
        corpus: &FakeCorpus,
        env: PisteEnvironment,
        text: &str,
    ) -> Result<Verification, CorpusError> {
        verify_text(corpus, &crate::ports::NoDoctrine, &crate::ports::NoEuropeanLaw, run(env), text)
            .await
    }

    #[tokio::test]
    async fn n24_production_article_9999_is_not_found_with_a_dated_note() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Err(not_found()));
        let verification =
            verify(&corpus, PisteEnvironment::Production, "article 9999 du code civil")
                .await
                .unwrap();
        assert_eq!(verification.found, 1);
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::NotFound);
        assert_eq!(
            note_text(check),
            "Code civil has no article 9999 in force on 2026-10-29. The article may exist in an earlier or later version; retry with a date."
        );
        assert!(check.resolved.is_none());
        assert_eq!(
            corpus.seen_requests(),
            vec![
                PortRequest::ListCodes,
                PortRequest::FindArticle(
                    LegiTextId::parse(CIVIL).unwrap(),
                    "9999".to_owned(),
                    ArticleAt::Today(today())
                ),
            ]
        );
    }

    /// L2-09 (gap3-11) : `verify` nomme aussi les deux codes du CPCE, sans appel au corpus.
    #[tokio::test]
    async fn an_ambiguous_cpce_names_both_codes() {
        let corpus = FakeCorpus::new();
        let verification =
            verify(&corpus, PisteEnvironment::Production, "art. L. 32 CPCE").await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Ambiguous);
        let text = note_text(check);
        assert!(text.contains("Code des postes et des communications électroniques"), "{text}");
        assert!(text.contains("Code des procédures civiles d'exécution"), "{text}");
        assert_eq!(corpus.calls(), 0);
    }

    /// errors-6 rejoué par `fr_verify_citations` sur les titres réels de la sandbox : huit
    /// enregistrements, aucun le 17 mars 2021, donc « unresolvable » et non « 8 records match ».
    #[tokio::test]
    async fn eight_sandbox_records_none_on_the_cited_day_are_unresolvable() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok((1..=8)
            .map(|n| {
                let mut hit = hit(Fond::Juri, &format!("JURITEXT{n:012}"));
                hit.title = Some(
                    "Tribunal des Conflits, du 19 janvier 2004, 00-00.000, Publié au bulletin"
                        .to_owned(),
                );
                hit
            })
            .collect()));
        let verification =
            verify(&corpus, PisteEnvironment::Sandbox, "Cass. soc., 17 mars 2021, n° 00-00.000")
                .await
                .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Unresolvable);
        assert_eq!(
            note_text(check),
            "8 records share number 00-00.000, none dated 2021-03-17; dates found: 2004-01-19."
        );
        assert_eq!(corpus.calls_of("get_decision"), 0);
    }

    #[tokio::test]
    async fn n24_sandbox_article_9999_is_unresolvable_with_the_sandbox_note() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Err(not_found()));
        let verification =
            verify(&corpus, PisteEnvironment::Sandbox, "article 9999 du code civil").await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Unresolvable);
        assert_eq!(
            note_text(check),
            "No article record matches Code civil, art. 9999 on 2026-10-29 in the PISTE sandbox; \
             sandbox data differ from production. The article may exist in an earlier or later version; retry with a date."
        );
    }

    /// Une absence dans l'instantané local de l'index DILA n'est jamais `not_found` : un dump
    /// périmé ne prouve pas l'inexistence (V4-02). La note le dit, sans parler de bac à sable.
    #[tokio::test]
    async fn a_local_snapshot_never_proves_an_absence() {
        let text = "article 9999 du code civil et l'identifiant LEGIARTI000006419288";
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Err(not_found()));
        corpus.push_get_article(Err(not_found()));
        let verification = verify_text(
            &corpus,
            &crate::ports::NoDoctrine,
            &crate::ports::NoEuropeanLaw,
            run_with(Proof::Snapshot),
            text,
        )
        .await
        .unwrap();
        assert_eq!(verification.checks.len(), 2);
        for check in &verification.checks {
            assert_eq!(check.status, CheckStatus::Unresolvable, "{}", check.raw);
            let note = note_text(check);
            assert!(
                note.contains("in the local DILA snapshot, which may be out of date"),
                "{note}"
            );
            assert!(!note.contains("sandbox"), "{note}");
        }
        assert_eq!(
            note_text(&verification.checks[0]),
            "No article record matches Code civil, art. 9999 on 2026-10-29 in the local DILA \
             snapshot, which may be out of date."
        );
    }

    #[tokio::test]
    async fn sandbox_never_not_found() {
        // Une absence prouvée (article de code, identifiant) est `not_found` en production et
        // `unresolvable` en bac à sable, jamais `not_found` (00 §7).
        let text = "article 9999 du code civil et l'identifiant LEGIARTI000006419288";
        for (env, expected) in [
            (PisteEnvironment::Production, CheckStatus::NotFound),
            (PisteEnvironment::Sandbox, CheckStatus::Unresolvable),
        ] {
            let corpus = FakeCorpus::new();
            codes(&corpus);
            corpus.push_find_article(Err(not_found()));
            corpus.push_get_article(Err(not_found()));
            let verification = verify(&corpus, env, text).await.unwrap();
            assert_eq!(verification.checks.len(), 2, "{env:?}");
            for check in &verification.checks {
                assert_eq!(check.status, expected, "{env:?} {}", check.raw);
            }
            if env == PisteEnvironment::Sandbox {
                assert!(
                    verification.checks.iter().all(|check| note_text(check).contains("sandbox"))
                );
            }
        }
    }

    #[tokio::test]
    async fn n14_ecli_one_day_off_is_invalid_with_the_native_ecli() {
        let corpus = FakeCorpus::new();
        let mut found = hit(Fond::Cetat, "CETATEXT000054178503");
        found.title =
            Some("Conseil d'État, 2ème - 7ème chambres réunies, 29/05/2026, 506507".into());
        corpus.push_find_by_number(Ok(vec![found]));
        corpus.push_get_decision(Ok(Decision {
            decision_id: DecisionId::parse("CETATEXT000054178503").unwrap(),
            ecli: Some(Ecli::parse("ECLI:FR:CECHR:2026:506507.20260529").unwrap()),
            num: Some("506507".to_owned()),
            juridiction: None,
            formation: None,
            solution: None,
            numero_affaire: vec![],
            date_texte: CivilDate::new(2026, 5, 29),
            nature: None,
            title: Some("Conseil d'État, 2ème - 7ème chambres réunies, 29/05/2026, 506507".into()),
            text: LongText::from_plain("Texte de la décision.").unwrap(),
            official_summary: OfficialSummary::default(),
            cited_case_law: None,
            applied_texts: vec![],
        }));
        let verification =
            verify(&corpus, PisteEnvironment::Production, "ECLI:FR:CECHR:2026:506507.20260530")
                .await
                .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Invalid);
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), "CETATEXT000054178503");
        assert_eq!(note_text(check), "Native ECLI is ECLI:FR:CECHR:2026:506507.20260529.");
        assert_eq!(corpus.calls_of("find_by_number"), 1);
        assert!(matches!(
            &corpus.seen_requests()[0],
            PortRequest::FindByNumber(query)
                if query.fond == Fond::Cetat && query.value.as_str() == "506507"
        ));
    }

    /// U08 (related_diff-5) : deux décisions du Conseil d'État citées à la suite ne sont lues que
    /// comme la seconde, avec sa propre date : le corpus voit une citation, aucune note de date.
    #[tokio::test]
    async fn two_chained_ce_decisions_verify_without_date_mismatch() {
        let corpus = FakeCorpus::new();
        let id = "CETATEXT000022513010";
        corpus.push_find_by_number(Ok(vec![hit(Fond::Cetat, id)]));
        corpus.push_get_decision(Ok(Decision {
            decision_id: DecisionId::parse(id).unwrap(),
            ecli: None,
            num: Some("328757".to_owned()),
            juridiction: None,
            formation: None,
            solution: None,
            numero_affaire: vec![],
            date_texte: CivilDate::new(2010, 7, 23),
            nature: None,
            title: Some("Conseil d'État, 23/07/2010, 328757".into()),
            text: LongText::from_plain("Texte de la décision.").unwrap(),
            official_summary: OfficialSummary::default(),
            cited_case_law: None,
            applied_texts: vec![],
        }));
        let text = "CE, Ass., 30 mars 1966, Compagnie générale d'énergie radio-électrique, p. 257 ; \
                    CE, 23 juillet 2010, Soc. X, n° 328757.";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        assert_eq!(verification.checks.len(), 1);
        let check = &verification.checks[0];
        assert!(!note_text(check).contains("differs"));
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), id);
    }

    /// Repro de verify_citations-2 et -14 : les quatre pourvois de l'E2E (relevés C4), cités avec
    /// une autre chambre, sont `invalid` avec la vraie chambre en note.
    #[tokio::test]
    async fn a_cassation_citation_with_the_wrong_chamber_is_invalid_with_the_real_one() {
        for (text, id, date, formation, expected) in [
            (
                "Cass. civ. 1re, 25 novembre 2015, n° 14-24.444",
                "JURITEXT000031539712",
                (2015, 11, 25),
                "CHAMBRE_SOCIALE",
                "Cited chamber CIV1 differs from the official record (SOC).",
            ),
            (
                "Cass. crim., 6 octobre 2006, n° 05-13.255",
                "JURITEXT000007052928",
                (2006, 10, 6),
                "ASSEMBLEE_PLENIERE",
                "Cited chamber CRIM differs from the official record (AP).",
            ),
            (
                "Cass. com., 29 mars 1991, n° 89-15.231",
                "JURITEXT000007026394",
                (1991, 3, 29),
                "ASSEMBLEE_PLENIERE",
                "Cited chamber COM differs from the official record (AP).",
            ),
            (
                "Cass. soc., 21 décembre 2007, n° 06-12.769",
                "JURITEXT000017739957",
                (2007, 12, 21),
                "CHAMBRE_MIXTE",
                "Cited chamber SOC differs from the official record (MIXTE).",
            ),
        ] {
            let corpus = FakeCorpus::new();
            corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, id)]));
            corpus.push_get_decision(Ok(Decision {
                decision_id: DecisionId::parse(id).unwrap(),
                ecli: None,
                num: None,
                juridiction: None,
                formation: Some(formation.to_owned()),
                solution: None,
                numero_affaire: vec![],
                date_texte: CivilDate::new(date.0, date.1, date.2),
                nature: Some("ARRET".to_owned()),
                title: None,
                text: LongText::from_plain("Texte de la décision.").unwrap(),
                official_summary: OfficialSummary::default(),
                cited_case_law: None,
                applied_texts: vec![],
            }));
            let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
            let check = &verification.checks[0];
            assert_eq!(check.status, CheckStatus::Invalid, "{text}");
            assert_eq!(note_text(check), expected, "{text}");
            assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), id);
        }
    }

    /// Décision de la Cour de cassation du relevé C4 (14-24.444, chambre sociale) ou du relevé
    /// 24-13.470 (première chambre civile), bâtie à la main.
    fn cassation_record(id: &str, formation: &str, date: (u16, u8, u8)) -> Decision {
        Decision {
            decision_id: DecisionId::parse(id).unwrap(),
            ecli: None,
            num: None,
            juridiction: None,
            formation: Some(formation.to_owned()),
            solution: None,
            numero_affaire: vec![],
            date_texte: CivilDate::new(date.0, date.1, date.2),
            nature: Some("ARRET".to_owned()),
            title: None,
            text: LongText::from_plain("Texte de la décision.").unwrap(),
            official_summary: OfficialSummary::default(),
            cited_case_law: None,
            applied_texts: vec![],
        }
    }

    const SOC_ID: &str = "JURITEXT000031539712";
    const CIV1_ID: &str = "JURITEXT000051743650";

    /// Corpus qui répond `SOC_ID` (relevé C4) à la première recherche.
    fn soc_corpus() -> FakeCorpus {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, SOC_ID)]));
        corpus.push_get_decision(Ok(cassation_record(SOC_ID, "CHAMBRE_SOCIALE", (2015, 11, 25))));
        corpus
    }

    /// Corpus qui répond `CIV1_ID` (relevé 24-13.470) à la première recherche.
    fn civ1_corpus() -> FakeCorpus {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, CIV1_ID)]));
        corpus.push_get_decision(Ok(cassation_record(CIV1_ID, "CHAMBRE_CIVILE_1", (2025, 6, 4))));
        corpus
    }

    /// U12 V3 : date à tirets et mauvaise chambre : `invalid` avec la vraie chambre.
    #[tokio::test]
    async fn a_dashed_date_with_the_wrong_chamber_is_invalid() {
        let corpus = soc_corpus();
        let verification =
            verify(&corpus, PisteEnvironment::Production, "Cass. crim. 25-11-2015, n° 14-24.444")
                .await
                .unwrap();
        assert_eq!(verification.found, 1);
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Invalid);
        assert_eq!(note_text(check), "Cited chamber CRIM differs from the official record (SOC).");
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), SOC_ID);
        assert_eq!(check.raw, "Cass. crim. 25-11-2015, n° 14-24.444");
    }

    /// U12 V1 : une date à tirets antérieure au pourvoi est `invalid` hors ligne.
    #[tokio::test]
    async fn a_dashed_date_before_the_year_of_the_appeal_is_invalid_offline() {
        let corpus = soc_corpus();
        let verification =
            verify(&corpus, PisteEnvironment::Production, "Cass. crim. 01-01-2000, n° 14-24.444")
                .await
                .unwrap();
        assert_eq!(verification.found, 1);
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Invalid);
        assert_eq!(note_text(check), "The year of the appeal number is after the decision year.");
        assert_eq!(corpus.calls(), 0);
    }

    /// U12 V8 : date citée à tirets différente de la date officielle : `invalid`.
    #[tokio::test]
    async fn a_dashed_date_that_differs_is_invalid() {
        let corpus = civ1_corpus();
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass.civ.1re, 4 juin 2024, n° 24-13.470",
        )
        .await
        .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Invalid);
        assert_eq!(
            note_text(check),
            "Cited date 2024-06-04 differs from the official record (2025-06-04)."
        );
        let corpus = soc_corpus();
        let verification =
            verify(&corpus, PisteEnvironment::Production, "Cass. soc. 26-11-2015, n° 14-24.444")
                .await
                .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Invalid);
        assert_eq!(
            note_text(check),
            "Cited date 2015-11-26 differs from the official record (2015-11-25)."
        );
    }

    /// U12 V6 et V7 : `civ.` collé à son ordinal est une chambre, comparée.
    #[tokio::test]
    async fn a_glued_chamber_is_compared() {
        let corpus = civ1_corpus();
        let wrong =
            verify(&corpus, PisteEnvironment::Production, "Cass.civ.2e, 4 juin 2025, n° 24-13.470")
                .await
                .unwrap();
        assert_eq!(wrong.checks[0].status, CheckStatus::Invalid);
        assert_eq!(
            note_text(&wrong.checks[0]),
            "Cited chamber CIV2 differs from the official record (CIV1)."
        );
        let corpus = civ1_corpus();
        let right = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass.civ.1re, 4 juin 2025, n° 24-13.470",
        )
        .await
        .unwrap();
        assert_eq!(right.checks[0].status, CheckStatus::Verified);
        assert_eq!(right.checks[0].note, None);
        assert_eq!(right.checks[0].raw, "civ.1re, 4 juin 2025, n° 24-13.470");
    }

    /// U12 G2bis : `2e ch. civ.` est une chambre, comparée.
    #[tokio::test]
    async fn an_ordinal_ch_civ_chamber_is_compared() {
        let corpus = civ1_corpus();
        let wrong = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. 2e ch. civ., 4 juin 2025, n° 24-13.470",
        )
        .await
        .unwrap();
        assert_eq!(wrong.checks[0].status, CheckStatus::Invalid);
        assert_eq!(
            note_text(&wrong.checks[0]),
            "Cited chamber CIV2 differs from the official record (CIV1)."
        );
    }

    /// U12 G4 : la chambre écrite devant « de la Cour de cassation » est comparée.
    #[tokio::test]
    async fn a_chamber_before_the_court_name_is_compared() {
        let corpus = soc_corpus();
        let wrong = verify(
            &corpus,
            PisteEnvironment::Production,
            "Chambre criminelle de la Cour de cassation, 25 novembre 2015, n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(wrong.checks[0].status, CheckStatus::Invalid);
        assert_eq!(
            note_text(&wrong.checks[0]),
            "Cited chamber CRIM differs from the official record (SOC)."
        );
    }

    /// U12 AM-84 : « Cass. crim., n° X » sans date : la chambre est comparée.
    #[tokio::test]
    async fn a_chamber_without_a_date_is_compared() {
        let corpus = soc_corpus();
        let wrong = verify(&corpus, PisteEnvironment::Production, "Cass. crim., n° 14-24.444")
            .await
            .unwrap();
        assert_eq!(wrong.found, 1);
        assert_eq!(wrong.checks[0].status, CheckStatus::Invalid);
        assert_eq!(
            note_text(&wrong.checks[0]),
            "Cited chamber CRIM differs from the official record (SOC)."
        );
        let corpus = soc_corpus();
        let right = verify(&corpus, PisteEnvironment::Production, "Cass. soc., n° 14-24.444")
            .await
            .unwrap();
        assert_eq!(right.checks[0].status, CheckStatus::Verified);
        assert_eq!(right.checks[0].note, None);
    }

    /// U12 V9 : un pourvoi entre parenthèses est une seule citation, contrôlée hors ligne quand
    /// l'année est postérieure.
    #[tokio::test]
    async fn a_parenthesised_number_is_one_citation() {
        let corpus = soc_corpus();
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. com., 12 mars 1999 (n° 14-24.444)",
        )
        .await
        .unwrap();
        assert_eq!(verification.found, 1);
        assert_eq!(verification.checks[0].status, CheckStatus::Invalid);
        assert_eq!(corpus.calls(), 0);
    }

    /// U12 : une citation entre parenthèses et vérifiée reste une citation (deux appels).
    #[tokio::test]
    async fn a_verified_parenthesised_number_keeps_one_citation() {
        let corpus = soc_corpus();
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25 novembre 2015 (pourvoi n° 14-24.444)",
        )
        .await
        .unwrap();
        assert_eq!(verification.found, 1);
        assert_eq!(verification.checks[0].status, CheckStatus::Verified);
        assert_eq!(verification.checks[0].note, None);
        assert_eq!(corpus.calls_of("find_by_number"), 1);
        assert_eq!(corpus.calls_of("get_decision"), 1);
    }

    /// U12 (garde) : 3e cas de la repro E2E, tête juste : `verified` sans note, deux appels.
    #[tokio::test]
    async fn a_right_dashed_head_stays_verified_without_a_head_note() {
        let corpus = soc_corpus();
        let verification =
            verify(&corpus, PisteEnvironment::Production, "Cass. soc. 25-11-2015, n° 14-24.444")
                .await
                .unwrap();
        assert_eq!(verification.found, 1);
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(check.note, None);
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), SOC_ID);
        assert_eq!(corpus.calls(), 2);
    }

    /// U12 F2 : un pourvoi dont la tête n'est pas lue est `verified` avec la note ; un pourvoi nu
    /// n'a pas de note.
    #[tokio::test]
    async fn an_unread_head_is_reported() {
        let head_not_read = "Only the case number was matched: the court, chamber or date written \
                             before it was not read and not checked.";
        for text in [
            "Cass. soc., 25/11/15, n° 14-24.444",
            "Cass. soc., nov. 2015, n° 14-24.444",
            "Cass. soc., req. n° 14-24.444",
        ] {
            let corpus = soc_corpus();
            let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
            let check = &verification.checks[0];
            assert_eq!(check.status, CheckStatus::Verified, "{text}");
            assert_eq!(note_text(check), head_not_read, "{text}");
        }
        let corpus = soc_corpus();
        let bare = verify(&corpus, PisteEnvironment::Production, "n° 14-24.444").await.unwrap();
        assert_eq!(bare.checks[0].status, CheckStatus::Verified);
        assert_eq!(bare.checks[0].note, None);
    }

    /// U12 F2 : une citation qui n'est pas `verified` garde la note de son statut seule.
    #[test]
    fn a_status_other_than_verified_keeps_its_own_note_alone() {
        let item =
            lf_domain::citation::parse("Cass. soc., 25/11/15, n° 14-24.444 et 14-24.445").remove(0);
        assert!(item.flags.contains(&Flag::TeteDecisionNonLue));
        let own = Some(Note::NoCourt);
        for status in [CheckStatus::Invalid, CheckStatus::NotFound, CheckStatus::Ambiguous] {
            assert_eq!(with_reading_gaps(status, own.clone(), &item), own, "{status:?}");
            assert_eq!(with_reading_gaps(status, None, &item), None, "{status:?}");
        }
        // Sans note de statut, les deux écarts se suivent ; derrière une longue note, la borne de
        // 200 caractères ne garde que ce qui tient en entier.
        let both = with_reading_gaps(CheckStatus::Verified, None, &item).unwrap();
        assert_eq!(
            both.text(),
            "Only the case number was matched: the court, chamber or date written before it was \
             not read and not checked. Only the first case number was checked."
        );
        let after_own = with_reading_gaps(CheckStatus::Verified, own, &item).unwrap();
        assert!(after_own.text().starts_with("No court given"));
        assert!(after_own.text().chars().count() <= 200);
        let bare =
            lf_domain::citation::parse("Cass. soc., 25 novembre 2015, n° 14-24.444").remove(0);
        assert_eq!(with_reading_gaps(CheckStatus::Verified, None, &bare), None);
    }

    /// U12 F2 : la note n'est posée que sur la citation à tête non lue.
    #[tokio::test]
    async fn the_head_not_read_note_is_set_only_on_the_citation_with_an_unread_head() {
        let corpus = soc_corpus();
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25/11/15, n° 14-24.444 ; et ailleurs : n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(verification.checks.len(), 2);
        assert!(note_text(&verification.checks[0]).starts_with("Only the case number was matched"));
        assert_eq!(verification.checks[1].note, None);
    }

    /// U12 F2 (garde) : le drapeau ne scinde pas la clé de résolution, une seule recherche.
    #[tokio::test]
    async fn the_head_not_read_flag_does_not_split_the_resolution_key() {
        let corpus = soc_corpus();
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25/11/15, n° 14-24.444 ; et ailleurs : n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(verification.checks.len(), 2);
        assert_eq!(corpus.calls_of("find_by_number"), 1);
    }

    /// Corpus qui répond `SOC_ID` à `times` résolutions successives (une recherche, une lecture).
    fn soc_corpus_for(times: usize) -> FakeCorpus {
        let corpus = FakeCorpus::new();
        for _ in 0..times {
            corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, SOC_ID)]));
            corpus.push_get_decision(Ok(cassation_record(
                SOC_ID,
                "CHAMBRE_SOCIALE",
                (2015, 11, 25),
            )));
        }
        corpus
    }

    /// U12 (garde de coût, AM-82) : un même pourvoi cité avec une tête à tirets puis nu a deux clés
    /// de résolution, donc deux résolutions (deux recherches, deux lectures). Deux mentions
    /// identiques n'en font qu'une. Le nombre est celui de `key_of`, fixé ici sans le changer.
    #[tokio::test]
    async fn a_pourvoi_cited_with_a_dashed_head_then_bare_costs_two_resolutions() {
        let corpus = soc_corpus_for(3);
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25-11-2015, n° 14-24.444 ; et ailleurs : n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(verification.checks.len(), 2);
        assert_eq!(corpus.calls_of("find_by_number"), 2);
        assert_eq!(corpus.calls_of("get_decision"), 2);
        // Deux fois la même tête à tirets : une seule résolution.
        let corpus = soc_corpus_for(3);
        let twice = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25-11-2015, n° 14-24.444 ; Cass. soc., 25-11-2015, n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(twice.checks.len(), 2);
        assert_eq!(corpus.calls_of("find_by_number"), 1);
        assert_eq!(corpus.calls_of("get_decision"), 1);
    }

    /// U12 (garde de coût, AM-84) : un pourvoi cité avec sa chambre sans date puis nu a deux clés de
    /// résolution (une de plus qu'en 1.1.0, où les deux mentions étaient `n° X`) ; avec une tête à
    /// tirets en plus, trois. Trois mentions nues ou identiques n'en font qu'une.
    #[tokio::test]
    async fn a_pourvoi_cited_with_a_chamber_then_bare_costs_one_resolution_more_than_in_1_1_0() {
        let corpus = soc_corpus_for(3);
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., n° 14-24.444 ; et ailleurs : n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(verification.checks.len(), 2);
        assert_eq!(corpus.calls_of("find_by_number"), 2);
        assert_eq!(corpus.calls_of("get_decision"), 2);
        // La tête à tirets, la chambre sans date et le numéro nu : trois clés, trois résolutions.
        let corpus = soc_corpus_for(4);
        let three = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25-11-2015, n° 14-24.444 ; Cass. soc., n° 14-24.444 ; et ailleurs : n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(three.checks.len(), 3);
        assert_eq!(corpus.calls_of("find_by_number"), 3);
        assert_eq!(corpus.calls_of("get_decision"), 3);
        // Trois mentions nues : une seule résolution, comme en 1.1.0.
        let corpus = soc_corpus_for(3);
        let bare = verify(
            &corpus,
            PisteEnvironment::Production,
            "n° 14-24.444 ; et ailleurs : n° 14-24.444 ; enfin : n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(bare.checks.len(), 3);
        assert_eq!(corpus.calls_of("find_by_number"), 1);
        assert_eq!(corpus.calls_of("get_decision"), 1);
    }

    /// U12 (garde) : la clé de résolution ignore le seul nouveau drapeau, pas les autres drapeaux
    /// d'information.
    #[test]
    fn key_of_is_unchanged_for_the_existing_info_flags() {
        let base = lf_domain::citation::parse("Cass. soc., 25 novembre 2015, n° 14-24.444");
        let item = base[0].clone();
        let plain = key_of(&item);
        for flag in
            [lf_domain::citation::Flag::DateRepublicaine, lf_domain::citation::Flag::MojibakeRepare]
        {
            let mut flagged = item.clone();
            flagged.flags.push(flag);
            assert_eq!(
                key_of(&flagged),
                format!("{:?}|{:?}|{:?}", flagged.value, flagged.ambiguity, flagged.flags)
            );
            assert_ne!(key_of(&flagged), plain);
        }
    }

    /// U12 F2 : le drapeau de tête non lue n'entre pas dans la clé de résolution.
    #[test]
    fn key_of_ignores_the_head_not_read_flag() {
        let item =
            lf_domain::citation::parse("Cass. soc., 25 novembre 2015, n° 14-24.444")[0].clone();
        let plain = key_of(&item);
        let mut unread = item.clone();
        unread.flags.push(lf_domain::citation::Flag::TeteDecisionNonLue);
        assert_eq!(key_of(&unread), plain);
        unread.flags.push(lf_domain::citation::Flag::DateRepublicaine);
        assert_ne!(key_of(&unread), plain);
    }

    /// U12 F3 : pourvois joints, seul le premier est contrôlé, la note le dit.
    #[tokio::test]
    async fn only_the_first_case_number_is_checked_note() {
        let corpus = soc_corpus();
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25 novembre 2015, n° 14-24.444 et 14-24.445",
        )
        .await
        .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(note_text(check), "Only the first case number was checked.");
        assert_eq!(corpus.calls_of("find_by_number"), 1);
        // Un seul numéro : aucune note.
        let corpus = soc_corpus();
        let one = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25 novembre 2015, n° 14-24.444",
        )
        .await
        .unwrap();
        assert_eq!(one.checks[0].note, None);
    }

    /// U12 : un extrait collé après le fermant est rattaché à la décision.
    #[tokio::test]
    async fn a_quote_after_a_parenthesised_number_is_attached() {
        let corpus = soc_corpus();
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cass. soc., 25 novembre 2015 (n° 14-24.444) : « Texte de la décision. »",
        )
        .await
        .unwrap();
        assert!(!verification.unattached_quote);
        assert_eq!(verification.checks[0].quote, Some(QuoteCheck::Match));
    }

    #[tokio::test]
    async fn n07_year_mismatch_is_invalid_with_the_real_law() {
        let corpus = FakeCorpus::new();
        let mut law = hit(Fond::Loda, "LEGITEXT000033202746");
        law.nature = Some("LOI".to_owned());
        law.date = CivilDate::new(2016, 10, 7);
        law.title = Some("LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique".into());
        corpus.push_find_by_number(Ok(vec![law]));
        let verification =
            verify(&corpus, PisteEnvironment::Production, "loi n° 2016-1321 du 7 octobre 2015")
                .await
                .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Invalid);
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), "LEGITEXT000033202746");
        assert_eq!(
            note_text(check),
            "Cited date 2015-10-07 differs from the official record (2016-10-07)."
        );
        assert!(matches!(
            &corpus.seen_requests()[0],
            PortRequest::FindByNumber(query)
                if query.fond == Fond::Loda && query.value.as_str() == "2016-1321"
        ));
    }

    /// Repros de ground_truth-1 et de resolve-2 : la loi de 1978 n'est indexée que sous
    /// `78-17` (sandbox) et sa date citée est celle de la signature, pas de l'entrée en vigueur.
    #[tokio::test]
    async fn a_pre_2000_law_is_verified_by_its_short_number_and_its_signature_date() {
        let corpus = FakeCorpus::new();
        let mut law = hit(Fond::Loda, "LEGITEXT000006068624");
        law.nature = Some("LOI".to_owned());
        law.date = CivilDate::new(1978, 1, 7);
        law.title = Some(
            "Loi n° 78-17 du 6 janvier 1978 relative à l'informatique, aux fichiers et aux libertés"
                .into(),
        );
        corpus.push_find_by_number(Ok(vec![law]));
        let verification =
            verify(&corpus, PisteEnvironment::Production, "loi n° 78-17 du 6 janvier 1978")
                .await
                .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(note_text(check), "");
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), "LEGITEXT000006068624");
        assert!(matches!(
            &corpus.seen_requests()[0],
            PortRequest::FindByNumber(query)
                if query.fond == Fond::Loda && query.value.as_str() == "78-17"
        ));
    }

    #[tokio::test]
    async fn n25_renumbered_article_is_verified_but_the_quote_differs() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Ok(article(
            6_419_288,
            Some("1382"),
            CivilDate::new(2016, 10, 1),
            "Chacun a droit au respect de sa vie privée.",
        )));
        let text = "la responsabilité délictuelle de l'article 1382 du code civil : « Tout fait \
                    quelconque de l'homme, qui cause à autrui un dommage, oblige celui par la \
                    faute duquel il est arrivé à le réparer »";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(check.quote, Some(QuoteCheck::QuoteMismatch));
        assert_eq!(
            note_text(check),
            "Quoted text not found in the official text. Current version in force since 2016-10-01."
        );
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), "LEGIARTI000006419288");
    }

    /// Revue finale S1 : un extrait fait de repères tolérés que le budget d'états ne laisse pas
    /// comparer (665 repères contre un article de 2 000 mots) n'est ni `match` ni `quote_mismatch` :
    /// `quote` reste absent et la note le dit, en tête de celle de la version.
    #[tokio::test]
    async fn a_quote_too_long_to_compare_is_not_checked_and_says_so() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        let official = "mot ".repeat(2_000);
        corpus.push_find_article(Ok(article(
            6_419_288,
            Some("9"),
            CivilDate::new(2016, 10, 1),
            &official,
        )));
        let quoted = format!("{}zzz", "1. ".repeat(665));
        let text = format!("Selon l'article 9 du code civil, « {quoted} »");
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(check.quote, None);
        assert_eq!(
            note_text(check),
            "The quoted passage was too long to compare and was not checked. Current version in \
             force since 2016-10-01."
        );
    }

    /// Les trois issues de `with_quote_gap` pour un extrait trop long : en tête d'une note
    /// `verified`, seule sans note, absente d'un autre statut.
    #[test]
    fn the_too_long_quote_note_goes_first_and_only_on_a_verified_citation() {
        let since = Note::VersionSince(CivilDate::new(2016, 10, 1).unwrap());
        assert_eq!(
            with_quote_gap(CheckStatus::Verified, Some(since.clone()), None, true),
            Some(Note::QuoteTooLong.then(since.clone()))
        );
        assert_eq!(
            with_quote_gap(CheckStatus::Verified, None, None, true),
            Some(Note::QuoteTooLong)
        );
        assert_eq!(
            with_quote_gap(CheckStatus::Invalid, Some(since.clone()), None, true),
            Some(since)
        );
    }

    /// Sans note de version, un extrait infidèle porte à lui seul la note `QuoteMismatch`, et un
    /// extrait fidèle n'en porte aucune.
    #[tokio::test]
    async fn a_quote_mismatch_is_noted_only_when_nothing_else_is() {
        for (quoted, expected_quote, expected_note) in [
            (
                "Tout fait quelconque de l'homme",
                QuoteCheck::QuoteMismatch,
                "Quoted text not found in the official text.",
            ),
            ("Chacun a droit au respect de sa vie privée", QuoteCheck::Match, ""),
        ] {
            let corpus = FakeCorpus::new();
            codes(&corpus);
            // `Today` et pas de début de version : l'issue vérifiée n'a pas de note.
            corpus.push_find_article(Ok(article(
                6_419_288,
                Some("9"),
                None,
                "Chacun a droit au respect de sa vie privée.",
            )));
            let text = format!("Selon l'article 9 du code civil, « {quoted} »");
            let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
            let check = &verification.checks[0];
            assert_eq!(check.status, CheckStatus::Verified, "{quoted}");
            assert_eq!(check.quote, Some(expected_quote), "{quoted}");
            assert_eq!(note_text(check), expected_note, "{quoted}");
        }
    }

    /// Repro de verify_citations-7 : l'art. 1240 en vigueur depuis 2016-10-01, cité avec un extrait
    /// faux, ne garde plus la seule note de version. Jumeau : l'extrait fidèle garde la note de
    /// version seule.
    #[tokio::test]
    async fn a_false_quote_on_a_current_article_leads_the_version_note() {
        for (quoted, expected_quote, expected_note) in [
            (
                "Le chat est un animal domestique",
                QuoteCheck::QuoteMismatch,
                "Quoted text not found in the official text. Current version in force since 2016-10-01.",
            ),
            (
                "Tout fait quelconque de l'homme",
                QuoteCheck::Match,
                "Current version in force since 2016-10-01.",
            ),
        ] {
            let corpus = FakeCorpus::new();
            codes(&corpus);
            corpus.push_find_article(Ok(article(
                32_041_571,
                Some("1240"),
                CivilDate::new(2016, 10, 1),
                "Tout fait quelconque de l'homme, qui cause à autrui un dommage, oblige celui par \
                 la faute duquel il est arrivé à le réparer.",
            )));
            let text = format!("Art. 1240 C. civ. : « {quoted}. »");
            let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
            let check = &verification.checks[0];
            assert_eq!(check.status, CheckStatus::Verified, "{quoted}");
            assert_eq!(check.quote, Some(expected_quote), "{quoted}");
            assert_eq!(note_text(check), expected_note, "{quoted}");
        }
    }

    fn cassation_decision(id: &str, formation: &str, date: (u16, u8, u8)) -> Decision {
        Decision {
            decision_id: DecisionId::parse(id).unwrap(),
            ecli: None,
            num: None,
            juridiction: None,
            formation: Some(formation.to_owned()),
            solution: None,
            numero_affaire: vec![],
            date_texte: CivilDate::new(date.0, date.1, date.2),
            nature: Some("ARRET".to_owned()),
            title: None,
            text: LongText::from_plain("Texte de la décision.").unwrap(),
            official_summary: OfficialSummary::default(),
            cited_case_law: None,
            applied_texts: vec![],
        }
    }

    /// Le statut `invalid` garde sa vraie raison en tête, même avec un extrait faux : la note de
    /// l'écart de chambre n'est pas enveloppée et reste dans les 200 caractères.
    #[tokio::test]
    async fn a_hard_field_gap_stays_ahead_of_the_quote_gap() {
        let corpus = FakeCorpus::new();
        let id = "JURITEXT000017739957";
        corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, id)]));
        corpus.push_get_decision(Ok(cassation_decision(id, "CHAMBRE_MIXTE", (2007, 12, 21))));
        let text = "Cass. soc., 21 décembre 2007, n° 06-12.769 : « Phrase qui ne figure pas ici »";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Invalid);
        assert_eq!(check.quote, Some(QuoteCheck::QuoteMismatch));
        let note = note_text(check);
        assert_eq!(note, "Cited chamber SOC differs from the official record (MIXTE).");
        assert!(note.chars().count() <= 200);
    }

    /// `ChamberNotCompared` est une note de statut `verified` : l'écart d'extrait passe devant,
    /// et sans écart la note reste seule.
    #[tokio::test]
    async fn the_chamber_not_compared_note_does_not_hide_a_quote_gap() {
        for (quoted, expected_quote, expected_note) in [
            (
                "Phrase qui ne figure pas ici",
                QuoteCheck::QuoteMismatch,
                "Quoted text not found in the official text. The cited chamber could not be \
                 compared: the official record gives a formation that is not a modern Cour de \
                 cassation chamber.",
            ),
            (
                "Texte de la décision",
                QuoteCheck::Match,
                "The cited chamber could not be compared: the official record gives a formation \
                 that is not a modern Cour de cassation chamber.",
            ),
        ] {
            let corpus = FakeCorpus::new();
            let id = "JURITEXT000017739957";
            corpus.push_find_by_number(Ok(vec![hit(Fond::Juri, id)]));
            corpus.push_get_decision(Ok(cassation_decision(id, "CT0196", (2007, 12, 21))));
            let text = format!("Cass. soc., 21 décembre 2007, n° 06-12.769 : « {quoted} »");
            let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
            let check = &verification.checks[0];
            assert_eq!(check.status, CheckStatus::Verified, "{quoted}");
            assert_eq!(check.quote, Some(expected_quote), "{quoted}");
            let note = note_text(check);
            assert_eq!(note, expected_note, "{quoted}");
            assert!(note.chars().count() <= 200, "{note}");
        }
    }

    /// La date du jour est transmise à l'analyse : une année future est un fait impossible,
    /// décidé sans appel au corpus (drapeau `annee_future`).
    #[tokio::test]
    async fn a_future_year_is_decided_offline_from_the_run_date() {
        let corpus = FakeCorpus::new();
        let verification =
            verify(&corpus, PisteEnvironment::Production, "ECLI:FR:CCASS:2099:C100399")
                .await
                .unwrap();
        assert_eq!(statuses(&verification), vec![CheckStatus::Invalid]);
        assert!(note_text(&verification.checks[0]).contains("in the future"));
        assert_eq!(corpus.calls(), 0);
    }

    #[tokio::test]
    async fn n25_a_faithful_quote_matches() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Ok(article(
            6_419_288,
            Some("9"),
            CivilDate::new(1994, 7, 30),
            "Chacun a droit au respect de sa vie privée.",
        )));
        let text =
            "Selon l'article 9 du code civil, « Chacun a droit au respect de sa vie privée »";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        assert_eq!(verification.checks[0].status, CheckStatus::Verified);
        assert_eq!(verification.checks[0].quote, Some(QuoteCheck::Match));
    }

    #[tokio::test]
    async fn n20_n02_and_n32_are_decided_without_any_call() {
        for (text, expected) in [
            ("Crim., 28 mars 2018", CheckStatus::Ambiguous),
            ("Le préavis est fixé par L. 1234-5.", CheckStatus::Ambiguous),
            (
                "à la lumière de la directive 85/374/CEE du Conseil du 25 juillet 1985",
                CheckStatus::Unresolvable,
            ),
        ] {
            let corpus = FakeCorpus::new();
            let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
            assert_eq!(statuses(&verification), vec![expected], "{text}");
            assert_eq!(corpus.calls(), 0, "{text}");
        }
    }

    #[tokio::test]
    async fn p110_court_of_appeal_not_found_is_out_of_coverage_never_not_found() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "Cour d'appel de Paris, Pôle 1 - Chambre 12, 23 juin 2025, n°24/15215",
        )
        .await
        .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Unresolvable);
        assert_eq!(
            note_text(check),
            "Légifrance only holds a selection of Cour d'appel decisions; absence is not proof \
             (see fr_coverage)."
        );
        assert!(matches!(
            &corpus.seen_requests()[0],
            PortRequest::FindByNumber(query)
                if query.fond == Fond::Juri && query.value.as_str() == "24/15215"
        ));
    }

    // ----------------------------------------------------------------------------------------
    // Cours administratives d'appel (U04)
    // ----------------------------------------------------------------------------------------

    const CAA_ID: &str = "CETATEXT000054955709";
    const MODERN_CAA_TITLE: &str =
        "CAA de MARSEILLE, 5ème chambre, 02/10/2026, 25MA02308, Inédit au recueil Lebon";
    const OLD_CAA_TITLE: &str = "Cour administrative d'appel de Paris, 3e chambre, du 4 juin 1996, \
                                 94PA01899, publié au recueil Lebon";

    fn caa_hit(title: &str) -> SearchHit {
        let mut found = hit(Fond::Cetat, CAA_ID);
        found.title = Some(title.to_owned());
        found
    }

    fn caa_decision(juridiction: &str, date: CivilDate) -> Decision {
        Decision {
            decision_id: DecisionId::parse(CAA_ID).unwrap(),
            ecli: None,
            num: None,
            juridiction: Some(juridiction.to_owned()),
            formation: None,
            solution: None,
            numero_affaire: vec![],
            date_texte: Some(date),
            nature: None,
            title: None,
            text: LongText::from_plain("Texte de la décision.").unwrap(),
            official_summary: OfficialSummary::default(),
            cited_case_law: None,
            applied_texts: vec![],
        }
    }

    #[tokio::test]
    async fn a_caa_citation_is_verified_like_fr_resolve() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![caa_hit(MODERN_CAA_TITLE)]));
        corpus.push_get_decision(Ok(caa_decision(
            "CAA de MARSEILLE",
            CivilDate::new(2026, 10, 2).unwrap(),
        )));
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "CAA Marseille, 2 octobre 2026, n° 25MA02308",
        )
        .await
        .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(note_text(check), "");
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), CAA_ID);
        // Une CAA absente du fond reste `unresolvable`, avec la note de sélection.
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "CAA Marseille, 2 octobre 2026, n° 25MA02308",
        )
        .await
        .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Unresolvable);
        assert_eq!(
            note_text(check),
            "Légifrance only holds a selection of CAA decisions; absence is not proof \
             (see fr_coverage)."
        );
    }

    #[tokio::test]
    async fn a_caa_seat_mismatch_is_invalid_in_verify() {
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![caa_hit(MODERN_CAA_TITLE)]));
        corpus.push_get_decision(Ok(caa_decision(
            "CAA de MARSEILLE",
            CivilDate::new(2026, 10, 2).unwrap(),
        )));
        let verification =
            verify(&corpus, PisteEnvironment::Production, "CAA Lyon, 2 octobre 2026, n° 25MA02308")
                .await
                .unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Invalid);
        assert_eq!(
            note_text(check),
            "Cited seat Lyon differs from the official record (Marseille)."
        );
    }

    fn twenty_caa_citations() -> String {
        (1..=20)
            .map(|n| format!("CAA Marseille, 2 octobre 2026, n° 25MA023{n:02}."))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[tokio::test]
    async fn twenty_caa_citations_cost_one_get_decision_each() {
        let corpus = FakeCorpus::new();
        for _ in 0..20 {
            corpus.push_find_by_number(Ok(vec![caa_hit(MODERN_CAA_TITLE)]));
            corpus.push_get_decision(Ok(caa_decision(
                "CAA de MARSEILLE",
                CivilDate::new(2026, 10, 2).unwrap(),
            )));
        }
        let verification =
            verify(&corpus, PisteEnvironment::Production, &twenty_caa_citations()).await.unwrap();
        assert_eq!(verification.checks.len(), 20);
        assert_eq!(corpus.calls_of("get_decision"), 20);
        assert!(statuses(&verification).iter().all(|status| *status == CheckStatus::Verified));
    }

    #[tokio::test]
    async fn twenty_old_title_caa_citations_verify_within_the_time_budget() {
        // Titres anciens, déjà reconnus par la 1.1.0 : statuts et budget de temps seulement, aucun
        // compte d'appels (le compte change avec U04 : il est porté par le test rouge ci-dessus).
        let corpus = FakeCorpus::new();
        for _ in 0..20 {
            corpus.push_find_by_number(Ok(vec![caa_hit(OLD_CAA_TITLE)]));
            corpus.push_get_decision(Ok(caa_decision(
                "CAA de PARIS",
                CivilDate::new(1996, 6, 4).unwrap(),
            )));
        }
        let text = (1..=20)
            .map(|n| format!("CAA Paris, 4 juin 1996, n° 94PA018{n:02}."))
            .collect::<Vec<_>>()
            .join(" ");
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        assert_eq!(verification.checks.len(), 20);
        assert!(statuses(&verification).iter().all(|status| *status == CheckStatus::Verified));
        assert!(verification.checks.iter().all(|check| !note_text(check).contains("time budget")));
    }

    #[tokio::test]
    async fn a_caa_consultation_failure_does_not_hide_the_other_citations() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_by_number(Ok(vec![caa_hit(OLD_CAA_TITLE)]));
        corpus.push_get_decision(Err(upstream()));
        corpus.push_find_article(Ok(article(
            6_419_288,
            Some("9"),
            CivilDate::new(2016, 10, 1),
            "Chacun a droit au respect de sa vie privée.",
        )));
        let verification = verify(
            &corpus,
            PisteEnvironment::Production,
            "CAA Paris, 4 juin 1996, n° 94PA01899 ; article 9 du code civil.",
        )
        .await
        .unwrap();
        assert_eq!(statuses(&verification), [CheckStatus::Unresolvable, CheckStatus::Verified]);
    }

    #[tokio::test]
    async fn a_quote_glued_to_a_caa_citation_is_compared_with_the_official_text() {
        let corpus = FakeCorpus::new();
        for _ in 0..2 {
            corpus.push_find_by_number(Ok(vec![caa_hit(MODERN_CAA_TITLE)]));
            corpus.push_get_decision(Ok(caa_decision(
                "CAA de MARSEILLE",
                CivilDate::new(2026, 10, 2).unwrap(),
            )));
        }
        let kept = verify(
            &corpus,
            PisteEnvironment::Production,
            "CAA Marseille, 2 octobre 2026, n° 25MA02308 : « Texte de la décision. »",
        )
        .await
        .unwrap();
        assert_eq!(kept.checks[0].status, CheckStatus::Verified);
        assert_eq!(kept.checks[0].quote, Some(QuoteCheck::Match));
        let altered = verify(
            &corpus,
            PisteEnvironment::Production,
            "CAA Marseille, 2 octobre 2026, n° 25MA02308 : « Un tout autre propos du juge. »",
        )
        .await
        .unwrap();
        assert_eq!(altered.checks[0].quote, Some(QuoteCheck::QuoteMismatch));
    }

    fn find_travail(num: &str) -> PortRequest {
        PortRequest::FindArticle(
            LegiTextId::parse(TRAVAIL).unwrap(),
            num.to_owned(),
            ArticleAt::Today(today()),
        )
    }

    /// L2-07 (verify_citations-9) : une plage est une seule citation, dont les deux bornes sont
    /// lues ; elle est `verified` avec la note qui dit que le milieu n'est pas lu, et l'extrait
    /// cité n'est pas comparé.
    #[tokio::test]
    async fn a_range_is_checked_at_both_ends_and_says_so() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Ok(article(1, Some("L. 1234-9"), None, "Premier.")));
        corpus.push_find_article(Ok(article(2, Some("L. 1234-11"), None, "Dernier.")));
        let text = "les articles L. 1234-9 à L. 1234-11 du code du travail";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        assert_eq!(verification.found, 1);
        assert_eq!(verification.checks.len(), 1);
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(note_text(check), "Only the first and last articles of the range were checked.");
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), "LEGIARTI000000000001");
        assert_eq!(check.quote, None);
        assert_eq!(
            corpus.seen_requests(),
            vec![PortRequest::ListCodes, find_travail("L1234-9"), find_travail("L1234-11")]
        );
    }

    /// Une dernière borne inventée n'est plus verified : `ambiguous`, jamais `not_found`.
    #[tokio::test]
    async fn a_range_ending_at_a_missing_article_is_ambiguous_not_not_found() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Ok(article(1, Some("L. 1234-9"), None, "Premier.")));
        corpus.push_find_article(Err(not_found()));
        let text = "les articles L. 1234-9 à L. 9999-99 du code du travail";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Ambiguous);
        assert!(check.resolved.is_none());
        assert_eq!(
            note_text(check),
            "The first article of the range exists, but its last, article L9999-99, was not found; check the number or the date."
        );
    }

    /// Une première borne absente : un seul appel, l'issue d'un article seul (`not_found`).
    #[tokio::test]
    async fn a_range_starting_at_a_missing_article_is_not_found_after_one_call() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Err(not_found()));
        let text = "les articles L. 9998-1 à L. 9999-99 du code du travail";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        assert_eq!(verification.checks[0].status, CheckStatus::NotFound);
        assert_eq!(corpus.calls_of("find_article"), 1);
    }

    /// Jumeau : « 1240 et 1241 » reste une liste, une citation et un appel par numéro, chacune
    /// verified de confiance haute (sans la note des plages).
    #[tokio::test]
    async fn a_list_of_two_articles_is_not_a_range() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Ok(article(1, Some("1240"), None, "Un.")));
        corpus.push_find_article(Ok(article(2, Some("1241"), None, "Deux.")));
        let text = "les articles 1240 et 1241 du code civil";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        assert_eq!(statuses(&verification), vec![CheckStatus::Verified, CheckStatus::Verified]);
        assert_eq!(corpus.calls_of("find_article"), 2);
        assert!(verification.checks.iter().all(|c| !note_text(c).contains("range")));
    }

    const TWO_ARTICLES: &str = "article 9 du code civil. Voir aussi l'article 10 du code civil.";

    #[tokio::test]
    async fn upstream_error_on_one_of_two_leaves_the_other_verified() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Ok(article(1, Some("9"), None, "Texte.")));
        corpus.push_find_article(Err(upstream()));
        let verification =
            verify(&corpus, PisteEnvironment::Production, TWO_ARTICLES).await.unwrap();
        assert_eq!(statuses(&verification), vec![CheckStatus::Verified, CheckStatus::Unresolvable]);
        assert_eq!(note_text(&verification.checks[1]), "Not checked: upstream error.");
    }

    #[tokio::test]
    async fn upstream_error_on_every_citation_fails_the_call() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Err(upstream()));
        corpus.push_find_article(Err(upstream()));
        let error = verify(&corpus, PisteEnvironment::Production, TWO_ARTICLES).await.unwrap_err();
        assert_eq!(error, upstream());
    }

    #[tokio::test]
    async fn a_failing_code_list_fails_a_call_made_only_of_code_articles() {
        let corpus = FakeCorpus::new();
        corpus.push_list_codes(Err(upstream()));
        let error = verify(&corpus, PisteEnvironment::Production, TWO_ARTICLES).await.unwrap_err();
        assert_eq!(error, upstream());
        assert_eq!(corpus.calls_of("find_article"), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn stops_at_80_percent_of_deadline_with_note() {
        // Budget : 80 % de 10 s = 8 s. Chaque appel dure 3 s : la liste des codes arrive à 3 s, les
        // quatre premiers articles à 6 s ; les quatre suivants dépasseraient 8 s et sont
        // interrompus ; les quatre derniers ne sont jamais lancés.
        let corpus = FakeCorpus::new().with_delay(Duration::from_secs(3));
        codes(&corpus);
        for n in 1..=12 {
            corpus.push_find_article(Ok(article(n, None, None, "Texte.")));
        }
        let text =
            (1..=12).map(|n| format!("article {n} du code civil")).collect::<Vec<_>>().join(" ; ");
        let run = Run { remaining: Duration::from_secs(10), ..run(PisteEnvironment::Production) };
        let verification = verify_text(
            &corpus,
            &crate::ports::NoDoctrine,
            &crate::ports::NoEuropeanLaw,
            run,
            &text,
        )
        .await
        .unwrap();
        assert_eq!(verification.checks.len(), 12);
        let verified = verification.checks.iter().filter(|c| c.status == CheckStatus::Verified);
        assert_eq!(verified.count(), 4);
        let late: Vec<&CitationCheck> =
            verification.checks.iter().filter(|c| c.status == CheckStatus::Unresolvable).collect();
        assert_eq!(late.len(), 8);
        assert!(late.iter().all(|check| note_text(check) == "Not checked: time budget."));
        assert_eq!(corpus.calls_of("find_article"), 8);
    }

    #[tokio::test]
    async fn duplicates_share_one_resolution_and_the_code_list_is_read_once() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        for (n, num) in [(1, "L122-4"), (2, "L122-14"), (3, "L122-14-3")] {
            corpus.push_find_article(Ok(article(n, Some(num), None, "Texte.")));
        }
        let text = "Vu les articles L. 122-4, L. 122-14 et L. 122-14-3 du Code du travail ; voir \
                    encore l'article L. 122-4 du Code du travail.";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        assert_eq!(verification.found, 4);
        assert_eq!(verification.checks.len(), 4);
        assert!(verification.checks.iter().all(|check| check.status == CheckStatus::Verified));
        assert_eq!(corpus.calls_of("list_codes"), 1);
        assert_eq!(corpus.calls_of("find_article"), 3);
        assert_eq!(verification.checks[0].resolved, verification.checks[3].resolved);
    }

    #[tokio::test(start_paused = true)]
    async fn concurrency_is_buffer_unordered_4() {
        let corpus = FakeCorpus::new().with_delay(Duration::from_secs(1));
        codes(&corpus);
        for n in 1..=50 {
            corpus.push_find_article(Ok(article(n, None, None, "Texte.")));
        }
        let text =
            (1..=50).map(|n| format!("article {n} du code civil")).collect::<Vec<_>>().join(" ; ");
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        assert_eq!(verification.checks.len(), 50);
        assert!(verification.checks.iter().all(|check| check.status == CheckStatus::Verified));
        assert_eq!(corpus.max_concurrency(), 4);
        assert_eq!(corpus.calls_of("find_article"), 50);
    }

    #[tokio::test]
    async fn only_the_first_max_citations_are_checked() {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Ok(article(1, None, None, "Texte.")));
        let run = Run { max_citations: 1, ..run(PisteEnvironment::Production) };
        let verification = verify_text(
            &corpus,
            &crate::ports::NoDoctrine,
            &crate::ports::NoEuropeanLaw,
            run,
            TWO_ARTICLES,
        )
        .await
        .unwrap();
        assert_eq!((verification.found, verification.checks.len()), (2, 1));
        assert_eq!(corpus.calls_of("find_article"), 1);
    }

    /// L2-17 (verify_citations-8) : un passage entre guillemets que ne jouxte aucune citation est
    /// signalé ; un passage collé à une citation (même laissée de côté par `max_citations`), ou qui
    /// en contient une, ne l'est pas ; une citation sans guillemets non plus.
    #[tokio::test]
    async fn an_unattached_quote_is_reported_and_an_attached_or_enclosing_one_is_not() {
        let quote = "« Chacun a droit au respect de sa vie privée »";
        let cases = [
            (format!("L'article 1 du code civil énonce : {quote}"), true),
            (format!("L'article 1 du code civil précise que {quote}"), true),
            (format!("L'article 1 du code civil : {quote}"), false),
            (format!("{quote} article 1 du code civil"), false),
            (format!("L'article 1 du code civil : {quote} ; il précise que {quote}"), true),
            ("« voir l'article 1 du code civil et la suite de la phrase »".to_owned(), false),
            ("L'article 1 du code civil, dit « oui », s'applique.".to_owned(), false),
            ("L'article 1 du code civil s'applique.".to_owned(), false),
        ];
        for (text, expected) in cases {
            let corpus = FakeCorpus::new();
            codes(&corpus);
            corpus.push_find_article(Ok(article(1, None, None, "Texte.")));
            let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
            assert_eq!(verification.unattached_quote, expected, "{text}");
        }
        // La citation qui jouxte l'extrait est au-delà de `max_citations` : il est tout de même
        // rattaché.
        let corpus = FakeCorpus::new();
        codes(&corpus);
        corpus.push_find_article(Ok(article(1, None, None, "Texte.")));
        let text = format!("article 1 du code civil ; article 2 du code civil : {quote}");
        let run = Run { max_citations: 1, ..run(PisteEnvironment::Production) };
        let verification = verify_text(
            &corpus,
            &crate::ports::NoDoctrine,
            &crate::ports::NoEuropeanLaw,
            run,
            &text,
        )
        .await
        .unwrap();
        assert_eq!((verification.found, verification.checks.len()), (2, 1));
        assert!(!verification.unattached_quote);
    }

    /// L2-12 et L2-17 ensemble : l'écart d'extrait, puis la version remplacée, puis la subdivision ;
    /// une seule note, de 200 caractères au plus.
    #[tokio::test]
    async fn the_quote_gap_then_the_replaced_version_in_one_note_and_the_subdivision_that_does_not_fit_is_left_out()
     {
        let corpus = FakeCorpus::new();
        codes(&corpus);
        let mut replaced =
            article(1, Some("9"), CivilDate::new(2010, 5, 1), "Chacun a droit au respect.");
        replaced.etat = Some(LegalStatus::ModifieMortNe);
        replaced.date_fin = CivilDate::new(2011, 6, 12);
        corpus.push_find_article(Ok(replaced));
        let text = "article 9, alinéa 2 du code civil, en vigueur au 1er juin 2011 : \
                    « Tout fait quelconque de l'homme, qui cause à autrui un dommage »";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(check.quote, Some(QuoteCheck::QuoteMismatch));
        // Trois notes de 43, 112 et 51 caractères : la troisième ne tient pas en entier (208), elle
        // est omise plutôt que coupée au milieu d'une phrase.
        assert_eq!(
            note_text(check),
            "Quoted text not found in the official text. Version in force on 2011-06-01 \
             (etat=MODIFIE_MORT_NE, ended 2011-06-12); omit the date to read the current text."
        );
    }

    #[tokio::test]
    async fn a_text_without_citation_makes_no_call() {
        let corpus = FakeCorpus::new();
        let verification =
            verify(&corpus, PisteEnvironment::Production, "Bonjour tout le monde.").await.unwrap();
        assert_eq!((verification.found, verification.checks.len()), (0, 0));
        assert_eq!(corpus.calls(), 0);
    }

    /// U11 : décision du Conseil d'État à numéros joints, sans autre champ que ceux que le
    /// résolveur lit (identifiant et date).
    fn joined_record(id: &str, date: (u16, u8, u8)) -> Decision {
        Decision {
            decision_id: DecisionId::parse(id).unwrap(),
            ecli: None,
            num: None,
            juridiction: None,
            formation: None,
            solution: None,
            numero_affaire: vec![],
            date_texte: CivilDate::new(date.0, date.1, date.2),
            nature: None,
            title: None,
            text: LongText::from_plain("Texte de la décision.").unwrap(),
            official_summary: OfficialSummary::default(),
            cited_case_law: None,
            applied_texts: vec![],
        }
    }

    fn titled_hit(id: &str, title: &str) -> SearchHit {
        let mut found = hit(Fond::Cetat, id);
        found.title = Some(title.to_owned());
        found
    }

    fn cetat_page(hits: Vec<SearchHit>) -> lf_domain::entity::SearchPage {
        lf_domain::entity::SearchPage::new(
            Fond::Cetat,
            "194658",
            None,
            None,
            hits,
            0,
            lf_domain::fond::PaginationMode::Defaut,
        )
    }

    /// U11 (verify_citations-2) : Rouquette et Sarran, cités par un seul de leurs numéros, sont
    /// `verified` par le repli plein texte ; la citation en double n'est résolue qu'une fois.
    #[tokio::test]
    async fn a_joined_ce_decision_is_verified() {
        let rouquette = "CETATEXT000008000361";
        let sarran = "CETATEXT000008008495";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_search(Ok(cetat_page(vec![titled_hit(
            rouquette,
            "Conseil d'Etat, Assemblée, du 5 mars 1999, 194658 196116, publié au recueil Lebon",
        )])));
        corpus.push_get_decision(Ok(joined_record(rouquette, (1999, 3, 5))));
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_search(Ok(cetat_page(vec![titled_hit(
            sarran,
            "Conseil d'Etat, Assemblée, du 30 octobre 1998, 200286 200287, publié au recueil Lebon",
        )])));
        corpus.push_get_decision(Ok(joined_record(sarran, (1998, 10, 30))));
        let text = "CE, Ass., 5 mars 1999, Rouquette, n° 194658 ; CE, Ass., 30 octobre 1998, \
                    Sarran, n° 200287 ; CE, Ass., 5 mars 1999, Rouquette, n° 194658";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        let ids: Vec<(&CheckStatus, Option<&str>)> = verification
            .checks
            .iter()
            .map(|check| (&check.status, check.resolved.as_ref().map(|r| r.id.as_str())))
            .collect();
        assert_eq!(
            ids,
            [
                (&CheckStatus::Verified, Some(rouquette)),
                (&CheckStatus::Verified, Some(sarran)),
                (&CheckStatus::Verified, Some(rouquette)),
            ]
        );
        assert_eq!(corpus.calls_of("search"), 2);
        assert_eq!(corpus.unserved(), 0);
    }

    /// U11 : une citation qui nomme les deux numéros porte la note qu'un seul a servi.
    #[tokio::test]
    async fn a_joined_ce_citation_with_both_numbers_notes_that_one_was_checked() {
        let rouquette = "CETATEXT000008000361";
        let corpus = FakeCorpus::new();
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_find_by_number(Ok(vec![]));
        corpus.push_search(Ok(cetat_page(vec![titled_hit(
            rouquette,
            "Conseil d'Etat, Assemblée, du 5 mars 1999, 194658 196116, publié au recueil Lebon",
        )])));
        corpus.push_get_decision(Ok(joined_record(rouquette, (1999, 3, 5))));
        let text = "CE, Ass., 5 mars 1999, Rouquette, nos 194658 et 196116";
        let verification = verify(&corpus, PisteEnvironment::Production, text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(note_text(check), "Only one of the case numbers was checked.");
    }

    /// U11, risque de coût : 40 citations du Conseil d'État introuvables coûtent chacune une
    /// recherche exacte puis la recherche de repli (80 appels, au lieu de 40).
    #[tokio::test]
    async fn forty_unfound_ce_citations_cost_two_searches_each() {
        let corpus = FakeCorpus::new();
        for _ in 0..40 {
            corpus.push_find_by_number(Ok(vec![]));
            corpus.push_search(Ok(cetat_page(vec![])));
        }
        let text = (0..40_u32)
            .map(|n| format!("CE, 5 mars 1999, n° {} ; ", 410_000 + n))
            .collect::<Vec<String>>()
            .concat();
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        assert_eq!(verification.checks.len(), 40);
        assert!(verification.checks.iter().all(|check| check.status == CheckStatus::Unresolvable));
        assert_eq!((corpus.calls_of("find_by_number"), corpus.calls_of("search")), (40, 40));
        assert_eq!(corpus.calls(), 80);
    }

    /// U11, risque de coût (pire cas) : une citation du Conseil d'État introuvable à trois numéros
    /// coûte trois recherches exactes puis une recherche de repli (N + 1 appels, 4 au lieu de 1
    /// en 1.1.0).
    #[tokio::test]
    async fn unfound_ce_citations_with_three_numbers_cost_four_calls_each() {
        let corpus = FakeCorpus::new();
        for _ in 0..10 {
            for _ in 0..3 {
                corpus.push_find_by_number(Ok(vec![]));
            }
            corpus.push_search(Ok(cetat_page(vec![])));
        }
        let text = (0..10_u32)
            .map(|n| {
                let base = 410_000 + 10 * n;
                format!("CE, 5 mars 1999, nos {}, {} et {} ; ", base, base + 1, base + 2)
            })
            .collect::<Vec<String>>()
            .concat();
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        assert_eq!(verification.checks.len(), 10);
        assert!(verification.checks.iter().all(|check| check.status == CheckStatus::Unresolvable));
        assert_eq!((corpus.calls_of("find_by_number"), corpus.calls_of("search")), (30, 10));
        assert_eq!(corpus.calls(), 40);
    }

    /// U11, garde : 50 citations du Conseil d'État introuvables restent dans le budget de temps et
    /// sont toutes contrôlées (aucune sortie de délai), avec ou sans repli. Aucun compte d'appels.
    #[tokio::test(start_paused = true)]
    async fn fifty_unfound_ce_citations_stay_within_the_time_budget() {
        let corpus = FakeCorpus::new().with_delay(Duration::from_millis(100));
        for _ in 0..50 {
            corpus.push_find_by_number(Ok(vec![]));
            corpus.push_search(Ok(cetat_page(vec![])));
        }
        let text = (0..50_u32)
            .map(|n| format!("CE, 5 mars 1999, n° {} ; ", 410_000 + n))
            .collect::<Vec<String>>()
            .concat();
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        assert_eq!(verification.checks.len(), 50);
        assert_eq!(verification.found, 50);
        assert!(verification.checks.iter().all(|check| check.status == CheckStatus::Unresolvable));
        assert!(verification.checks.iter().all(|check| note_text(check).contains("CETAT")));
    }

    // ----------------------------------------------------------------------------------------
    // U10 : article d'une loi dont le sommaire, et non `find_article`, prouve l'existence
    // ----------------------------------------------------------------------------------------

    const LAW: &str = "LEGITEXT000033202746";
    const LAW_REF: &str = "de la loi n° 2016-1321 du 7 octobre 2016";

    fn law_hit() -> SearchHit {
        let mut law = hit(Fond::Loda, LAW);
        law.nature = Some("LOI".to_owned());
        law.date = CivilDate::new(2016, 10, 9);
        law.title =
            Some("LOI n° 2016-1321 du 7 octobre 2016 pour une République numérique (1)".into());
        law
    }

    /// Sommaire à plat de la loi : `(rang, numéro, état brut)`.
    fn law_act(entries: &[(u32, &str, Option<&str>)]) -> Act {
        let articles = entries
            .iter()
            .map(|(n, num, etat)| ArticleDraft {
                id: Some(format!("LEGIARTI{n:012}")),
                num: Some((*num).to_owned()),
                etat: etat.map(str::to_owned),
                ..ArticleDraft::default()
            })
            .collect();
        let toc = Toc::build(TocDraft { sections: vec![], articles }).unwrap();
        Act {
            text_id: LegiTextId::parse(LAW).unwrap(),
            body: TextBody { toc, ..TextBody::default() },
        }
    }

    /// Article modificatif : ni état ni date.
    fn amending_article(n: u32) -> ArticleText {
        ArticleText {
            etat: None,
            ..article(n, None, None, "A modifié les dispositions suivantes : LOI n° 78-17.")
        }
    }

    /// Corpus d'une loi trouvée où chaque article manque à `find_article`.
    fn law_corpus(citations: u32, act: Act) -> FakeCorpus {
        law_corpus_on(FakeCorpus::new(), citations, act)
    }

    fn law_corpus_on(corpus: FakeCorpus, citations: u32, act: Act) -> FakeCorpus {
        for _ in 0..citations {
            corpus.push_find_by_number(Ok(vec![law_hit()]));
            corpus.push_find_article(Err(not_found()));
        }
        corpus.push_get_act(Ok(act));
        corpus
    }

    #[tokio::test]
    async fn an_amending_article_of_a_law_is_verified_not_not_found() {
        let text = format!("article 1 {LAW_REF}");
        let corpus = law_corpus(1, law_act(&[(1, "1", None), (2, "2", None)]));
        corpus.push_get_article(Ok(amending_article(1)));
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(check.resolved.as_ref().unwrap().id.as_str(), "LEGIARTI000000000001");
        assert!(note_text(check).starts_with("No version in force on 2026-10-29: art. 1 of LOI"));
        assert_eq!(check.quote, None);

        // Un extrait collé à la citation est comparé au texte réellement lu.
        let quoted = format!("{text} : « A modifié les dispositions suivantes »");
        let corpus = law_corpus(1, law_act(&[(1, "1", None)]));
        corpus.push_get_article(Ok(amending_article(1)));
        let verification = verify(&corpus, PisteEnvironment::Production, &quoted).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(check.quote, Some(QuoteCheck::Match));
    }

    #[tokio::test]
    async fn an_amending_article_with_a_mismatched_quote_keeps_its_main_note() {
        let text = format!("article 1 {LAW_REF} : « Les articles 12 et 13 sont abrogés »");
        let corpus = law_corpus(1, law_act(&[(1, "1", None)]));
        corpus.push_get_article(Ok(amending_article(1)));
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::Verified);
        assert_eq!(check.quote, Some(QuoteCheck::QuoteMismatch));
        let note = note_text(check);
        assert!(
            note.starts_with("Quoted text not found in the official text. No version in force"),
            "{note}"
        );
        assert!(note.ends_with("read it with fr_get_text."), "{note}");
        assert!(note.chars().count() <= 200, "{note}");
    }

    /// Garde : un article abrogé cité tel quel, avec son texte entre guillemets, n'est jamais
    /// `verified`.
    #[tokio::test]
    async fn a_repealed_article_quoted_verbatim_is_never_verified() {
        let text = format!("article 42 {LAW_REF} : « Texte de l'article abrogé »");
        let corpus = law_corpus(1, law_act(&[(42, "42", Some("ABROGE"))]));
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        let check = &verification.checks[0];
        assert_eq!(check.status, CheckStatus::NotFound);
        assert_eq!(check.quote, None);
        assert!(check.resolved.is_none());
    }

    #[tokio::test]
    async fn a_list_of_amending_articles_reads_the_toc_once() {
        let text = format!("articles 1 et 36 {LAW_REF}");
        let corpus = law_corpus(2, law_act(&[(1, "1", None), (36, "36", None)]));
        // Les deux lectures reçoivent la même réponse : l'ordre d'arrivée importe peu.
        corpus.push_get_article(Ok(ArticleText { num: None, ..amending_article(1) }));
        corpus.push_get_article(Ok(ArticleText { num: None, ..amending_article(1) }));
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        assert_eq!(verification.found, 2);
        assert_eq!(statuses(&verification), [CheckStatus::Verified, CheckStatus::Verified]);
        assert_eq!(corpus.calls_of("get_act"), 1);
    }

    #[tokio::test]
    async fn ten_citations_of_one_absent_text_article_read_the_toc_once() {
        let text =
            (50..60).map(|n| format!("article {n} {LAW_REF}")).collect::<Vec<_>>().join(" ; ");
        let corpus = law_corpus(10, law_act(&[(1, "1", None), (2, "2", None)]));
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        assert_eq!(verification.checks.len(), 10);
        assert!(verification.checks.iter().all(|check| check.status == CheckStatus::NotFound));
        assert!(
            verification
                .checks
                .iter()
                .all(|check| note_text(check).starts_with("LOI n° 2016-1321"))
        );
        assert_eq!(corpus.calls_of("get_act"), 1);
    }

    /// 50 citations d'articles absents d'une même loi restent dans le budget de temps : le
    /// sommaire n'est lu qu'une fois.
    #[tokio::test(start_paused = true)]
    async fn fifty_absent_text_articles_stay_within_the_time_budget() {
        let text =
            (50..100).map(|n| format!("article {n} {LAW_REF}")).collect::<Vec<_>>().join(" ; ");
        let delayed = FakeCorpus::new().with_delay(Duration::from_millis(100));
        let corpus = law_corpus_on(delayed, 50, law_act(&[(1, "1", None)]));
        let verification = verify(&corpus, PisteEnvironment::Production, &text).await.unwrap();
        assert_eq!(verification.checks.len(), 50);
        assert_eq!(verification.found, 50);
        assert!(verification.checks.iter().all(|check| check.status == CheckStatus::NotFound));
        assert_eq!(corpus.calls_of("get_act"), 1);
    }
}
