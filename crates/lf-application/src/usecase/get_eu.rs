//! Cas d'usage de `fr_get_eu` (jalon MEU, ADR-0043) : lecture d'un acte EUR-Lex, d'un arrêt
//! CJUE (CELLAR) ou d'une décision CEDH (HUDOC) avec divulgation progressive.

use lf_domain::{
    eu::{EuDoc, EuDocId, EuLanguage},
    text::DispositifRule,
};

use super::search::join_notes;
use crate::{
    budget::{Reading, ReadingRequest, read},
    error::AppError,
    failure::eu_law_failure,
    input::GetEuInput,
    messages,
    output::get_eu::GetEuOutput,
    ports::{EuLawError, EuropeanLaw},
    tools::ToolName,
};

const TOOL: ToolName = ToolName::FR_GET_EU;

/// Détail de journal d'un document renvoyé sous un autre identifiant que celui demandé.
const MISMATCHED_ID: &str = "upstream returned a document whose id does not match the requested id";

/// Note d'un document sans texte exploitable (renvoi vers `source_url`).
pub(crate) const NO_TEXT_NOTE: &str = "This European document has no extractable HTML/XHTML text \
     from the endpoint; read it at source_url.";

/// Lit un document européen par identifiant CELEX, ECLI ou HUDOC, dans `language` (`fr` par défaut).
pub(crate) struct GetEuUseCase<'a, E: EuropeanLaw> {
    eu_law: &'a E,
}

impl<'a, E: EuropeanLaw> GetEuUseCase<'a, E> {
    /// Cas d'usage qui lit `eu_law`.
    pub(crate) fn new(eu_law: &'a E) -> Self {
        Self { eu_law }
    }

    /// Valide les arguments, charge le document et applique la lecture progressive.
    ///
    /// # Errors
    ///
    /// - `invalid_arg` si `id` est absent/invalide, `language` invalide, un paramètre de lecture
    ///   refusé, ou `offset` au-delà de la fin ;
    /// - `not_found`, `config_error`, `rate_limited`, `upstream_error` traduits par
    ///   [`eu_law_failure`].
    pub(crate) async fn execute(&self, input: GetEuInput) -> Result<GetEuOutput, AppError> {
        let raw_id = input.id.ok_or_else(|| messages::required(messages::id_field(TOOL)))?;
        let id = EuDocId::parse(&raw_id).map_err(|error| messages::domain(TOOL, &error))?;
        let language = match input.language.as_deref() {
            Some(raw) => EuLanguage::parse(raw).map_err(|error| messages::domain(TOOL, &error))?,
            None => EuLanguage::default(),
        };
        let request = ReadingRequest::parse(&input.reading)?;
        let mut doc = self
            .eu_law
            .get(&id, language)
            .await
            .map_err(|error| eu_law_failure(TOOL, Some(&id), &error))?;
        if !matches_requested(&id, &doc) {
            let error = EuLawError::Decode { detail: MISMATCHED_ID.to_owned() };
            return Err(eu_law_failure(TOOL, Some(&id), &error));
        }
        let text = std::mem::take(&mut doc.text);
        let mut reading = if text.is_empty() {
            without_text()
        } else {
            read(&text, None, DispositifRule::None, &request)?
        };
        if let Some(requested) = doc.fallback_from {
            let fallback_note = match (&id, &doc.ecli) {
                (EuDocId::Hudoc(_), Some(ecli)) => format!(
                    "Requested language '{}' is unavailable for this HUDOC itemid; served in '{}'. Query by ECLI ({ecli}) to fetch the other language edition if published.",
                    requested.as_str(),
                    doc.language.as_str()
                ),
                _ => format!(
                    "Requested language '{}' is unavailable for this document; served in '{}'.",
                    requested.as_str(),
                    doc.language.as_str()
                ),
            };
            reading.note = join_notes([Some(fallback_note), reading.note.take()]);
        }
        Ok(GetEuOutput { doc, reading })
    }
}

