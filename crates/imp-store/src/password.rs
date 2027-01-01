//! Password hashes: argon2id for Imperator and compatibility with Maximus's unsalted MD5 digests.
//!
//! Argon2id passwords are case-sensitive. For Maximus MD5 verification only, ASCII letters are
//! folded to lower case; stored legacy digests are wrapped in salted Argon2id at import or
//! database open, and a successful login upgrades the exact supplied password to Argon2id.
//!
//! Stored forms (the `users.password` column):
//!
//! - `$argon2id$...` is a PHC string. All Imperator-created and upgraded passwords use this form.
//! - `md5-argon2id:$argon2id$...` is Argon2id applied to a Maximus digest, protecting legacy
//!   credentials until a successful login upgrades them to a hash of the supplied password.
//! - `md5:<32 hex digits>` is an unprotected Maximus digest (`_usr.bits & 0x40`) of the
//!   lower-cased password's CP437 bytes. It is accepted only as migration input.
//!
//! Maximus plaintext passwords are never stored: the importer hashes them with
//! [`PasswordHash::hash`].

use std::fmt;

use argon2::Argon2;
use argon2::password_hash::phc;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use imp_core::charset::{Charset, ControlMode};
use md5::{Digest, Md5};

use crate::error::{Error, Result};

const MD5_PREFIX: &str = "md5:";
const PROTECTED_MD5_PREFIX: &str = "md5-argon2id:";

/// A stored password hash.
#[derive(Clone, PartialEq, Eq)]
pub enum PasswordHash {
    /// An argon2id PHC string.
    Argon2id(String),
    /// A Maximus unsalted MD5 digest of the lower-cased password.
    LegacyMd5([u8; 16]),
    /// An Argon2id hash of a Maximus MD5 digest, used until the next successful login.
    ProtectedLegacyMd5(String),
}

/// The result of checking a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verification {
    /// The password matches and the hash is current.
    Match,
    /// The password matches a legacy hash. The payload is a fresh argon2id hash that should
    /// replace the stored one.
    Upgraded(PasswordHash),
    /// The password does not match.
    Mismatch,
}

impl Verification {
    /// Whether the password matched.
    #[must_use]
    pub fn is_match(&self) -> bool {
        !matches!(self, Self::Mismatch)
    }
}

impl PasswordHash {
    /// Hashes `password` with argon2id and a random salt.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Password`] if hashing fails (for example, no OS randomness).
    pub fn hash(password: &str) -> Result<Self> {
        let hash: phc::PasswordHash = Argon2::default()
            .hash_password(password.as_bytes())
            .map_err(|e| Error::Password(e.to_string()))?;
        Ok(Self::Argon2id(hash.to_string()))
    }

    /// Wraps a raw Maximus MD5 digest.
    #[must_use]
    pub fn legacy_md5(digest: [u8; 16]) -> Self {
        Self::LegacyMd5(digest)
    }

    /// Whether this is a legacy hash that the next successful login will upgrade.
    #[must_use]
    pub fn is_legacy(&self) -> bool {
        matches!(self, Self::LegacyMd5(_) | Self::ProtectedLegacyMd5(_))
    }

    /// Adds a unique Argon2id salt and work factor to a legacy digest without changing its
    /// password semantics. Repeated calls leave already-protected hashes unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Password`] if hashing fails.
    pub(crate) fn harden_legacy(&self) -> Result<Self> {
        match self {
            Self::LegacyMd5(digest) => {
                let hash = hash_bytes(digest)?;
                Ok(Self::ProtectedLegacyMd5(hash))
            }
            Self::Argon2id(_) | Self::ProtectedLegacyMd5(_) => Ok(self.clone()),
        }
    }

