//! Aides de test partagées entre `http.rs`, `pace.rs`, `cellar.rs`, `hudoc.rs` et `eu_law.rs`.

use std::{
    fs,
    io::{self, Write},
    net::TcpListener,
    path::Path,
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicI64, Ordering},
    },
};

use chrono::{DateTime, Utc};
use flate2::{Compression, write::GzEncoder};
use lf_application::ports::Clock;
use lf_domain::date::CivilDate;
use tokio::{io::AsyncWriteExt, net::TcpListener as AsyncTcpListener};

/// Midi UTC le 2026-11-15 (jour 20 772).
pub(crate) const MIDDAY: i64 = 1_794_744_000;

/// Horloge murale réglable pour les tests du budget journalier.
#[derive(Debug, Clone)]
pub(crate) struct TestWall(Arc<AtomicI64>);

impl TestWall {
    pub(crate) fn at(timestamp: i64) -> Self {
        Self(Arc::new(AtomicI64::new(timestamp)))
    }

    pub(crate) fn set(&self, timestamp: i64) {
        self.0.store(timestamp, Ordering::SeqCst);
    }
}

impl Clock for TestWall {
    fn now_utc(&self) -> DateTime<Utc> {
        DateTime::from_timestamp(self.0.load(Ordering::SeqCst), 0).unwrap()
    }

    fn today_paris(&self) -> CivilDate {
        CivilDate::new(2026, 12, 8).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wall_and_journal_helpers_work() {
        assert_eq!(TestWall::at(MIDDAY).today_paris(), CivilDate::new(2026, 12, 8).unwrap());
        start_journal();
        tracing::debug!("eu-journal-probe");
        assert!(journal().contains("eu-journal-probe"));
        assert!(io::Write::flush(&mut JournalWriter).is_ok());
    }
}

static JOURNAL: Mutex<Vec<u8>> = Mutex::new(Vec::new());

#[derive(Clone, Copy)]
struct JournalWriter;

impl io::Write for JournalWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        JOURNAL.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for JournalWriter {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        *self
    }
}

/// Installe une seule fois l'abonné `TRACE` et vide le tampon partagé.
pub(crate) fn start_journal() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_writer(JournalWriter)
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
    });
    JOURNAL.lock().unwrap().clear();
}

/// Lit et vide les événements capturés depuis [`start_journal`].
pub(crate) fn journal() -> String {
    String::from_utf8(std::mem::take(&mut *JOURNAL.lock().unwrap())).unwrap()
}

/// Lit une fixture réelle enregistrée sous `tests/fixtures/`.
pub(crate) fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    fs::read(path).unwrap()
}

/// Compresse `plain` en gzip (niveau rapide).
pub(crate) fn gzip(plain: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

/// Port local réservé puis libéré (refuse toute connexion).
pub(crate) struct ClosedPort {
    uri: String,
}

impl ClosedPort {
    pub(crate) fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        Self { uri: format!("http://{addr}") }
    }

    pub(crate) fn uri(&self) -> &str {
        &self.uri
    }
}

/// Serveur TCP brut qui écrit `response` puis ferme la connexion.
pub(crate) async fn raw_server(response: &'static [u8]) -> String {
    let listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let _ = socket.write_all(response).await;
        let _ = socket.shutdown().await;
    });
    format!("http://{addr}")
}
