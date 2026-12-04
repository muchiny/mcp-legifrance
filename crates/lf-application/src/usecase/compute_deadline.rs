//! Cas d'usage de `fr_compute_deadline` (ADR-0040, jalon MT) : calcul hors ligne d'un délai légal
//! français (`ComputeDeadlineUseCase`).
//!
//! Zéro appel réseau ni port de corpus : valide les entrées, délègue le calcul pur au domaine
//! (`lf_domain::deadline::compute_deadline`), et calcule `days_remaining_from_today` depuis
//! l'horloge du serveur (`Clock::today_paris()`, ADR-0011).

use lf_domain::{
    date::CivilDate,
    deadline::{
        DeadlineMode, DeadlineSpec, DeadlineUnit, Territory, amount_bounds, compute_deadline,
    },
};

use crate::{
    error::AppError, input::ComputeDeadlineInput, messages,
    output::compute_deadline::ComputeDeadlineOutput, ports::Clock, tools::ToolName,
};

const TOOL: ToolName = ToolName::FR_COMPUTE_DEADLINE;

/// Calcule l'échéance d'un délai légal français sans appel réseau.
pub(crate) struct ComputeDeadlineUseCase<'a, K: Clock> {
    clock: &'a K,
}

impl<'a, K: Clock> ComputeDeadlineUseCase<'a, K> {
    /// Cas d'usage qui lit la date courante à Paris sur `clock`.
    pub(crate) fn new(clock: &'a K) -> Self {
        Self { clock }
    }

    /// Valide les arguments, exécute le moteur pur du domaine et calcule l'écart en jours par
    /// rapport à aujourd'hui (Europe/Paris).
    ///
    /// # Errors
    ///
    /// `AppError::InvalidArgument` pour tout paramètre manquant, mal formé, hors bornes ou
    /// incompatible avec le mode demandé.
    pub(crate) fn execute(
        &self,
        input: &ComputeDeadlineInput,
    ) -> Result<ComputeDeadlineOutput, AppError> {
        let raw_start =
            input.start_date.as_deref().ok_or_else(|| messages::required("start_date"))?;
        let start_date = CivilDate::parse_strict(raw_start)
            .map_err(|error| messages::domain_arg(TOOL, Some("start_date"), &error))?;
        let raw_amount = input.amount.ok_or_else(|| messages::required("amount"))?;
        let raw_unit = input.unit.as_deref().ok_or_else(|| messages::required("unit"))?;
        let unit = parse_unit(raw_unit)?;
        let raw_mode = input.mode.as_deref().ok_or_else(|| messages::required("mode"))?;
        let mode = parse_mode(raw_mode)?;
        let territory = parse_territory(input.territory.as_deref())?;

        let (min, max) =
            amount_bounds(mode, unit).map_err(|error| messages::domain(TOOL, &error))?;
        if !(i64::from(min)..=i64::from(max)).contains(&raw_amount) {
            return Err(messages::out_of_range(
                "amount",
                raw_amount,
                i64::from(min),
                i64::from(max),
            ));
        }
        let amount = u32::try_from(raw_amount).unwrap_or(0);
        let spec = DeadlineSpec {
            start_date,
            amount,
            unit,
            mode,
            territory,
            extend_if_non_working: input.extend_if_non_working,
        };
        let result = compute_deadline(&spec).map_err(|error| messages::domain(TOOL, &error))?;
        let days_remaining_from_today = result.expiry_date.days_since(self.clock.today_paris());
        Ok(ComputeDeadlineOutput { result, days_remaining_from_today })
    }
}

fn parse_unit(raw: &str) -> Result<DeadlineUnit, AppError> {
    let trimmed = raw.trim();
    DeadlineUnit::ALL
        .into_iter()
        .find(|unit| unit.as_str().eq_ignore_ascii_case(trimmed))
        .ok_or_else(|| {
            let allowed = DeadlineUnit::ALL.map(DeadlineUnit::as_str);
            messages::not_one_of("unit", raw, &allowed)
        })
}

