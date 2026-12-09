//! Débit et quotas vers CELLAR et HUDOC (ADR-0043, G3).
//!
//! - ≤ 2 requêtes/seconde par hôte ([`START_INTERVAL`] = 500 ms) ;
//! - ≤ 2 lectures en vol par hôte ([`IN_FLIGHT_MAX`] = 2) ;
//! - 5 000 requêtes par jour UTC et par processus ([`DAILY_BUDGET`]), partagées entre CELLAR et
//!   HUDOC ;
//! - repos indépendant par hôte après un refus 429 ([`REST_DEFAULT`] = 900 s, plafonné à
//!   [`REST_MAX`] = 3 600 s), zéro réessai.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use lf_application::ports::{Clock, EuLawError};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::time::{Timer, within};

/// Écart minimal entre deux départs vers un hôte : 2 requêtes/seconde au plus.
pub(crate) const START_INTERVAL: Duration = Duration::from_millis(500);

/// Lectures en vol au plus vers un hôte.
pub(crate) const IN_FLIGHT_MAX: usize = 2;

/// Budget journalier partagé entre CELLAR et HUDOC (ADR-0043).
pub(crate) const DAILY_BUDGET: u32 = 5_000;

/// Repos maximal après un refus 429.
pub(crate) const REST_MAX: Duration = Duration::from_secs(3_600);

/// Repos par défaut après un refus 429 sans `Retry-After` exploitable.
pub(crate) const REST_DEFAULT: Duration = Duration::from_secs(900);

/// Secondes d'un jour UTC.
const DAY_SECONDS: i64 = 86_400;

/// Jour UTC courant et temps restant avant minuit UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UtcDay {
    number: i64,
    until_next: Duration,
}

impl UtcDay {
    pub(crate) fn at(timestamp: i64) -> Self {
        let elapsed = timestamp.rem_euclid(DAY_SECONDS);
        let left = DAY_SECONDS.saturating_sub(elapsed);
        Self {
            number: timestamp.div_euclid(DAY_SECONDS),
            until_next: Duration::from_secs(u64::try_from(left).unwrap_or(0)),
        }
    }
}

#[derive(Debug, Default)]
struct DayCounter {
    day: i64,
    used: u32,
}

/// Budget journalier du processus, partagé par `Arc` entre CELLAR et HUDOC.
#[derive(Debug)]
pub(crate) struct DailyBudget<W: Clock> {
    wall: W,
    counter: Mutex<DayCounter>,
}

impl<W: Clock> DailyBudget<W> {
    pub(crate) fn new(wall: W) -> Self {
        Self { wall, counter: Mutex::new(DayCounter::default()) }
    }

    fn today(&self) -> UtcDay {
        UtcDay::at(self.wall.now_utc().timestamp())
    }

    fn counter(&self) -> MutexGuard<'_, DayCounter> {
        self.counter.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
struct Schedule {
    start_interval: Duration,
    next_start: Duration,
    rest_until: Duration,
}

impl Schedule {
    const fn new(start_interval: Duration) -> Self {
        Self { start_interval, next_start: Duration::ZERO, rest_until: Duration::ZERO }
    }

    fn plan(
        &mut self,
        counter: &mut DayCounter,
        now: Duration,
        today: UtcDay,
        remaining: Duration,
    ) -> Result<Duration, EuLawError> {
        self.rested(now)?;
        if today.number != counter.day {
            counter.day = today.number;
            counter.used = 0;
        }
        if counter.used >= DAILY_BUDGET {
            return Err(EuLawError::RateLimited { retry_after: Some(today.until_next) });
        }
        let wait = self.next_start.saturating_sub(now);
        if wait >= remaining {
            return Err(EuLawError::Timeout);
        }
        self.next_start = now.saturating_add(wait).saturating_add(self.start_interval);
        counter.used = counter.used.saturating_add(1);
        Ok(wait)
    }

    fn rested(&self, now: Duration) -> Result<(), EuLawError> {
        if now < self.rest_until {
            let left = self.rest_until.saturating_sub(now);
            return Err(EuLawError::RateLimited { retry_after: Some(left) });
        }
        Ok(())
    }

    fn rest(&mut self, now: Duration, announced: Option<Duration>) -> Duration {
        let rest = announced.filter(|r| !r.is_zero()).unwrap_or(REST_DEFAULT).min(REST_MAX);
        self.rest_until = now.saturating_add(rest);
        rest
    }
}

/// Droit d'envoyer une requête ; libère la place en vol au drop.
#[derive(Debug)]
pub(crate) struct Permit<'a> {
    _in_flight: SemaphorePermit<'a>,
}

/// Limiteur de débit par hôte, sur un budget journalier partagé.
#[derive(Debug)]
pub(crate) struct Pace<W: Clock, T: Timer> {
    budget: Arc<DailyBudget<W>>,
    timer: T,
    schedule: Mutex<Schedule>,
    in_flight: Semaphore,
}