    /// Checks `password` against this hash.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Password`] if a stored argon2id string is malformed, or if producing
    /// the upgraded hash fails.
    pub fn verify(&self, password: &str) -> Result<Verification> {
        match self {
            Self::Argon2id(phc_string) => {
                let parsed = phc::PasswordHash::new(phc_string)
                    .map_err(|e| Error::Password(e.to_string()))?;
                Ok(
                    if Argon2::default()
                        .verify_password(password.as_bytes(), &parsed)
                        .is_ok()
                    {
                        Verification::Match
                    } else {
                        Verification::Mismatch
                    },
                )
            }
            Self::LegacyMd5(stored) => {
                // Maximus hashed the CP437 bytes the user typed.
                let Some(digest) = legacy_digest(password) else {
                    return Ok(Verification::Mismatch);
                };
                if constant_time_eq(&digest, stored) {
                    Ok(Verification::Upgraded(Self::hash(password)?))
                } else {
                    Ok(Verification::Mismatch)
                }
            }
            Self::ProtectedLegacyMd5(phc_string) => {
                let Some(digest) = legacy_digest(password) else {
                    return Ok(Verification::Mismatch);
                };
                let parsed = phc::PasswordHash::new(phc_string)
                    .map_err(|e| Error::Password(e.to_string()))?;
                if Argon2::default().verify_password(&digest, &parsed).is_ok() {
                    Ok(Verification::Upgraded(Self::hash(password)?))
                } else {
                    Ok(Verification::Mismatch)
                }
            }
        }
    }

    /// The form stored in the `users.password` column.
    #[must_use]
    pub fn to_stored(&self) -> String {
        match self {
            Self::Argon2id(phc_string) => phc_string.clone(),
            Self::ProtectedLegacyMd5(phc_string) => {
                format!("{PROTECTED_MD5_PREFIX}{phc_string}")
            }
            Self::LegacyMd5(digest) => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                let mut out = String::from(MD5_PREFIX);
                for byte in digest {
                    out.push(char::from(HEX[usize::from(byte >> 4)]));
                    out.push(char::from(HEX[usize::from(byte & 0x0f)]));
                }
                out
            }
        }
    }

    /// Parses the stored form.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Password`] if `stored` is not a recognised form.
    pub fn from_stored(stored: &str) -> Result<Self> {
        if let Some(phc_string) = stored.strip_prefix(PROTECTED_MD5_PREFIX) {
            phc::PasswordHash::new(phc_string).map_err(|e| Error::Password(e.to_string()))?;
            return Ok(Self::ProtectedLegacyMd5(phc_string.to_owned()));
        }
        if let Some(hex) = stored.strip_prefix(MD5_PREFIX) {
            return parse_hex16(hex)
                .map(Self::LegacyMd5)
                .ok_or_else(|| Error::Password("malformed legacy MD5 hash".into()));
        }
        if stored.starts_with("$argon2id$") {
            phc::PasswordHash::new(stored).map_err(|e| Error::Password(e.to_string()))?;
            return Ok(Self::Argon2id(stored.to_owned()));
        }
        Err(Error::Password("unrecognised password hash format".into()))
    }
}

impl fmt::Debug for PasswordHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Argon2id(_) => "PasswordHash::Argon2id(<redacted>)",
            Self::LegacyMd5(_) => "PasswordHash::LegacyMd5(<redacted>)",
            Self::ProtectedLegacyMd5(_) => "PasswordHash::ProtectedLegacyMd5(<redacted>)",
        })
    }
}

fn hash_bytes(bytes: &[u8]) -> Result<String> {
    let hash: phc::PasswordHash = Argon2::default()
        .hash_password(bytes)
        .map_err(|e| Error::Password(e.to_string()))?;
    Ok(hash.to_string())
}

fn legacy_digest(password: &str) -> Option<[u8; 16]> {
    let bytes = Charset::Cp437
        .encode(&password.to_ascii_lowercase(), ControlMode::Text)
        .ok()?;
    Some(Md5::digest(&bytes).into())
}

fn constant_time_eq(a: &[u8; 16], b: &[u8; 16]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn parse_hex16(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}
