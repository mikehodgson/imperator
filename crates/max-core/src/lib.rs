//! Core domain types shared by every Maximus v4 crate.
//!
//! This crate will grow to hold users, privilege/class/keys, ACS evaluation, FTN addresses, DOS
//! timestamps, and CP437 tables. It currently provides:
//!
//! - [`syslog`]: the v3-compatible system log (`MAX.LOG`) writer.
//! - `telemetry` (feature `subscriber`): tracing subscriber setup for binaries.
//!
//! # Error and logging conventions
//!
//! - Library crates define `thiserror` error enums per module; binaries use `anyhow`.
//! - Diagnostics go through `tracing`. Only binaries install a subscriber
//!   (`telemetry::init`); libraries never do.
//! - The v3-format system log is a separate sink ([`syslog::SysLog`]) because its format is a
//!   compatibility contract with v3 log analysers.

pub mod syslog;

#[cfg(feature = "subscriber")]
pub mod telemetry;
