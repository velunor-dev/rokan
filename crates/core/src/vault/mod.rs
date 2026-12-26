//! Persistent formats have independent version numbers.
//! - backup::VERSION identifies the ROKANBAK container and its authenticated header.
//! - Envelope byte 0x01 identifies the cipher, nonce and tag layout.
//! - envelope::FORMAT_VERSION binds encrypted fields to their record through AAD.
//! - store::schema::VERSION identifies the exact SQLite schema (user_version).
//! - slots::VERSION covers the key slot list. password::SLOT_VERSION covers
//!   the password slot and its root key wrapping parameters.
//! - restore::MARKER_VERSION governs staged restore state across restarts.

pub mod backup;
pub mod envelope;
pub mod kdf;
pub mod keychain;
pub mod open;
pub mod password;
pub mod recovery;
pub mod restore;
pub mod secrets;
pub mod slots;
