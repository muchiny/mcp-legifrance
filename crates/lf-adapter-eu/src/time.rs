//! Horloge monotone et attente de l'adapter (`Timer`), scellée au crate.

use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
    time::Duration,
};

/// Temps monotone et attente de l'adapter (rend déterministes les tests du débit).
pub trait Timer: Send + Sync + 'static {
    /// Temps écoulé depuis l'origine de ce minuteur.
    fn now(&self) -> Duration;

    /// Attend `duration`.
    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send;
}

/// Minuteur de production, fondé sur `tokio::time`.
#[derive(Debug, Clone, Copy)]
pub struct TokioTimer {
    origin: tokio::time::Instant,
}

impl TokioTimer {
    /// Minuteur dont l'origine est l'instant présent.
    pub(crate) fn start() -> Self {
        Self { origin: tokio::time::Instant::now() }
    }
}

impl Timer for TokioTimer {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(duration)
    }
}

/// Course entre un travail et une limite : `Some(résultat)` si le travail finit le premier,
/// `None` si la limite tombe avant lui.
pub(crate) async fn within<R>(
    work: impl Future<Output = R>,
    limit: impl Future<Output = ()>,
) -> Option<R> {
    let mut work = pin!(work);
    let mut limit = pin!(limit);
    poll_fn(|cx| match work.as_mut().poll(cx) {
        Poll::Ready(value) => Poll::Ready(Some(value)),
        Poll::Pending => limit.as_mut().poll(cx).map(|()| None),
    })
    .await
}

#[cfg(test)]
pub(crate) use doubles::ManualTimer;

#[cfg(test)]
mod doubles {
    use std::{
        future::{Future, pending},
        sync::{
            Arc, Mutex,
            atomic::{AtomicU64, Ordering},
        },
        time::Duration,
    };

    use super::Timer;

    /// Minuteur manuel ; les clones partagent le même temps et le même relevé d'attentes.
    #[derive(Debug, Clone, Default)]
    pub(crate) struct ManualTimer {
        nanos: Arc<AtomicU64>,
        sleeps: Arc<Mutex<Vec<Duration>>>,
        hold_from: Option<Duration>,
        yields: bool,
    }

    impl ManualTimer {
        pub(crate) fn holding(from: Duration) -> Self {
            Self { hold_from: Some(from), ..Self::default() }
        }

        pub(crate) fn yielding() -> Self {
            Self { yields: true, ..Self::default() }
        }

        pub(crate) fn advance(&self, by: Duration) {
            self.nanos.fetch_add(u64::try_from(by.as_nanos()).unwrap(), Ordering::SeqCst);
        }

        pub(crate) fn sleeps(&self) -> Vec<Duration> {
            self.sleeps.lock().unwrap().clone()
        }
    }

    impl Timer for ManualTimer {
        fn now(&self) -> Duration {
            Duration::from_nanos(self.nanos.load(Ordering::SeqCst))
        }

        fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send {
            let timer = self.clone();
            let held = self.hold_from.is_some_and(|from| duration >= from);
            let yields = self.yields;
            async move {
                if held {
                    pending::<()>().await;
                }
                if yields {
                    tokio::task::yield_now().await;
                }
                timer.sleeps.lock().unwrap().push(duration);
                timer.advance(duration);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::{pending, ready};

    use pretty_assertions::assert_eq;

    use super::*;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[tokio::test]
    async fn within_prefers_ready_work_and_enforces_limit() {
        let timer = ManualTimer::default();
        assert_eq!(within(ready(7), timer.sleep(ms(30))).await, Some(7));
        assert_eq!((timer.now(), timer.sleeps()), (ms(0), Vec::new()));

        assert_eq!(within(pending::<u8>(), timer.sleep(ms(30))).await, None);
        assert_eq!((timer.now(), timer.sleeps()), (ms(30), vec![ms(30)]));

        let holding = ManualTimer::holding(ms(1_000));
        assert_eq!(within(holding.sleep(ms(1_000)), holding.sleep(ms(500))).await, None);
        assert_eq!(holding.now(), ms(500));
    }

    #[tokio::test(start_paused = true)]
    async fn tokio_timer_tracks_elapsed_time() {
        let timer = TokioTimer::start();
        assert_eq!(timer.now(), ms(0));
        timer.sleep(ms(250)).await;
        assert_eq!(timer.now(), ms(250));
    }
}
