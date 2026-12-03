//! Aides communes aux tests de l'adapter (compilées sous `cfg(test)` seulement).
//!
//! `ClosedPort` : une adresse locale qui refuse la connexion, sur les trois systèmes de la CI.
//! `Capture` et `capture_at` : le journal `tracing` capté en mémoire.

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

#[cfg(not(target_os = "macos"))]
use tokio::net::TcpSocket;
use tracing_subscriber::fmt::MakeWriter;

/// Adresse de boucle locale où personne n'écoute : toute connexion y est refusée
/// (`ECONNREFUSED`) sur Linux, macOS et Windows, sans course de réattribution de port éphémère.
///
/// - Sous Linux et Windows : un `TcpSocket` est lié à `127.0.0.1:0` sans `listen` et gardé ouvert
///   pendant tout le test. Le noyau refuse toute connexion (`ECONNREFUSED`) et interdit à tout
///   autre processus de prendre ce port (`AddrInUse`), ce qui évite la course avérée sur
///   `ubuntu-24.04` (PR #142) tout en restant dans la plage locale WSL2 en réseau miroir.
/// - Sous macOS : un socket lié sans `listen` ne répond pas par un refus (délai d'attente, CI
///   macos-15, plan 2d) ; le port privilégié `127.0.0.1:9` (`< 1024`, hors plage éphémère, même
///   port que `HTTP_PROXY` en CI) refuse la connexion sans course possible avec `bind("127.0.0.1:0")`.
///
/// À garder en vie pendant tout l'appel testé : sa fermeture libérerait le port réservé.
pub(crate) struct ClosedPort {
    #[cfg(not(target_os = "macos"))]
    _socket: TcpSocket,
    addr: SocketAddr,
}

impl ClosedPort {
    /// Réserve un port fermé de la boucle locale (ou `127.0.0.1:9` sous macOS).
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn new() -> Self {
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let addr = socket.local_addr().unwrap();
        Self { _socket: socket, addr }
    }

    /// Adresse locale fermée hors plage éphémère sous macOS (`127.0.0.1:9`).
    #[cfg(target_os = "macos")]
    pub(crate) fn new() -> Self {
        Self { addr: SocketAddr::from(([127, 0, 0, 1], 9)) }
    }

    /// Adresse du port fermé.
    pub(crate) fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// URI de base `http://127.0.0.1:port`, sans barre finale.
    pub(crate) fn uri(&self) -> String {
        format!("http://{}", self.addr)
    }
}

/// Journal `tracing` capté en mémoire.
#[derive(Clone, Default)]
pub(crate) struct Capture {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl Capture {
    /// Tout ce qui a été journalisé jusqu'ici.
    pub(crate) fn text(&self) -> String {
        io::Write::flush(&mut self.clone()).unwrap();
        String::from_utf8(self.bytes.lock().unwrap().clone()).unwrap()
    }
}

impl io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl MakeWriter<'_> for Capture {
    type Writer = Capture;

    fn make_writer(&self) -> Self::Writer {
        self.clone()
    }
}

/// Abonné local au thread courant (le runtime des tests est mono-fil), à garder en vie pendant
/// tout l'appel testé.
pub(crate) fn capture_at(level: tracing::Level) -> (Capture, tracing::subscriber::DefaultGuard) {
    let capture = Capture::default();
    let subscriber =
        tracing_subscriber::fmt().with_writer(capture.clone()).with_max_level(level).finish();
    (capture, tracing::subscriber::set_default(subscriber))
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;

    #[cfg(not(target_os = "macos"))]
    use tokio::net::TcpListener;
    use tokio::net::TcpStream;

    use super::ClosedPort;

    #[tokio::test]
    async fn closed_port_refuses_connections() {
        let closed = ClosedPort::new();
        let error = TcpStream::connect(closed.addr()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ConnectionRefused);
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn closed_port_cannot_be_taken_by_another_listener() {
        let closed = ClosedPort::new();
        let error = TcpListener::bind(closed.addr()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AddrInUse);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn closed_port_is_outside_ephemeral_range() {
        let closed = ClosedPort::new();
        assert!(closed.addr().port() < 1024);
    }

    #[test]
    fn uri_is_http_on_loopback_without_trailing_slash() {
        let closed = ClosedPort::new();
        assert_eq!(closed.uri(), format!("http://127.0.0.1:{}", closed.addr().port()));
    }
}
