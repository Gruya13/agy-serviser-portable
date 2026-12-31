//! Zajedničko jezgro za AGY Serviser v2 (CLI i budući GUI).
//!
//! Implementira `PROTOCOL_V2` ugovor usklađen sa `TK-002` identitetom uređaja:
//! - Zero-Secret javna konfiguracija za Read-Only USB (`SEC-01`, `SEC-02`)
//! - LAN UDP discovery i fail-closed provera `production`/`staging` kanala (`SEC-06`)
//! - `TK-002` hardverski otisak (svih 8 komponenti, bez SN diska)
//! - Device-Code Pairing sa `session_token`-om isključivo u RAM-u (zeroize)
//! - WebSocket klijent sa `seq` praćenjem, `resume` reconnect-om i idempotentnim alatima (`RES-01`)
//! - Hibridni Tool Executor sa hard-block filterom (`SEC-05`) i offline export modom (`OFF-01`)

pub mod config;
pub mod discovery;
pub mod error;
pub mod hardware;
pub mod health;
pub mod offline;
pub mod pairing;
pub mod protocol;
pub mod tools;
pub mod ws_client;

pub use config::{Channel, ChannelConfig, V2Config};
pub use error::{CoreError, Result};
pub use protocol::{CLIENT_SYSTEM, PROTOCOL_VERSION};
