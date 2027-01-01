//! Core domain types shared by every Imperator crate.
//!
//! This crate provides the shared user-access, charset, FTN-address, and timestamp primitives:
//!
//! - [`access`]: privilege/class/key data and Maximus ACS evaluation.
//! - [`charset`]: CP437/CP850/Latin-1/UTF-8 conversion and FTN `CHRS` support.
//! - [`ftn_address`]: complete, partial, and wildcard FTN addresses.
//! - [`syslog`]: the Maximus-compatible system log (`MAX.LOG`) writer.
//! - [`timestamp`]: DOS stamps and FTS-0001 dates.
//! - `telemetry` (feature `subscriber`): tracing subscriber setup for binaries.
//!
//! # Error and logging conventions
//!
//! - Library crates define `thiserror` error enums per module; binaries use `anyhow`.
//! - Diagnostics go through `tracing`. Only binaries install a subscriber
//!   (`telemetry::init`); libraries never do.
//! - The Maximus-format system log is a separate sink ([`syslog::SysLog`]) because its format is a
//!   compatibility contract with Maximus log analysers.

pub mod access;
pub mod charset;
pub mod ftn_address;
pub mod process;
pub mod syslog;
pub mod telnet;
pub mod timestamp;

/// Default system directory for command-line tools, relative to their working directory.
pub const DEFAULT_SYSTEM_DIRECTORY: &str = "data";

#[cfg(feature = "subscriber")]
pub mod telemetry;