impl<W: Clock, T: Timer> Pace<W, T> {
    /// Limiteur neuf (2 req/s, 2 en vol) sur un budget partagé.
    pub(crate) fn with_budget(budget: Arc<DailyBudget<W>>, timer: T) -> Self {
        Self {
            budget,
            timer,
            schedule: Mutex::new(Schedule::new(START_INTERVAL)),
            in_flight: Semaphore::new(IN_FLIGHT_MAX),
        }
    }

    pub(crate) fn timer(&self) -> &T {
        &self.timer
    }

    /// Attend une place en vol puis son tour de départ dans `remaining`.
    pub(crate) async fn acquire(&self, remaining: Duration) -> Result<Permit<'_>, EuLawError> {
        let asked = self.timer.now();
        let in_flight = within(self.in_flight.acquire(), self.timer.sleep(remaining))
            .await
            .and_then(Result::ok)
            .ok_or(EuLawError::Timeout)?;
        let now = self.timer.now();
        let left = remaining.saturating_sub(now.saturating_sub(asked));
        let today = self.budget.today();
        let wait = {
            let mut schedule = self.schedule();
            let mut counter = self.budget.counter();
            schedule.plan(&mut counter, now, today, left)?
        };
        self.timer.sleep(wait).await;
        self.schedule().rested(self.timer.now())?;
        Ok(Permit { _in_flight: in_flight })
    }

    /// Ouvre le repos après un refus 429 et retourne la durée retenue.
    pub(crate) fn rest(&self, announced: Option<Duration>) -> Duration {
        let now = self.timer.now();
        self.schedule().rest(now, announced)
    }

    fn schedule(&self) -> MutexGuard<'_, Schedule> {
        self.schedule.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        testing::{MIDDAY, TestWall},
        time::ManualTimer,
    };

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    const fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    const LONG: Duration = Duration::from_secs(60);

    #[tokio::test]
    async fn pace_enforces_spacing_in_flight_rest_and_shared_daily_budget() {
        let timer = ManualTimer::default();
        let wall = TestWall::at(MIDDAY);
        let budget = Arc::new(DailyBudget::new(wall.clone()));
        let cellar = Pace::with_budget(Arc::clone(&budget), timer.clone());
        let hudoc = Pace::with_budget(Arc::clone(&budget), timer.clone());

        // Espacement 500 ms sur un même hôte.
        drop(cellar.acquire(LONG).await.unwrap());
        drop(cellar.acquire(LONG).await.unwrap());
        assert_eq!(timer.sleeps(), [ms(0), ms(500)]);
        assert_eq!(cellar.timer().now(), ms(500));

        // 2 en vol au plus ; le 3e expire.
        let p1 = cellar.acquire(LONG).await.unwrap();
        let p2 = cellar.acquire(LONG).await.unwrap();
        assert_eq!(cellar.acquire(s(2)).await.err(), Some(EuLawError::Timeout));
        drop((p1, p2));

        // Repos 429 sur CELLAR indépendant de HUDOC.
        assert_eq!(cellar.rest(Some(s(10_000))), REST_MAX);
        assert_eq!(
            cellar.acquire(LONG).await.err(),
            Some(EuLawError::RateLimited { retry_after: Some(REST_MAX) })
        );
        assert!(hudoc.acquire(LONG).await.is_ok());

        // Repos sans Retry-After ou nul -> 900 s.
        assert_eq!(hudoc.rest(Some(Duration::ZERO)), REST_DEFAULT);
        assert_eq!(hudoc.rest(None), REST_DEFAULT);
        timer.advance(REST_MAX);
        assert!(cellar.acquire(LONG).await.is_ok());

        // Attente supérieure au temps restant -> Timeout.
        assert_eq!(cellar.acquire(ms(500)).await.err(), Some(EuLawError::Timeout));

        // Épuisement du budget journalier partagé + remise à zéro le lendemain UTC.
        budget.counter().used = DAILY_BUDGET;
        assert_eq!(
            cellar.acquire(LONG).await.err(),
            Some(EuLawError::RateLimited { retry_after: Some(s(43_200)) })
        );
        wall.set(MIDDAY + 43_200);
        assert!(cellar.acquire(LONG).await.is_ok());
        assert_eq!(budget.counter().used, 1);
    }

    #[tokio::test]
    async fn rest_opened_while_waiting_blocks_departing_call() {
        let timer = ManualTimer::yielding();
        let budget = Arc::new(DailyBudget::new(TestWall::at(MIDDAY)));
        let pace = Pace::with_budget(budget, timer);
        let first = pace.acquire(LONG).await.unwrap();
        let waiting = pace.acquire(LONG);
        let refusal = async { pace.rest(Some(s(120))) };
        let (second, rest) = tokio::join!(waiting, refusal);
        assert_eq!(rest, s(120));
        assert_eq!(second.err(), Some(EuLawError::RateLimited { retry_after: Some(ms(119_500)) }));
        drop(first);
    }
}
