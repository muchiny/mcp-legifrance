//! Moteur calendaire pur de calcul des délais légaux français (ADR-0040, jalon MT).
//!
//! Zéro dépendance externe, zéro I/O, zéro durée légale codée en dur (`FR-002`) : l'appelant
//! fournit toujours la date de départ, la durée lue dans le texte officiel et le mode de
//! computation. Les cinq modes couvrent :
//!
//! - [`DeadlineMode::Civil`] : computation ordinaire (`CPC art. 640–642`, aussi applicable en
//!   jours à `C. consom. L. 221-19` et `CCH L. 271-1`) ;
//! - [`DeadlineMode::AdministrativeClear`] : délai franc administratif (`CJA art. R. 421-1`,
//!   `CE 14 mai 1980 n° 12040`, `CE 18 mars 1981 n° 15322`, `BOI-CTX-ADM-10-20-20 § 240`) ;
//! - [`DeadlineMode::WorkingDays6`] : jours ouvrables (`6 j/sem.` hors dimanches et fériés,
//!   report du samedi final selon `C. trav. art. R. 1231-1` quand `extend_if_non_working` vaut
//!   `true`, défaut) ;
//! - [`DeadlineMode::BusinessDays5`] : jours ouvrés (`lun.–ven.` hors fériés) ;
//! - [`DeadlineMode::FiscalYearEnd`] : fin d'année fiscale (`31 décembre` de `start_year + amount`,
//!   `LPF art. R* 196-1` à `R* 196-3` et `L. 169`, `BOI-CTX-PREA-10-20 §§ 40–50`).
//!
//! La fenêtre prise en charge est `1900..=2199` (algorithme de Pâques de Meeus/Jones/Butcher
//! vérifié sans divergence contre Oudin, Gauss et Knuth sur l'ensemble de la plage, V-269).

use std::fmt;

use crate::{
    date::{CivilDate, Weekday},
    error::DomainError,
};

/// Première année prise en charge par le moteur de délais.
pub const DEADLINE_MIN_YEAR: u16 = 1900;

/// Dernière année prise en charge par le moteur de délais.
pub const DEADLINE_MAX_YEAR: u16 = 2199;

/// Borne haute d'une durée en jours en mode calendaire (`civil`, `administrative_clear`).
pub const CALENDAR_MAX_DAYS: u32 = 36_500;

/// Borne haute d'une durée en mois en mode calendaire (`civil`, `administrative_clear`).
pub const CALENDAR_MAX_MONTHS: u32 = 1_200;

/// Borne haute d'une durée en années (`civil`, `administrative_clear`, `fiscal_year_end`).
pub const CALENDAR_MAX_YEARS: u32 = 100;

/// Borne haute d'une durée en jours ouvrables ou ouvrés (`working_days_6`, `business_days_5`).
pub const WORKING_MAX_DAYS: u32 = 3_650;

/// Mode de computation d'un délai légal français.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeadlineMode {
    /// Délai civil / calendaire (`CPC art. 640–642`).
    Civil,
    /// Délai franc administratif (`CJA art. R. 421-1`, jurisprudence du Conseil d'État).
    AdministrativeClear,
    /// Jours ouvrables (lundi au samedi, hors dimanches et jours fériés ; `C. trav. R. 1231-1`).
    WorkingDays6,
    /// Jours ouvrés (lundi au vendredi, hors week-ends et jours fériés).
    BusinessDays5,
    /// Fin d'année fiscale (`31 décembre` de `start_year + amount`, `LPF art. R* 196-1` / `L. 169`).
    FiscalYearEnd,
}

impl DeadlineMode {
    /// Tous les modes, dans l'ordre du schéma MCP.
    pub const ALL: [Self; 5] = [
        Self::Civil,
        Self::AdministrativeClear,
        Self::WorkingDays6,
        Self::BusinessDays5,
        Self::FiscalYearEnd,
    ];

    /// Nom sur le fil (`snake_case`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Civil => "civil",
            Self::AdministrativeClear => "administrative_clear",
            Self::WorkingDays6 => "working_days_6",
            Self::BusinessDays5 => "business_days_5",
            Self::FiscalYearEnd => "fiscal_year_end",
        }
    }

    /// Valeur par défaut de `extend_if_non_working` pour ce mode (arbitrages A1 et A3).
    pub const fn default_extend_if_non_working(self) -> bool {
        match self {
            Self::Civil | Self::AdministrativeClear | Self::WorkingDays6 => true,
            Self::BusinessDays5 | Self::FiscalYearEnd => false,
        }
    }

    /// Libellé des unités autorisées, utilisé dans les messages d'erreur `invalid_arg`.
    pub const fn allowed_units_label(self) -> &'static str {
        match self {
            Self::Civil | Self::AdministrativeClear => "days, months or years",
            Self::WorkingDays6 | Self::BusinessDays5 => "days",
            Self::FiscalYearEnd => "years",
        }
    }

    /// Base juridique de computation appliquée par le moteur (sans durée légale de fond).
    pub const fn rule_basis(self) -> &'static str {
        match self {
            Self::Civil => {
                "CPC art. 640-642 (calendar computation; also applies in days to C. consom. L. 221-19 and CCH L. 271-1)"
            }
            Self::AdministrativeClear => {
                "CJA art. R. 421-1 and Conseil d'État clear-deadline rule (CE 14 May 1980 no. 12040, 18 March 1981 no. 15322; CPC art. 642 extension)"
            }
            Self::WorkingDays6 => {
                "Working days (jours ouvrables, Mon-Sat excluding Sundays and public holidays; C. trav. art. R. 1231-1 Saturday extension when enabled)"
            }
            Self::BusinessDays5 => {
                "Business days (jours ouvrés, Mon-Fri excluding weekends and public holidays)"
            }
            Self::FiscalYearEnd => {
                "LPF art. R* 196-1 to R* 196-3 and L. 169 (31 December of start year + amount; BOI-CTX-PREA-10-20 paras. 40-50)"
            }
        }
    }
}

impl fmt::Display for DeadlineMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Unité de durée du délai.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeadlineUnit {
    /// Jours.
    Days,
    /// Mois.
    Months,
    /// Années.
    Years,
}

impl DeadlineUnit {
    /// Toutes les unités, dans l'ordre du schéma MCP.
    pub const ALL: [Self; 3] = [Self::Days, Self::Months, Self::Years];

    /// Nom sur le fil (`snake_case`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Days => "days",
            Self::Months => "months",
            Self::Years => "years",
        }
    }
}

impl fmt::Display for DeadlineUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Territoire déterminant la table des jours fériés légaux (`L. 3133-1`, `L. 3134-13`, `L. 3422-2`
/// du Code du travail ; décision Q59, arbitrage A2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Territory {
    /// France métropolitaine hors Alsace-Moselle (11 jours fériés nationaux).
    #[default]
    Metropole,
    /// Bas-Rhin (67), Haut-Rhin (68), Moselle (57) : + Vendredi saint et 26 décembre.
    AlsaceMoselle,
    /// Guadeloupe : + 27 mai (abolition de l'esclavage).
    Guadeloupe,
    /// Guyane : + 10 juin (abolition de l'esclavage).
    Guyane,
    /// Martinique : + 22 mai (abolition de l'esclavage).
    Martinique,
    /// Mayotte : + 27 avril (abolition de l'esclavage).
    Mayotte,
    /// La Réunion : + 20 décembre (abolition de l'esclavage).
    Reunion,
    /// Saint-Barthélemy : + 9 octobre (abolition de l'esclavage).
    SaintBarthelemy,
    /// Saint-Martin : + 27 mai selon la lettre de `L. 3422-2 3°` C. trav. (avertissement sur la
    /// pratique locale du 28 mai / `calendrier.api.gouv.fr`).
    SaintMartin,
}