fn parse_mode(raw: &str) -> Result<DeadlineMode, AppError> {
    let trimmed = raw.trim();
    DeadlineMode::ALL
        .into_iter()
        .find(|mode| mode.as_str().eq_ignore_ascii_case(trimmed))
        .ok_or_else(|| {
            let allowed = DeadlineMode::ALL.map(DeadlineMode::as_str);
            messages::not_one_of("mode", raw, &allowed)
        })
}

fn parse_territory(raw: Option<&str>) -> Result<Territory, AppError> {
    let Some(raw) = raw else {
        return Ok(Territory::Metropole);
    };
    let trimmed = raw.trim();
    Territory::ALL
        .into_iter()
        .find(|territory| territory.as_str().eq_ignore_ascii_case(trimmed))
        .ok_or_else(|| {
            let allowed = Territory::ALL.map(Territory::as_str);
            messages::not_one_of("territory", raw, &allowed)
        })
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use lf_domain::deadline::ExtendedReason;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{error::ErrorCode, testing::FixedClock};

    fn clock_on(year: u16, month: u8, day: u8) -> FixedClock {
        FixedClock::new(DateTime::UNIX_EPOCH, CivilDate::new(year, month, day).unwrap())
    }

    fn base_input() -> ComputeDeadlineInput {
        ComputeDeadlineInput {
            start_date: Some("2026-06-01".to_owned()),
            amount: Some(10),
            unit: Some("days".to_owned()),
            mode: Some("civil".to_owned()),
            territory: None,
            extend_if_non_working: None,
        }
    }

    #[test]
    fn days_remaining_uses_paris_clock_for_future_dday_and_past() {
        // 2026-06-01 + 10 jours civils = 2026-06-11 (jeudi).
        let input = base_input();
        let future = ComputeDeadlineUseCase::new(&clock_on(2026, 6, 1)).execute(&input).unwrap();
        assert_eq!(future.result.expiry_date, CivilDate::new(2026, 6, 11).unwrap());
        assert_eq!(future.days_remaining_from_today, 10);

        let dday = ComputeDeadlineUseCase::new(&clock_on(2026, 6, 11)).execute(&input).unwrap();
        assert_eq!(dday.days_remaining_from_today, 0);

        let past = ComputeDeadlineUseCase::new(&clock_on(2026, 6, 15)).execute(&input).unwrap();
        assert_eq!(past.days_remaining_from_today, -4);
    }

    #[test]
    fn enums_are_case_insensitive_and_trimmed() {
        let input = ComputeDeadlineInput {
            start_date: Some("2027-03-16".to_owned()),
            amount: Some(10),
            unit: Some(" DAYS ".to_owned()),
            mode: Some(" Civil ".to_owned()),
            territory: Some(" ALSACE_MOSELLE ".to_owned()),
            extend_if_non_working: Some(true),
        };
        let out = ComputeDeadlineUseCase::new(&clock_on(2027, 3, 20)).execute(&input).unwrap();
        assert_eq!(out.result.raw_expiry_date, CivilDate::new(2027, 3, 26).unwrap());
        assert_eq!(out.result.expiry_date, CivilDate::new(2027, 3, 30).unwrap());
        assert_eq!(out.result.extended_reason, Some(ExtendedReason::WeekendAndHoliday));
        assert_eq!(out.days_remaining_from_today, 10);
    }

    #[test]
    fn missing_required_arguments_return_invalid_arg() {
        let clock = clock_on(2026, 6, 1);
        let uc = ComputeDeadlineUseCase::new(&clock);
        assert_eq!(
            uc.execute(&ComputeDeadlineInput::default()),
            Err(AppError::invalid_argument("start_date is required."))
        );
        let mut input = base_input();
        input.amount = None;
        assert_eq!(uc.execute(&input), Err(AppError::invalid_argument("amount is required.")));

        let mut input = base_input();
        input.unit = None;
        assert_eq!(uc.execute(&input), Err(AppError::invalid_argument("unit is required.")));

        let mut input = base_input();
        input.mode = None;
        assert_eq!(uc.execute(&input), Err(AppError::invalid_argument("mode is required.")));
    }

    #[test]
    fn invalid_values_and_domain_errors_map_to_invalid_arg() {
        let clock = clock_on(2026, 6, 1);
        let uc = ComputeDeadlineUseCase::new(&clock);

        // Mauvais format de date (espaces ou forme étrangère).
        for bad_date in ["07/10/2016", " 2026-06-01 "] {
            let mut input = base_input();
            input.start_date = Some(bad_date.to_owned());
            let err = uc.execute(&input).unwrap_err();
            assert_eq!(err.code(), Some(ErrorCode::InvalidArg));
            assert!(err.message().starts_with("start_date="), "{err}");
        }

        // Date hors 1900..=2199.
        let mut input = base_input();
        input.start_date = Some("1899-12-31".to_owned());
        assert_eq!(
            uc.execute(&input),
            Err(AppError::invalid_argument(
                "start_date is outside the supported calendar range (1900-01-01..2199-12-31)."
            ))
        );

        // Valeurs d'énumération inconnues.
        let mut bad_unit = base_input();
        bad_unit.unit = Some("weeks".to_owned());
        assert_eq!(
            uc.execute(&bad_unit),
            Err(AppError::invalid_argument(
                "unit='weeks' must be one of ['days', 'months', 'years']."
            ))
        );

        let mut bad_mode = base_input();
        bad_mode.mode = Some("penal".to_owned());
        assert_eq!(
            uc.execute(&bad_mode),
            Err(AppError::invalid_argument(
                "mode='penal' must be one of ['civil', 'administrative_clear', 'working_days_6', 'business_days_5', 'fiscal_year_end']."
            ))
        );

        let mut bad_territory = base_input();
        bad_territory.territory = Some("corse".to_owned());
        let err = uc.execute(&bad_territory).unwrap_err();
        assert_eq!(err.code(), Some(ErrorCode::InvalidArg));
        assert!(err.message().starts_with("territory='corse' must be one of ["), "{err}");

        // Combinaison (mode, unit) interdite (A4).
        let mut bad_combo = base_input();
        bad_combo.mode = Some("working_days_6".to_owned());
        bad_combo.unit = Some("months".to_owned());
        assert_eq!(
            uc.execute(&bad_combo),
            Err(AppError::invalid_argument(
                "unit='months' is not supported for mode='working_days_6' (expected days)."
            ))
        );

        // Quantités négatives ou hors bornes.
        let mut neg = base_input();
        neg.amount = Some(-1);
        assert_eq!(
            uc.execute(&neg),
            Err(AppError::invalid_argument("amount=-1 out of range (1..36500)."))
        );

        let mut huge = base_input();
        huge.amount = Some(i64::MAX);
        assert_eq!(
            uc.execute(&huge),
            Err(AppError::invalid_argument(format!(
                "amount={} out of range (1..36500).",
                i64::MAX
            )))
        );

        // `fiscal_year_end` refuse `extend_if_non_working = true` (A1).
        let mut bad_fiscal = ComputeDeadlineInput {
            start_date: Some("2026-09-15".to_owned()),
            amount: Some(2),
            unit: Some("years".to_owned()),
            mode: Some("fiscal_year_end".to_owned()),
            territory: None,
            extend_if_non_working: Some(true),
        };
        assert_eq!(
            uc.execute(&bad_fiscal),
            Err(AppError::invalid_argument(
                "extend_if_non_working=true is not supported for mode='fiscal_year_end' \
                 (year-end fiscal deadlines expire on 31 December; omit it or pass false)."
            ))
        );
        bad_fiscal.extend_if_non_working = None;
        let ok_fiscal = uc.execute(&bad_fiscal).unwrap();
        assert_eq!(ok_fiscal.result.expiry_date, CivilDate::new(2028, 12, 31).unwrap());
    }
}
