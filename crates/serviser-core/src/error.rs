use thiserror::Error;

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Greška konfiguracije: {0}")]
    Config(String),

    #[error("Zero-Secret bezbednosna povreda u konfiguraciji: {0}")]
    SecretInConfig(String),

    #[error("Fail-closed blokada kanala ({expected} vs {actual}): {reason}")]
    EnvironmentMismatch {
        expected: String,
        actual: String,
        reason: String,
    },

    #[error("Autentifikacija odbijena (HTTP {status}): {reason}")]
    Unauthorized { status: u16, reason: String },

    #[error("Uređaj/sesija van dozvoljenog opsega (HTTP {status}): {reason}")]
    ScopeViolation { status: u16, reason: String },

    #[error("Server nije dostupan: {0}")]
    Unreachable(String),

    #[error("HTTP greška ({status}): {message}")]
    Http { status: u16, message: String },

    #[error("Mrežna greška: {0}")]
    Network(#[from] reqwest::Error),

    #[error("WebSocket greška: {0}")]
    WebSocket(String),

    #[error("Neispravan format ugovora / JSON: {0}")]
    Protocol(String),

    #[error("Pairing nije uspeo ({status}): {reason}")]
    PairingFailed { status: String, reason: String },

    #[error("Pairing zahtev je istekao")]
    PairingExpired,

    #[error("Komanda je blokirana bezbednosnom politikom: {0}")]
    CommandBlocked(String),

    #[error("I/O greška: {0}")]
    Io(#[from] std::io::Error),
}