/// Vérifie que le document renvoyé par l'adapter correspond bien à l'identifiant demandé.
fn matches_requested(requested: &EuDocId, doc: &EuDoc) -> bool {
    if &doc.id == requested {
        return true;
    }
    match requested {
        EuDocId::Celex(celex) => doc.celex.as_ref() == Some(celex),
        EuDocId::Ecli(ecli) => doc.ecli.as_ref() == Some(ecli),
        EuDocId::Hudoc(_) => false,
    }
}

/// Lecture d'un document sans texte exploitable.
fn without_text() -> Reading {
    Reading {
        summary: None,
        text: None,
        text_length: 0,
        next_offset: None,
        passages: None,
        note: Some(NO_TEXT_NOTE.to_owned()),
        summary_truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use lf_domain::eu::EuDoc;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        audited::AuditMetric,
        error::ErrorCode,
        input::ReadingInput,
        ports::EuLawError,
        testing::{EuLawRequest, FakeEuropeanLaw, fixtures::eu},
    };

    fn input(id: &str) -> GetEuInput {
        GetEuInput { id: Some(id.to_owned()), ..GetEuInput::default() }
    }

    async fn run(
        input: GetEuInput,
        response: Result<EuDoc, EuLawError>,
    ) -> (Result<GetEuOutput, AppError>, FakeEuropeanLaw) {
        let eu_law = FakeEuropeanLaw::new();
        eu_law.push_get(response);
        let result = GetEuUseCase::new(&eu_law).execute(input).await;
        (result, eu_law)
    }

    #[tokio::test]
    async fn reads_document_clears_raw_text_and_supports_reading_modes() {
        let body = "Article 1 : Le présent règlement établit des règles relatives à la protection.";
        let (result, eu_law) = run(input("32016R0679"), Ok(eu::doc(body))).await;
        let out = result.unwrap();
        assert!(out.doc.text.is_empty());
        assert_eq!(out.reading.text.as_deref(), Some(body));
        assert_eq!(out.output_count_or_size(), u64::try_from(body.chars().count()).unwrap());
        assert_eq!(
            eu_law.seen_requests(),
            vec![EuLawRequest::Get { id: eu::celex_id(), language: EuLanguage::Fr }]
        );

        // Langue EN + focus (résolution par ECLI sur document correspondant).
        let ecli = lf_domain::eu::EuEcli::parse("ECLI:EU:C:2020:559").unwrap();
        let cjue_doc = EuDoc { ecli: Some(ecli.clone()), ..eu::doc(body) };
        let focused = GetEuInput {
            id: Some("ECLI:EU:C:2020:559".to_owned()),
            language: Some("en".to_owned()),
            reading: ReadingInput { focus: Some("protection".to_owned()), ..Default::default() },
        };
        let (result, eu_law) = run(focused, Ok(cjue_doc)).await;
        let out = result.unwrap();
        assert!(out.reading.passages.is_some());
        assert_eq!(
            eu_law.seen_requests(),
            vec![EuLawRequest::Get { id: EuDocId::Ecli(ecli), language: EuLanguage::En }]
        );

        // Résolution par CELEX lorsque `doc.id` est un ECLI mais `doc.celex` correspond.
        let celex_via_ecli = EuDoc {
            id: EuDocId::parse("ECLI:EU:C:2020:559").unwrap(),
            celex: Some(lf_domain::eu::CelexId::parse("32016R0679").unwrap()),
            ..eu::doc(body)
        };
        let (result, _) = run(input("32016R0679"), Ok(celex_via_ecli)).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn fallback_language_and_empty_text_add_explicit_notes() {
        let hudoc_id = EuDocId::parse("HUDOC:001-145240").unwrap();
        let echr_ecli = lf_domain::eu::EuEcli::parse("ECLI:CE:ECHR:2014:0701JUD004383511").unwrap();
        let fallback_hudoc_with_ecli = EuDoc {
            id: hudoc_id.clone(),
            ecli: Some(echr_ecli.clone()),
            language: EuLanguage::En,
            fallback_from: Some(EuLanguage::Fr),
            ..eu::doc("Judgment text in English.")
        };
        let (result, _) = run(input("HUDOC:001-145240"), Ok(fallback_hudoc_with_ecli)).await;
        let out = result.unwrap();
        assert_eq!(
            out.reading.note.as_deref(),
            Some(
                "Requested language 'fr' is unavailable for this HUDOC itemid; served in 'en'. \
                 Query by ECLI (ECLI:CE:ECHR:2014:0701JUD004383511) to fetch the other language \
                 edition if published."
            )
        );

        let fallback_by_ecli = EuDoc {
            id: hudoc_id,
            ecli: Some(echr_ecli),
            language: EuLanguage::En,
            fallback_from: Some(EuLanguage::Fr),
            ..eu::doc("Judgment text in English.")
        };
        let (result, _) =
            run(input("ECLI:CE:ECHR:2014:0701JUD004383511"), Ok(fallback_by_ecli)).await;
        let out = result.unwrap();
        assert_eq!(
            out.reading.note.as_deref(),
            Some("Requested language 'fr' is unavailable for this document; served in 'en'.")
        );

        let (result, _) = run(input("32016R0679"), Ok(eu::doc(""))).await;
        let out = result.unwrap();
        assert_eq!(out.reading.text_length, 0);
        assert_eq!(out.reading.note.as_deref(), Some(NO_TEXT_NOTE));
    }

    #[tokio::test]
    async fn mismatched_returned_id_fails_closed_as_upstream_decode() {
        for requested in ["HUDOC:001-145240", "ECLI:EU:C:2020:559", "32016R0680"] {
            let (result, _) = run(input(requested), Ok(eu::doc("Wrong doc"))).await;
            assert_eq!(
                result.unwrap_err(),
                AppError::Upstream {
                    message: "unexpected response from EU law sources; report it.".to_owned(),
                    cause: crate::error::UpstreamCause::Decode,
                }
            );
        }
    }

    #[tokio::test]
    async fn validates_arguments_and_maps_port_errors() {
        let (res, port) = run(GetEuInput::default(), Ok(eu::doc("x"))).await;
        assert_eq!((res.unwrap_err().code(), port.calls()), (Some(ErrorCode::InvalidArg), 0));

        let (res, port) = run(input("BAD_ID"), Ok(eu::doc("x"))).await;
        assert_eq!((res.unwrap_err().code(), port.calls()), (Some(ErrorCode::InvalidArg), 0));

        let bad_lang = GetEuInput { language: Some("es".to_owned()), ..input("32016R0679") };
        let (res, port) = run(bad_lang, Ok(eu::doc("x"))).await;
        assert_eq!((res.unwrap_err().code(), port.calls()), (Some(ErrorCode::InvalidArg), 0));

        let bad_read = GetEuInput {
            reading: ReadingInput { max_chars: Some(1), ..Default::default() },
            ..input("32016R0679")
        };
        let (res, port) = run(bad_read, Ok(eu::doc("x"))).await;
        assert_eq!((res.unwrap_err().code(), port.calls()), (Some(ErrorCode::InvalidArg), 0));

        let (res, _) = run(input("32016R0679"), Err(EuLawError::NotFound)).await;
        let err = res.unwrap_err();
        assert_eq!(err.code(), Some(ErrorCode::NotFound));
        assert!(err.message().contains("CELEX:32016R0679"));

        // offset au-delà de la fin du texte -> invalid_arg après lecture.
        let past_end = GetEuInput {
            reading: ReadingInput { offset: Some(500), ..Default::default() },
            ..input("32016R0679")
        };
        let (res, port) = run(past_end, Ok(eu::doc("Court."))).await;
        assert_eq!((res.unwrap_err().code(), port.calls()), (Some(ErrorCode::InvalidArg), 1));
    }
}