impl Territory {
    /// Tous les territoires pris en charge, dans l'ordre du schéma MCP.
    pub const ALL: [Self; 9] = [
        Self::Metropole,
        Self::AlsaceMoselle,
        Self::Guadeloupe,
        Self::Guyane,
        Self::Martinique,
        Self::Mayotte,
        Self::Reunion,
        Self::SaintBarthelemy,
        Self::SaintMartin,
    ];

    /// Nom sur le fil (`snake_case`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Metropole => "metropole",
            Self::AlsaceMoselle => "alsace_moselle",
            Self::Guadeloupe => "guadeloupe",
            Self::Guyane => "guyane",
            Self::Martinique => "martinique",
            Self::Mayotte => "mayotte",
            Self::Reunion => "reunion",
            Self::SaintBarthelemy => "saint_barthelemy",
            Self::SaintMartin => "saint_martin",
        }
    }
}

impl fmt::Display for Territory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Jour férié français rencontré lors du calcul ou du report.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Holiday {
    /// Date civile du jour férié.
    pub date: CivilDate,
    /// Intitulé officiel (combiné avec `" / "` en cas de collision de dates, ex. 1er mai et Ascension).
    pub name: String,
}

/// Motif de prorogation lorsque `expiry_date > raw_expiry_date`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtendedReason {
    /// Terme brut un samedi ou un dimanche, sans jour férié rencontré pendant le report.
    Weekend,
    /// Terme brut un jour férié en semaine, prorogé sans franchir de week-end.
    Holiday,
    /// Report franchissant à la fois un week-end et au moins un jour férié.
    WeekendAndHoliday,
}

impl ExtendedReason {
    /// Nom sur le fil (`snake_case`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Weekend => "weekend",
            Self::Holiday => "holiday",
            Self::WeekendAndHoliday => "weekend_and_holiday",
        }
    }
}

/// Avertissement juridique contextuel dérivé du mode, du territoire ou du jour d'échéance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeadlineWarning {
    /// Condition communale du Vendredi saint en Alsace-Moselle (`L. 3134-13 2°`, `CE 6 mai 2009`).
    AlsaceMoselleGoodFriday,
    /// Écart Saint-Martin : 27 mai légal (`L. 3422-2 3°`) vs 28 mai en pratique locale / DINUM.
    SaintMartinMay27Vs28,
    /// 31 décembre un samedi en `fiscal_year_end` : aucune prorogation (`BOI-CTX-PREA-10-20 § 40`).
    FiscalYearEndSaturday,
    /// 31 décembre un dimanche en `fiscal_year_end` : tempérament au 2 janvier pour les seules
    /// réclamations du contribuable (`BOI-CTX-PREA-10-20 § 50`), jamais pour la reprise (`L. 169`).
    FiscalYearEndSunday,
    /// Rappel pour `working_days_6` sur les délais minimaux d'attente (`L. 1232-2`, `L. 1232-6`).
    WorkingDaysMinimumWait,
    /// Rappel pour `business_days_5` : modèle standard lundi–vendredi.
    BusinessDaysConvention,
}

/// Demande de calcul d'un délai légal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeadlineSpec {
    /// Date de départ (jour de l'acte, de la notification ou de l'événement).
    pub start_date: CivilDate,
    /// Quantité de durée à ajouter (lue dans le texte officiel).
    pub amount: u32,
    /// Unité de durée (`days`, `months`, `years`).
    pub unit: DeadlineUnit,
    /// Mode de computation.
    pub mode: DeadlineMode,
    /// Territoire des jours fériés.
    pub territory: Territory,
    /// Prorogation au premier jour ouvrable suivant ; `None` applique le défaut du mode.
    pub extend_if_non_working: Option<bool>,
}

/// Résultat pur du calcul d'un délai (sans `days_remaining_from_today`, ajouté par l'application
/// via le port `Clock`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadlineResult {
    /// Date d'expiration brute avant toute prorogation.
    pub raw_expiry_date: CivilDate,
    /// Date d'expiration retenue (égale à `raw_expiry_date` s'il n'y a pas eu prorogation).
    pub expiry_date: CivilDate,
    /// Motif de prorogation si `expiry_date > raw_expiry_date`.
    pub extended_reason: Option<ExtendedReason>,
    /// Jours fériés ayant influé sur le décompte ou le report (ordre chronologique, dédoublonnés).
    pub holidays_encountered: Vec<Holiday>,
    /// Base juridique de computation appliquée.
    pub rule_basis: &'static str,
    /// Avertissements contextuels à intégrer dans `deadline_note`.
    pub warnings: Vec<DeadlineWarning>,
}

/// Dimanche de Pâques (calendrier grégorien, algorithme de Meeus/Jones/Butcher) pour une année
/// de [`DEADLINE_MIN_YEAR`] à [`DEADLINE_MAX_YEAR`] (`1900..=2199`).
#[expect(
    clippy::arithmetic_side_effects,
    reason = "year ∈ 1900..=2199 : tous les intermédiaires sont positifs et tiennent largement dans u32"
)]
#[expect(
    clippy::many_single_char_names,
    reason = "notations canoniques de l'algorithme de Meeus/Jones/Butcher"
)]
pub fn easter_sunday(year: u16) -> Option<CivilDate> {
    if !(DEADLINE_MIN_YEAR..=DEADLINE_MAX_YEAR).contains(&year) {
        return None;
    }
    let y = u32::from(year);
    let a = y % 19;
    let b = y / 100;
    let c = y % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    let month = u8::try_from(n / 31).ok();
    let day = u8::try_from((n % 31) + 1).ok();
    month.zip(day).and_then(|(month, day)| CivilDate::new(year, month, day))
}

/// Jours fériés légaux d'une année (`1900..=2199`) pour un territoire donné, triés par date
/// croissante et dédoublonnés en cas de collision (ex. 1er mai et Ascension en 2008).
pub fn holidays_for_year(year: u16, territory: Territory) -> Option<Vec<Holiday>> {
    let easter = easter_sunday(year)?;
    let mut entries = vec![
        (CivilDate::new(year, 1, 1), "Jour de l'an"),
        (easter.checked_add_days(1), "Lundi de Pâques"),
        (CivilDate::new(year, 5, 1), "Fête du Travail"),
        (CivilDate::new(year, 5, 8), "Victoire 1945"),
        (easter.checked_add_days(39), "Ascension"),
        (easter.checked_add_days(50), "Lundi de Pentecôte"),
        (CivilDate::new(year, 7, 14), "Fête nationale"),
        (CivilDate::new(year, 8, 15), "Assomption"),
        (CivilDate::new(year, 11, 1), "Toussaint"),
        (CivilDate::new(year, 11, 11), "Armistice 1918"),
        (CivilDate::new(year, 12, 25), "Noël"),
    ];
    append_territory_holidays(&mut entries, year, easter, territory);

    let mut raw: Vec<Holiday> = entries
        .into_iter()
        .filter_map(|(date, name)| date.map(|date| Holiday { date, name: name.to_owned() }))
        .collect();
    raw.sort_by_key(|holiday| holiday.date);

    let mut merged: Vec<Holiday> = Vec::with_capacity(raw.len());
    for holiday in raw {
        if let Some(last) = merged.last_mut().filter(|prev| prev.date == holiday.date) {
            last.name.push_str(" / ");
            last.name.push_str(&holiday.name);
        } else {
            merged.push(holiday);
        }
    }
    Some(merged)
}

fn append_territory_holidays(
    entries: &mut Vec<(Option<CivilDate>, &'static str)>,
    year: u16,
    easter: CivilDate,
    territory: Territory,
) {
    match territory {
        Territory::Metropole => {}
        Territory::AlsaceMoselle => {
            entries.push((easter.checked_add_days(-2), "Vendredi saint"));
            entries.push((CivilDate::new(year, 12, 26), "Saint-Étienne"));
        }
        Territory::Mayotte => {
            entries.push((CivilDate::new(year, 4, 27), "Abolition de l'esclavage"));
        }
        Territory::Martinique => {
            entries.push((CivilDate::new(year, 5, 22), "Abolition de l'esclavage"));
        }
        Territory::Guadeloupe | Territory::SaintMartin => {
            entries.push((CivilDate::new(year, 5, 27), "Abolition de l'esclavage"));
        }
        Territory::Guyane => {
            entries.push((CivilDate::new(year, 6, 10), "Abolition de l'esclavage"));
        }
        Territory::SaintBarthelemy => {
            entries.push((CivilDate::new(year, 10, 9), "Abolition de l'esclavage"));
        }
        Territory::Reunion => {
            entries.push((CivilDate::new(year, 12, 20), "Abolition de l'esclavage"));
        }
    }
}

/// Cache annuel par appel pour éviter de recalculer la table des jours fériés à chaque jour.
struct HolidayLookup {
    territory: Territory,
    cached_year: u16,
    holidays: Vec<Holiday>,
}

impl HolidayLookup {
    fn for_territory(territory: Territory) -> Self {
        Self { territory, cached_year: 0, holidays: Vec::new() }
    }

    fn holiday_on(&mut self, date: CivilDate) -> Option<Holiday> {
        if self.cached_year != date.year() {
            self.holidays = holidays_for_year(date.year(), self.territory).unwrap_or_default();
            self.cached_year = date.year();
        }
        self.holidays
            .binary_search_by_key(&date, |holiday| holiday.date)
            .ok()
            .and_then(|idx| self.holidays.get(idx))
            .cloned()
    }
}

/// Calcule l'échéance d'un délai légal selon la spécification fournie.
///
/// # Errors
///
/// - [`DomainError::DeadlineOutOfRange`] si `start_date` ou la date calculée sort de `1900..=2199` ;
/// - [`DomainError::DeadlineUnitNotApplicable`] si le couple `(mode, unit)` est interdit (A4) ;
/// - [`DomainError::OutOfRange`] si `amount` sort des bornes du couple `(mode, unit)` ;
/// - [`DomainError::FiscalYearEndExtensionNotApplicable`] si `extend_if_non_working` vaut `true`
///   en mode `fiscal_year_end` (A1).
pub fn compute_deadline(spec: &DeadlineSpec) -> Result<DeadlineResult, DomainError> {
    let extend = validate_spec(spec)?;
    let (raw_expiry_date, expiry_date, extended_reason, holidays_encountered) = match spec.mode {
        DeadlineMode::Civil => compute_calendar(spec, false, extend)?,
        DeadlineMode::AdministrativeClear => compute_calendar(spec, true, extend)?,
        DeadlineMode::WorkingDays6 => compute_working_days(spec, false, extend)?,
        DeadlineMode::BusinessDays5 => compute_working_days(spec, true, false)?,
        DeadlineMode::FiscalYearEnd => compute_fiscal_year_end(spec)?,
    };
    let warnings = collect_warnings(spec, expiry_date);
    Ok(DeadlineResult {
        raw_expiry_date,
        expiry_date,
        extended_reason,
        holidays_encountered,
        rule_basis: spec.mode.rule_basis(),
        warnings,
    })
}

fn into_range(date: Option<CivilDate>, field: &'static str) -> Result<CivilDate, DomainError> {
    date.filter(|d| (DEADLINE_MIN_YEAR..=DEADLINE_MAX_YEAR).contains(&d.year())).ok_or(
        DomainError::DeadlineOutOfRange {
            field,
            min_year: DEADLINE_MIN_YEAR,
            max_year: DEADLINE_MAX_YEAR,
        },
    )
}

/// Bornes incluses `(min, max)` autorisées pour `amount` selon le couple `(mode, unit)`.
///
/// # Errors
///
/// [`DomainError::DeadlineUnitNotApplicable`] si le couple `(mode, unit)` est interdit (A4).
pub fn amount_bounds(mode: DeadlineMode, unit: DeadlineUnit) -> Result<(u32, u32), DomainError> {
    match (mode, unit) {
        (DeadlineMode::Civil | DeadlineMode::AdministrativeClear, DeadlineUnit::Days) => {
            Ok((1, CALENDAR_MAX_DAYS))
        }
        (DeadlineMode::Civil | DeadlineMode::AdministrativeClear, DeadlineUnit::Months) => {
            Ok((1, CALENDAR_MAX_MONTHS))
        }
        (DeadlineMode::Civil | DeadlineMode::AdministrativeClear, DeadlineUnit::Years) => {
            Ok((1, CALENDAR_MAX_YEARS))
        }
        (DeadlineMode::WorkingDays6 | DeadlineMode::BusinessDays5, DeadlineUnit::Days) => {
            Ok((1, WORKING_MAX_DAYS))
        }
        (DeadlineMode::FiscalYearEnd, DeadlineUnit::Years) => Ok((0, CALENDAR_MAX_YEARS)),
        _ => Err(DomainError::DeadlineUnitNotApplicable { mode, unit }),
    }
}

fn validate_spec(spec: &DeadlineSpec) -> Result<bool, DomainError> {
    let _ = into_range(Some(spec.start_date), "start_date")?;
    let (min_amount, max_amount) = amount_bounds(spec.mode, spec.unit)?;
    if !(min_amount..=max_amount).contains(&spec.amount) {
        return Err(DomainError::OutOfRange {
            field: "amount",
            value: i64::from(spec.amount),
            min: i64::from(min_amount),
            max: i64::from(max_amount),
        });
    }
    if spec.mode == DeadlineMode::FiscalYearEnd && spec.extend_if_non_working == Some(true) {
        return Err(DomainError::FiscalYearEndExtensionNotApplicable);
    }
    Ok(spec.extend_if_non_working.unwrap_or_else(|| spec.mode.default_extend_if_non_working()))
}

type ComputedDates = (CivilDate, CivilDate, Option<ExtendedReason>, Vec<Holiday>);

fn compute_calendar(
    spec: &DeadlineSpec,
    clear_day: bool,
    extend: bool,
) -> Result<ComputedDates, DomainError> {
    let base = match spec.unit {
        DeadlineUnit::Days => spec.start_date.checked_add_days(i64::from(spec.amount)),
        DeadlineUnit::Months => spec.start_date.add_months_clamped(spec.amount),
        DeadlineUnit::Years => {
            u16::try_from(spec.amount).ok().and_then(|y| spec.start_date.add_years_clamped(y))
        }
    };
    let shifted = if clear_day { base.and_then(|d| d.checked_add_days(1)) } else { base };
    let raw = into_range(shifted, "expiry_date")?;
    let mut lookup = HolidayLookup::for_territory(spec.territory);
    if extend {
        let (expiry, reason, holidays) = roll_over(raw, &mut lookup);
        Ok((raw, expiry, reason, holidays))
    } else {
        let holidays = lookup.holiday_on(raw).into_iter().collect();
        Ok((raw, raw, None, holidays))
    }
}

/// Proroge `raw` au premier jour qui n'est ni samedi, ni dimanche, ni jour férié (`CPC art. 642`).
///
/// Sur la fenêtre `1900..=2199`, le `2199-12-31` est un mardi non férié, donc la boucle termine
/// toujours dans la fenêtre en au plus quatre reports consécutifs.
fn roll_over(
    raw: CivilDate,
    lookup: &mut HolidayLookup,
) -> (CivilDate, Option<ExtendedReason>, Vec<Holiday>) {
    let mut cur = raw;
    let mut saw_weekend = false;
    let mut saw_holiday = false;
    let mut holidays = Vec::new();
    loop {
        let is_weekend = cur.weekday().is_weekend();
        let holiday = lookup.holiday_on(cur);
        if !is_weekend && holiday.is_none() {
            break;
        }
        saw_weekend |= is_weekend;
        if let Some(h) = holiday {
            saw_holiday = true;
            holidays.push(h);
        }
        cur = cur.checked_add_days(1).unwrap_or(cur);
    }
    let reason = match (saw_weekend, saw_holiday) {
        (true, true) => Some(ExtendedReason::WeekendAndHoliday),
        (true, false) => Some(ExtendedReason::Weekend),
        (false, true) => Some(ExtendedReason::Holiday),
        (false, false) => None,
    };
    (cur, reason, holidays)
}

fn compute_working_days(
    spec: &DeadlineSpec,
    exclude_saturday: bool,
    extend_saturday: bool,
) -> Result<ComputedDates, DomainError> {
    let mut lookup = HolidayLookup::for_territory(spec.territory);
    let mut holidays = Vec::new();
    let mut cur = spec.start_date;
    let mut counted = 0_u32;
    while counted < spec.amount {
        cur = into_range(cur.checked_add_days(1), "expiry_date")?;
        let day = cur.weekday();
        let excluded_weekday =
            day == Weekday::Sunday || (exclude_saturday && day == Weekday::Saturday);
        if excluded_weekday {
            continue;
        }
        if let Some(holiday) = lookup.holiday_on(cur) {
            holidays.push(holiday);
            continue;
        }
        counted = counted.saturating_add(1);
    }
    let raw = cur;
    if extend_saturday && raw.weekday() == Weekday::Saturday {
        let (expiry, reason, extra_holidays) = roll_over(raw, &mut lookup);
        holidays.extend(extra_holidays);
        Ok((raw, expiry, reason, holidays))
    } else {
        Ok((raw, raw, None, holidays))
    }
}

fn compute_fiscal_year_end(spec: &DeadlineSpec) -> Result<ComputedDates, DomainError> {
    let target = u16::try_from(spec.amount)
        .ok()
        .and_then(|years| spec.start_date.year().checked_add(years))
        .and_then(|year| CivilDate::new(year, 12, 31));
    let expiry = into_range(target, "expiry_date")?;
    Ok((expiry, expiry, None, Vec::new()))
}

fn collect_warnings(spec: &DeadlineSpec, expiry_date: CivilDate) -> Vec<DeadlineWarning> {
    let mut warnings = Vec::new();
    match spec.territory {
        Territory::AlsaceMoselle => warnings.push(DeadlineWarning::AlsaceMoselleGoodFriday),
        Territory::SaintMartin => warnings.push(DeadlineWarning::SaintMartinMay27Vs28),
        Territory::Metropole
        | Territory::Guadeloupe
        | Territory::Guyane
        | Territory::Martinique
        | Territory::Mayotte
        | Territory::Reunion
        | Territory::SaintBarthelemy => {}
    }
    match spec.mode {
        DeadlineMode::FiscalYearEnd => match expiry_date.weekday() {
            Weekday::Saturday => warnings.push(DeadlineWarning::FiscalYearEndSaturday),
            Weekday::Sunday => warnings.push(DeadlineWarning::FiscalYearEndSunday),
            Weekday::Monday
            | Weekday::Tuesday
            | Weekday::Wednesday
            | Weekday::Thursday
            | Weekday::Friday => {}
        },
        DeadlineMode::WorkingDays6 => warnings.push(DeadlineWarning::WorkingDaysMinimumWait),
        DeadlineMode::BusinessDays5 => warnings.push(DeadlineWarning::BusinessDaysConvention),
        DeadlineMode::Civil | DeadlineMode::AdministrativeClear => {}
    }
    warnings
}

#[expect(
    clippy::arithmetic_side_effects,
    reason = "tests : oracle calendaire indépendant sur 1900..=2199"
)]
#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    fn d(year: u16, month: u8, day: u8) -> CivilDate {
        CivilDate::new(year, month, day).unwrap()
    }

    fn spec(start: CivilDate, amount: u32, unit: DeadlineUnit, mode: DeadlineMode) -> DeadlineSpec {
        DeadlineSpec {
            start_date: start,
            amount,
            unit,
            mode,
            territory: Territory::Metropole,
            extend_if_non_working: None,
        }
    }

    /// Oracle indépendant de Pâques (algorithme de J.-M. Oudin, 1940) pour vérifier
    /// Meeus/Jones/Butcher sur toutes les années 1900..=2199.
    #[expect(
        clippy::many_single_char_names,
        reason = "notations canoniques de l'algorithme de J.-M. Oudin"
    )]
    fn oudin_easter(year: u16) -> CivilDate {
        let y = i32::from(year);
        let c = y / 100;
        let n = y - 19 * (y / 19);
        let k = (c - 17) / 25;
        let mut i = c - c / 4 - (c - k) / 3 + 19 * n + 15;
        i -= 30 * (i / 30);
        i -= (i / 28) * (1 - (i / 28) * (29 / (i + 1)) * ((21 - n) / 11));
        let mut j = y + y / 4 + i + 2 - c + c / 4;
        j -= 7 * (j / 7);
        let l = i - j;
        let month = 3 + (l + 40) / 44;
        let day = l + 28 - 31 * (month / 4);
        CivilDate::new(year, u8::try_from(month).unwrap(), u8::try_from(day).unwrap()).unwrap()
    }

    #[test]
    fn easter_matches_oudin_and_reference_dates_across_1900_to_2199() {
        assert_eq!(easter_sunday(1899), None);
        assert_eq!(easter_sunday(2200), None);
        for year in DEADLINE_MIN_YEAR..=DEADLINE_MAX_YEAR {
            let date = easter_sunday(year).unwrap();
            assert_eq!(date, oudin_easter(year), "divergence en {year}");
            assert_eq!(date.weekday(), Weekday::Sunday, "Pâques n'est pas un dimanche en {year}");
            assert!(
                (d(year, 3, 22)..=d(year, 4, 25)).contains(&date),
                "Pâques hors plage en {year}: {date}"
            );
        }
        // Jalons de référence vérifiés (V-269), dont 2100 (année séculaire non bissextile).
        let anchors = [
            (1900, d(1900, 4, 15)),
            (2000, d(2000, 4, 23)),
            (2008, d(2008, 3, 23)),
            (2024, d(2024, 3, 31)),
            (2025, d(2025, 4, 20)),
            (2026, d(2026, 4, 5)),
            (2027, d(2027, 3, 28)),
            (2028, d(2028, 4, 16)),
            (2038, d(2038, 4, 25)),
            (2059, d(2059, 3, 30)),
            (2100, d(2100, 3, 28)),
            (2199, d(2199, 4, 14)),
        ];
        for (year, want) in anchors {
            assert_eq!(easter_sunday(year), Some(want), "{year}");
        }
    }

    #[test]
    fn holidays_cover_all_nine_territories_and_deduplicate_collisions() {
        assert_eq!(holidays_for_year(1899, Territory::Metropole), None);
        assert_eq!(holidays_for_year(2200, Territory::Metropole), None);

        let metropole_2026 = holidays_for_year(2026, Territory::Metropole).unwrap();
        assert_eq!(metropole_2026.len(), 11);
        assert_eq!(metropole_2026[0], Holiday { date: d(2026, 1, 1), name: "Jour de l'an".into() });
        assert_eq!(
            metropole_2026[1],
            Holiday { date: d(2026, 4, 6), name: "Lundi de Pâques".into() }
        );
        assert_eq!(metropole_2026[4], Holiday { date: d(2026, 5, 14), name: "Ascension".into() });
        assert_eq!(
            metropole_2026[5],
            Holiday { date: d(2026, 5, 25), name: "Lundi de Pentecôte".into() }
        );

        // Alsace-Moselle : +2 jours (Vendredi saint + Saint-Étienne).
        let am_2026 = holidays_for_year(2026, Territory::AlsaceMoselle).unwrap();
        assert_eq!(am_2026.len(), 13);
        assert!(am_2026.contains(&Holiday { date: d(2026, 4, 3), name: "Vendredi saint".into() }));
        assert!(am_2026.contains(&Holiday { date: d(2026, 12, 26), name: "Saint-Étienne".into() }));

        // Outre-mer (L. 3422-2 C. trav.) : +1 jour chacun en 2026 (aucune collision cette année).
        let overseas = [
            (Territory::Mayotte, d(2026, 4, 27)),
            (Territory::Martinique, d(2026, 5, 22)),
            (Territory::Guadeloupe, d(2026, 5, 27)),
            (Territory::SaintMartin, d(2026, 5, 27)),
            (Territory::Guyane, d(2026, 6, 10)),
            (Territory::SaintBarthelemy, d(2026, 10, 9)),
            (Territory::Reunion, d(2026, 12, 20)),
        ];
        for (territory, extra_date) in overseas {
            let list = holidays_for_year(2026, territory).unwrap();
            assert_eq!(list.len(), 12, "{territory}");
            assert!(
                list.contains(&Holiday {
                    date: extra_date,
                    name: "Abolition de l'esclavage".into()
                }),
                "{territory}"
            );
        }

        // Collisions de dates : 2008-05-01 (Fête du Travail / Ascension), 2059-05-08,
        // 2019-06-10 (Pentecôte / Guyane), 2051-05-22 (Pentecôte / Martinique).
        let y2008 = holidays_for_year(2008, Territory::Metropole).unwrap();
        assert_eq!(y2008.len(), 10);
        assert!(y2008.contains(&Holiday {
            date: d(2008, 5, 1),
            name: "Fête du Travail / Ascension".into()
        }));

        let y2059 = holidays_for_year(2059, Territory::Metropole).unwrap();
        assert_eq!(y2059.len(), 10);
        assert!(
            y2059.contains(&Holiday {
                date: d(2059, 5, 8),
                name: "Victoire 1945 / Ascension".into()
            })
        );

        let guyane_2019 = holidays_for_year(2019, Territory::Guyane).unwrap();
        assert_eq!(guyane_2019.len(), 11);
        assert!(guyane_2019.contains(&Holiday {
            date: d(2019, 6, 10),
            name: "Lundi de Pentecôte / Abolition de l'esclavage".into()
        }));
    }

    #[test]
    fn enum_metadata_and_display_are_complete() {
        assert_eq!(
            DeadlineMode::ALL.map(DeadlineMode::as_str),
            [
                "civil",
                "administrative_clear",
                "working_days_6",
                "business_days_5",
                "fiscal_year_end"
            ]
        );
        assert_eq!(
            DeadlineMode::ALL.map(DeadlineMode::default_extend_if_non_working),
            [true, true, true, false, false]
        );
        assert_eq!(
            DeadlineMode::ALL.map(DeadlineMode::allowed_units_label),
            ["days, months or years", "days, months or years", "days", "days", "years"]
        );
        assert!(DeadlineMode::Civil.rule_basis().contains("CPC art. 640-642"));
        assert!(DeadlineMode::AdministrativeClear.rule_basis().contains("CJA art. R. 421-1"));
        assert!(DeadlineMode::WorkingDays6.rule_basis().contains("R. 1231-1"));
        assert!(DeadlineMode::BusinessDays5.rule_basis().contains("jours ouvrés"));
        assert!(DeadlineMode::FiscalYearEnd.rule_basis().contains("LPF art. R* 196-1"));
        for mode in DeadlineMode::ALL {
            assert_eq!(mode.to_string(), mode.as_str());
        }
        assert_eq!(DeadlineUnit::ALL.map(DeadlineUnit::as_str), ["days", "months", "years"]);
        for unit in DeadlineUnit::ALL {
            assert_eq!(unit.to_string(), unit.as_str());
        }
        assert_eq!(
            Territory::ALL.map(Territory::as_str),
            [
                "metropole",
                "alsace_moselle",
                "guadeloupe",
                "guyane",
                "martinique",
                "mayotte",
                "reunion",
                "saint_barthelemy",
                "saint_martin"
            ]
        );
        for territory in Territory::ALL {
            assert_eq!(territory.to_string(), territory.as_str());
        }
        assert_eq!(Territory::default(), Territory::Metropole);
        assert_eq!(ExtendedReason::Weekend.as_str(), "weekend");
        assert_eq!(ExtendedReason::Holiday.as_str(), "holiday");
        assert_eq!(ExtendedReason::WeekendAndHoliday.as_str(), "weekend_and_holiday");
    }

    #[test]
    fn civil_vectors_cover_cpc_640_to_642_and_territories() {
        // 1. Vendredi férié (14 juillet 2028) → samedi → dimanche → lundi 17 juillet (F31111).
        let r = compute_deadline(&spec(d(2028, 7, 4), 10, DeadlineUnit::Days, DeadlineMode::Civil))
            .unwrap();
        assert_eq!(r.raw_expiry_date, d(2028, 7, 14));
        assert_eq!(r.expiry_date, d(2028, 7, 17));
        assert_eq!(r.extended_reason, Some(ExtendedReason::WeekendAndHoliday));
        assert_eq!(
            r.holidays_encountered,
            vec![Holiday { date: d(2028, 7, 14), name: "Fête nationale".into() }]
        );
        assert_eq!(r.warnings, Vec::<DeadlineWarning>::new());

        // 2. Alsace-Moselle : Vendredi saint + week-end + Lundi de Pâques → mardi 30 mars 2027.
        let mut am_spec = spec(d(2027, 3, 16), 10, DeadlineUnit::Days, DeadlineMode::Civil);
        am_spec.territory = Territory::AlsaceMoselle;
        let am = compute_deadline(&am_spec).unwrap();
        assert_eq!(am.raw_expiry_date, d(2027, 3, 26));
        assert_eq!(am.expiry_date, d(2027, 3, 30));
        assert_eq!(am.extended_reason, Some(ExtendedReason::WeekendAndHoliday));
        assert_eq!(
            am.holidays_encountered,
            vec![
                Holiday { date: d(2027, 3, 26), name: "Vendredi saint".into() },
                Holiday { date: d(2027, 3, 29), name: "Lundi de Pâques".into() },
            ]
        );
        assert_eq!(am.warnings, vec![DeadlineWarning::AlsaceMoselleGoodFriday]);

        // Même date en métropole : pas de Vendredi saint → pas de prorogation.
        let metro =
            compute_deadline(&spec(d(2027, 3, 16), 10, DeadlineUnit::Days, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(metro.expiry_date, d(2027, 3, 26));
        assert_eq!(metro.extended_reason, None);
        assert_eq!(metro.holidays_encountered, Vec::<Holiday>::new());

        // 3. Jour férié isolé en milieu de semaine (mardi 14 juillet 2026 → mercredi 15 juillet).
        let midweek =
            compute_deadline(&spec(d(2026, 7, 4), 10, DeadlineUnit::Days, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(midweek.raw_expiry_date, d(2026, 7, 14));
        assert_eq!(midweek.expiry_date, d(2026, 7, 15));
        assert_eq!(midweek.extended_reason, Some(ExtendedReason::Holiday));

        // 4. Fin de mois sans quantième (BOI-CTX-JUD-10-20-20 § 160) : 30 déc. + 2 mois.
        let non_leap =
            compute_deadline(&spec(d(2026, 12, 30), 2, DeadlineUnit::Months, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(non_leap.raw_expiry_date, d(2027, 2, 28)); // dimanche
        assert_eq!(non_leap.expiry_date, d(2027, 3, 1)); // lundi
        assert_eq!(non_leap.extended_reason, Some(ExtendedReason::Weekend));

        let leap =
            compute_deadline(&spec(d(2027, 12, 30), 2, DeadlineUnit::Months, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(leap.raw_expiry_date, d(2028, 2, 29)); // mardi
        assert_eq!(leap.expiry_date, d(2028, 2, 29));
        assert_eq!(leap.extended_reason, None);

        // 5. Rétractation consommation L. 221-18/19 (F10485) et années bissextiles (29 fév. + 1 an).
        let retract =
            compute_deadline(&spec(d(2025, 6, 3), 14, DeadlineUnit::Days, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(retract.expiry_date, d(2025, 6, 17));
        let year_clamp =
            compute_deadline(&spec(d(2024, 2, 29), 1, DeadlineUnit::Years, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(year_clamp.raw_expiry_date, d(2025, 2, 28));
        assert_eq!(year_clamp.expiry_date, d(2025, 2, 28));

        // 6. Outre-mer combiné : Martinique 22 mai 2026 (ven) + sam + dim + Lundi de Pentecôte → mar 26.
        let mut mq = spec(d(2026, 5, 12), 10, DeadlineUnit::Days, DeadlineMode::Civil);
        mq.territory = Territory::Martinique;
        let mq_res = compute_deadline(&mq).unwrap();
        assert_eq!(mq_res.raw_expiry_date, d(2026, 5, 22));
        assert_eq!(mq_res.expiry_date, d(2026, 5, 26));
        assert_eq!(mq_res.extended_reason, Some(ExtendedReason::WeekendAndHoliday));
        assert_eq!(
            mq_res.holidays_encountered,
            vec![
                Holiday { date: d(2026, 5, 22), name: "Abolition de l'esclavage".into() },
                Holiday { date: d(2026, 5, 25), name: "Lundi de Pentecôte".into() },
            ]
        );

        // 7. Saint-Martin : 27 mai (L. 3422-2) + avertissement obligatoire sur le 28 mai.
        let mut sm = spec(d(2026, 5, 17), 10, DeadlineUnit::Days, DeadlineMode::Civil);
        sm.territory = Territory::SaintMartin;
        let sm_res = compute_deadline(&sm).unwrap();
        assert_eq!(sm_res.raw_expiry_date, d(2026, 5, 27));
        assert_eq!(sm_res.expiry_date, d(2026, 5, 28));
        assert_eq!(sm_res.extended_reason, Some(ExtendedReason::Holiday));
        assert_eq!(sm_res.warnings, vec![DeadlineWarning::SaintMartinMay27Vs28]);

        // 8. `extend_if_non_working = false` : conserve la date brute mais signale le férié.
        let mut no_ext = spec(d(2028, 7, 4), 10, DeadlineUnit::Days, DeadlineMode::Civil);
        no_ext.extend_if_non_working = Some(false);
        let no_ext_res = compute_deadline(&no_ext).unwrap();
        assert_eq!(no_ext_res.raw_expiry_date, d(2028, 7, 14));
        assert_eq!(no_ext_res.expiry_date, d(2028, 7, 14));
        assert_eq!(no_ext_res.extended_reason, None);
        assert_eq!(
            no_ext_res.holidays_encountered,
            vec![Holiday { date: d(2028, 7, 14), name: "Fête nationale".into() }]
        );
    }

    #[test]
    fn administrative_clear_vectors_match_conseil_detat_and_bofip() {
        let cases = [
            // Nominal : 10 mars + 2 mois francs → 11 mai.
            (d(2026, 3, 10), 2, DeadlineUnit::Months, d(2026, 5, 11), d(2026, 5, 11)),
            // BOI-CTX-ADM-10-20-20 § 240 : 28 déc. non bissextile vs bissextile.
            (d(2026, 12, 28), 2, DeadlineUnit::Months, d(2027, 3, 1), d(2027, 3, 1)),
            (d(2027, 12, 28), 2, DeadlineUnit::Months, d(2028, 2, 29), d(2028, 2, 29)),
            // BOI-CTX-ADM-30-20 § 60 : 30 déc., 31 déc., 31 janv., 30 juin, 31 juil.
            (d(2026, 12, 30), 2, DeadlineUnit::Months, d(2027, 3, 1), d(2027, 3, 1)),
            (d(2026, 12, 31), 2, DeadlineUnit::Months, d(2027, 3, 1), d(2027, 3, 1)),
            (d(2027, 12, 30), 2, DeadlineUnit::Months, d(2028, 3, 1), d(2028, 3, 1)),
            (d(2026, 1, 31), 1, DeadlineUnit::Months, d(2026, 3, 1), d(2026, 3, 2)), // dim → lun
            (d(2026, 6, 30), 2, DeadlineUnit::Months, d(2026, 8, 31), d(2026, 8, 31)),
            (d(2026, 7, 31), 2, DeadlineUnit::Months, d(2026, 10, 1), d(2026, 10, 1)),
            // Années : 29 février 2024 + 1 an franc → 28 fév. 2025 + 1j = 1er mars (sam) → lun 3 mars.
            (d(2024, 2, 29), 1, DeadlineUnit::Years, d(2025, 3, 1), d(2025, 3, 3)),
            // Jours francs (CJA R. 523-1) : 1er juin + 15 jours francs → 17 juin.
            (d(2026, 6, 1), 15, DeadlineUnit::Days, d(2026, 6, 17), d(2026, 6, 17)),
        ];
        for (start, amount, unit, want_raw, want_expiry) in cases {
            let res =
                compute_deadline(&spec(start, amount, unit, DeadlineMode::AdministrativeClear))
                    .unwrap();
            assert_eq!(res.raw_expiry_date, want_raw, "raw {start} +{amount} {unit}");
            assert_eq!(res.expiry_date, want_expiry, "expiry {start} +{amount} {unit}");
        }
    }

    #[test]
    fn working_days_6_and_business_days_5_vectors() {
        // L. 1232-2 + R. 1231-1 : lun 2026-06-01 + 5 jours ouvrables → sam 6 → prorogé lun 8.
        let r = compute_deadline(&spec(
            d(2026, 6, 1),
            5,
            DeadlineUnit::Days,
            DeadlineMode::WorkingDays6,
        ))
        .unwrap();
        assert_eq!(r.raw_expiry_date, d(2026, 6, 6));
        assert_eq!(r.expiry_date, d(2026, 6, 8));
        assert_eq!(r.extended_reason, Some(ExtendedReason::Weekend));
        assert_eq!(r.warnings, vec![DeadlineWarning::WorkingDaysMinimumWait]);

        // Décompte brut (`extend_if_non_working = false`, ex. congés L. 3141-3) : garde le samedi.
        let mut raw_w6 = spec(d(2026, 6, 1), 5, DeadlineUnit::Days, DeadlineMode::WorkingDays6);
        raw_w6.extend_if_non_working = Some(false);
        let r_raw = compute_deadline(&raw_w6).unwrap();
        assert_eq!(r_raw.raw_expiry_date, d(2026, 6, 6));
        assert_eq!(r_raw.expiry_date, d(2026, 6, 6));
        assert_eq!(r_raw.extended_reason, None);

        // Samedi final suivi du Lundi de Pentecôte (2026-05-18 + 5j → sam 23 → mar 26).
        let pentecote = compute_deadline(&spec(
            d(2026, 5, 18),
            5,
            DeadlineUnit::Days,
            DeadlineMode::WorkingDays6,
        ))
        .unwrap();
        assert_eq!(pentecote.raw_expiry_date, d(2026, 5, 23));
        assert_eq!(pentecote.expiry_date, d(2026, 5, 26));
        assert_eq!(pentecote.extended_reason, Some(ExtendedReason::WeekendAndHoliday));
        assert_eq!(
            pentecote.holidays_encountered,
            vec![Holiday { date: d(2026, 5, 25), name: "Lundi de Pentecôte".into() }]
        );

        // Samedi férié (15 août 2026) sauté pendant le décompte `working_days_6` + franchissement d'année.
        let aug = compute_deadline(&spec(
            d(2026, 8, 13),
            3,
            DeadlineUnit::Days,
            DeadlineMode::WorkingDays6,
        ))
        .unwrap();
        // ven 14 (1), [sam 15 Assomption sauté], [dim 16 sauté], lun 17 (2), mar 18 (3).
        assert_eq!(aug.raw_expiry_date, d(2026, 8, 18));
        assert_eq!(aug.expiry_date, d(2026, 8, 18));
        assert_eq!(
            aug.holidays_encountered,
            vec![Holiday { date: d(2026, 8, 15), name: "Assomption".into() }]
        );

        // `business_days_5` : ven 2026-07-10 + 5 jours ouvrés → saute sam 11, dim 12, mar 14 → lun 20.
        let b5 = compute_deadline(&spec(
            d(2026, 7, 10),
            5,
            DeadlineUnit::Days,
            DeadlineMode::BusinessDays5,
        ))
        .unwrap();
        assert_eq!(b5.raw_expiry_date, d(2026, 7, 20));
        assert_eq!(b5.expiry_date, d(2026, 7, 20));
        assert_eq!(b5.extended_reason, None);
        assert_eq!(
            b5.holidays_encountered,
            vec![Holiday { date: d(2026, 7, 14), name: "Fête nationale".into() }]
        );
        assert_eq!(b5.warnings, vec![DeadlineWarning::BusinessDaysConvention]);

        // `business_days_5` accepte `extend_if_non_working` `true` et `false` sans effet (A4).
        let mut b5_true = spec(d(2026, 7, 10), 5, DeadlineUnit::Days, DeadlineMode::BusinessDays5);
        b5_true.extend_if_non_working = Some(true);
        let mut b5_false = b5_true;
        b5_false.extend_if_non_working = Some(false);
        assert_eq!(compute_deadline(&b5_true), Ok(b5.clone()));
        assert_eq!(compute_deadline(&b5_false), Ok(b5.clone()));

        // Franchissement du 31 décembre → 1er janvier (mise à jour du cache annuel de HolidayLookup).
        let nye = compute_deadline(&spec(
            d(2026, 12, 30),
            2,
            DeadlineUnit::Days,
            DeadlineMode::BusinessDays5,
        ))
        .unwrap();
        // jeu 31 déc. (1), [ven 1er janv. 2027 Jour de l'an], [sam 2, dim 3], lun 4 janv. (2).
        assert_eq!(nye.expiry_date, d(2027, 1, 4));
        assert_eq!(
            nye.holidays_encountered,
            vec![Holiday { date: d(2027, 1, 1), name: "Jour de l'an".into() }]
        );
    }

    #[test]
    fn fiscal_year_end_vectors_apply_arbitration_a1() {
        // Dimanche 31 déc. 2028 : date légale conservée + avertissement tempérament BOFiP § 50.
        let sun = compute_deadline(&spec(
            d(2026, 9, 15),
            2,
            DeadlineUnit::Years,
            DeadlineMode::FiscalYearEnd,
        ))
        .unwrap();
        assert_eq!(sun.raw_expiry_date, d(2028, 12, 31));
        assert_eq!(sun.expiry_date, d(2028, 12, 31));
        assert_eq!(sun.extended_reason, None);
        assert_eq!(sun.holidays_encountered, Vec::<Holiday>::new());
        assert_eq!(sun.warnings, vec![DeadlineWarning::FiscalYearEndSunday]);

        // Samedi 31 déc. 2033 : aucune prorogation + avertissement explicite BOFiP § 40.
        let sat = compute_deadline(&spec(
            d(2031, 9, 15),
            2,
            DeadlineUnit::Years,
            DeadlineMode::FiscalYearEnd,
        ))
        .unwrap();
        assert_eq!(sat.expiry_date, d(2033, 12, 31));
        assert_eq!(sat.warnings, vec![DeadlineWarning::FiscalYearEndSaturday]);

        // Jour de semaine (jeudi 31 déc. 2026) avec `amount = 0` : aucun avertissement week-end.
        let weekday = compute_deadline(&spec(
            d(2026, 4, 1),
            0,
            DeadlineUnit::Years,
            DeadlineMode::FiscalYearEnd,
        ))
        .unwrap();
        assert_eq!(weekday.expiry_date, d(2026, 12, 31));
        assert_eq!(weekday.warnings, Vec::<DeadlineWarning>::new());
    }

    #[test]
    fn calendar_window_bounds_and_century_non_leap_2100_are_verified() {
        // Bornes exactes 1900-01-01 et 2199-12-31.
        let low =
            compute_deadline(&spec(d(1900, 1, 1), 1, DeadlineUnit::Days, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(low.expiry_date, d(1900, 1, 2));
        let high =
            compute_deadline(&spec(d(2199, 12, 30), 1, DeadlineUnit::Days, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(high.expiry_date, d(2199, 12, 31));

        // Invariant de terminaison de `roll_over` : 2199-12-31 est un mardi non férié sur les 9 territoires.
        assert_eq!(d(2199, 12, 31).weekday(), Weekday::Tuesday);
        for territory in Territory::ALL {
            let mut lookup = HolidayLookup::for_territory(territory);
            assert_eq!(lookup.holiday_on(d(2199, 12, 31)), None, "{territory}");
        }
        // Report fin 2199 : samedi 2199-12-28 → lundi 2199-12-30.
        let late_roll =
            compute_deadline(&spec(d(2199, 12, 18), 10, DeadlineUnit::Days, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(late_roll.raw_expiry_date, d(2199, 12, 28));
        assert_eq!(late_roll.expiry_date, d(2199, 12, 30));

        // Année séculaire non bissextile 2100.
        let y2100 =
            compute_deadline(&spec(d(2096, 2, 29), 4, DeadlineUnit::Years, DeadlineMode::Civil))
                .unwrap();
        assert_eq!(y2100.raw_expiry_date, d(2100, 2, 28)); // dimanche
        assert_eq!(y2100.expiry_date, d(2100, 3, 1)); // lundi

        let clear_2100 = compute_deadline(&spec(
            d(2100, 1, 31),
            1,
            DeadlineUnit::Months,
            DeadlineMode::AdministrativeClear,
        ))
        .unwrap();
        assert_eq!(clear_2100.raw_expiry_date, d(2100, 3, 1));
        assert_eq!(clear_2100.expiry_date, d(2100, 3, 1));
    }

    #[test]
    fn validation_rejects_out_of_range_and_forbidden_combinations() {
        // Dates de départ hors 1900..=2199.
        for bad_start in [d(1899, 12, 31), d(2200, 1, 1)] {
            assert_eq!(
                compute_deadline(&spec(bad_start, 1, DeadlineUnit::Days, DeadlineMode::Civil)),
                Err(DomainError::DeadlineOutOfRange {
                    field: "start_date",
                    min_year: DEADLINE_MIN_YEAR,
                    max_year: DEADLINE_MAX_YEAR,
                })
            );
        }

        // Résultat dépassant 2199 (sur chaque mode).
        for overflow_spec in [
            spec(d(2199, 12, 31), 1, DeadlineUnit::Days, DeadlineMode::Civil),
            spec(d(2199, 12, 30), 1, DeadlineUnit::Days, DeadlineMode::AdministrativeClear),
            spec(d(2199, 12, 30), 2, DeadlineUnit::Days, DeadlineMode::WorkingDays6),
            spec(d(2199, 12, 30), 2, DeadlineUnit::Days, DeadlineMode::BusinessDays5),
            spec(d(2199, 6, 1), 1, DeadlineUnit::Years, DeadlineMode::FiscalYearEnd),
        ] {
            assert_eq!(
                compute_deadline(&overflow_spec),
                Err(DomainError::DeadlineOutOfRange {
                    field: "expiry_date",
                    min_year: DEADLINE_MIN_YEAR,
                    max_year: DEADLINE_MAX_YEAR,
                }),
                "{overflow_spec:?}"
            );
        }

        // Combinaisons `(mode, unit)` interdites (A4).
        for (mode, unit) in [
            (DeadlineMode::WorkingDays6, DeadlineUnit::Months),
            (DeadlineMode::WorkingDays6, DeadlineUnit::Years),
            (DeadlineMode::BusinessDays5, DeadlineUnit::Months),
            (DeadlineMode::BusinessDays5, DeadlineUnit::Years),
            (DeadlineMode::FiscalYearEnd, DeadlineUnit::Days),
            (DeadlineMode::FiscalYearEnd, DeadlineUnit::Months),
        ] {
            assert_eq!(
                compute_deadline(&spec(d(2026, 6, 1), 1, unit, mode)),
                Err(DomainError::DeadlineUnitNotApplicable { mode, unit })
            );
        }

        // Quantités hors bornes.
        assert_eq!(
            compute_deadline(&spec(d(2026, 6, 1), 0, DeadlineUnit::Days, DeadlineMode::Civil)),
            Err(DomainError::OutOfRange {
                field: "amount",
                value: 0,
                min: 1,
                max: i64::from(CALENDAR_MAX_DAYS),
            })
        );
        assert_eq!(
            compute_deadline(&spec(
                d(2026, 6, 1),
                CALENDAR_MAX_MONTHS + 1,
                DeadlineUnit::Months,
                DeadlineMode::Civil
            )),
            Err(DomainError::OutOfRange {
                field: "amount",
                value: i64::from(CALENDAR_MAX_MONTHS + 1),
                min: 1,
                max: i64::from(CALENDAR_MAX_MONTHS),
            })
        );
        assert_eq!(
            compute_deadline(&spec(
                d(2026, 6, 1),
                WORKING_MAX_DAYS + 1,
                DeadlineUnit::Days,
                DeadlineMode::BusinessDays5
            )),
            Err(DomainError::OutOfRange {
                field: "amount",
                value: i64::from(WORKING_MAX_DAYS + 1),
                min: 1,
                max: i64::from(WORKING_MAX_DAYS),
            })
        );
        assert_eq!(
            compute_deadline(&spec(
                d(2026, 6, 1),
                CALENDAR_MAX_YEARS + 1,
                DeadlineUnit::Years,
                DeadlineMode::FiscalYearEnd
            )),
            Err(DomainError::OutOfRange {
                field: "amount",
                value: i64::from(CALENDAR_MAX_YEARS + 1),
                min: 0,
                max: i64::from(CALENDAR_MAX_YEARS),
            })
        );

        // `fiscal_year_end` refuse `extend_if_non_working = true` (A1), accepte `false`.
        let mut bad_ext = spec(d(2026, 6, 1), 2, DeadlineUnit::Years, DeadlineMode::FiscalYearEnd);
        bad_ext.extend_if_non_working = Some(true);
        assert_eq!(
            compute_deadline(&bad_ext),
            Err(DomainError::FiscalYearEndExtensionNotApplicable)
        );
        bad_ext.extend_if_non_working = Some(false);
        assert_eq!(compute_deadline(&bad_ext).unwrap().expiry_date, d(2028, 12, 31));
    }

    proptest! {
        #[test]
        fn civil_extended_expiry_is_never_weekend_or_holiday_and_monotone(
            year in 1950u16..=2100,
            month in 1u8..=12,
            day in 1u8..=28,
            a in 1u32..=200,
            extra in 1u32..=200,
            territory_idx in 0usize..9,
        ) {
            let territory = Territory::ALL[territory_idx];
            let start = d(year, month, day);
            let r1 = compute_deadline(&DeadlineSpec {
                start_date: start,
                amount: a,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::Civil,
                territory,
                extend_if_non_working: Some(true),
            }).unwrap();
            let r2 = compute_deadline(&DeadlineSpec {
                start_date: start,
                amount: a + extra,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::Civil,
                territory,
                extend_if_non_working: Some(true),
            }).unwrap();
            prop_assert!(r1.expiry_date >= r1.raw_expiry_date);
            prop_assert!(r1.expiry_date <= r2.expiry_date);
            prop_assert!(!r1.expiry_date.weekday().is_weekend());
            let mut lookup = HolidayLookup::for_territory(territory);
            prop_assert!(lookup.holiday_on(r1.expiry_date).is_none());
            prop_assert_eq!(r1.extended_reason.is_some(), r1.expiry_date > r1.raw_expiry_date);
        }

        #[test]
        fn business_days_5_strictly_dominates_working_days_6_and_civil(
            year in 1950u16..=2100,
            month in 1u8..=12,
            day in 1u8..=28,
            amount in 1u32..=60,
        ) {
            let start = d(year, month, day);
            let civil = compute_deadline(&DeadlineSpec {
                start_date: start,
                amount,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::Civil,
                territory: Territory::Metropole,
                extend_if_non_working: Some(false),
            }).unwrap();
            let w6 = compute_deadline(&DeadlineSpec {
                start_date: start,
                amount,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::WorkingDays6,
                territory: Territory::Metropole,
                extend_if_non_working: Some(false),
            }).unwrap();
            let b5 = compute_deadline(&DeadlineSpec {
                start_date: start,
                amount,
                unit: DeadlineUnit::Days,
                mode: DeadlineMode::BusinessDays5,
                territory: Territory::Metropole,
                extend_if_non_working: None,
            }).unwrap();
            prop_assert!(civil.raw_expiry_date <= w6.raw_expiry_date);
            prop_assert!(w6.raw_expiry_date <= b5.expiry_date);
            prop_assert!(!b5.expiry_date.weekday().is_weekend());
        }

        #[test]
        fn administrative_clear_is_strictly_after_civil_raw(
            year in 1950u16..=2100,
            month in 1u8..=12,
            day in 1u8..=28,
            amount in 1u32..=24,
        ) {
            let start = d(year, month, day);
            let civil = compute_deadline(&spec(start, amount, DeadlineUnit::Months, DeadlineMode::Civil)).unwrap();
            let clear = compute_deadline(&spec(start, amount, DeadlineUnit::Months, DeadlineMode::AdministrativeClear)).unwrap();
            prop_assert_eq!(clear.raw_expiry_date.days_since(civil.raw_expiry_date), 1);
            prop_assert!(clear.expiry_date >= civil.expiry_date);
        }
    }
}
