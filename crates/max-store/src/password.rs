//! Password hashes: argon2id for v4, plus the unsalted MD5 digests that v3 could store.
//!
//! v3 compares passwords case-insensitively and lower-cases them before MD5 hashing, so v4
//! folds ASCII letters to lower case before hashing or verifying. Imported users therefore
//! keep logging in with whatever case they typed under v3.
//!
//! Stored forms (the `users.password` column):
//!
//! - `$argon2id$...` is a PHC string. All v4-created and upgraded passwords use this form.
//! - `md5:<32 hex digits>` is a v3 digest (`_usr.bits & 0x40`) of the lower-cased password's
//!   CP437 bytes. It is kept until the user's next successful login, which upgrades it. See
//!   [`Verification::Upgraded`].
//!
//! v3 plaintext passwords are never stored: the importer hashes them with
//! [`PasswordHash::hash`].

use std::fmt;

use argon2::Argon2;
use argon2::password_hash::phc;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use max_core::charset::{Charset, ControlMode};
use md5::{Digest, Md5};

use crate::error::{Error, Result};

const MD5_PREFIX: &str = "md5:";

/// A stored password hash.
#[derive(Clone, PartialEq, Eq)]
pub enum PasswordHash {
    /// An argon2id PHC string.
    Argon2id(String),
    /// A v3 unsalted MD5 digest of the lower-cased password.
    LegacyMd5([u8; 16]),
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
            .hash_password(normalize(password).as_bytes())
            .map_err(|e| Error::Password(e.to_string()))?;
        Ok(Self::Argon2id(hash.to_string()))
    }

    /// Wraps a raw v3 MD5 digest.
    #[must_use]
    pub fn legacy_md5(digest: [u8; 16]) -> Self {
        Self::LegacyMd5(digest)
    }

    /// Whether this is a legacy hash that the next successful login will upgrade.
    #[must_use]
    pub fn is_legacy(&self) -> bool {
        matches!(self, Self::LegacyMd5(_))
    }

    /// Checks `password` against this hash.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Password`] if a stored argon2id string is malformed, or if producing
    /// the upgraded hash fails.
    pub fn verify(&self, password: &str) -> Result<Verification> {
        let password = normalize(password);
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
                // v3 hashed the CP437 bytes the user typed.
                let Ok(bytes) = Charset::Cp437.encode(&password, ControlMode::Text) else {
                    return Ok(Verification::Mismatch);
                };
                let digest: [u8; 16] = Md5::digest(&bytes).into();
                if constant_time_eq(&digest, stored) {
                    Ok(Verification::Upgraded(Self::hash(&password)?))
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
        })
    }
}

/// v3 passwords are case-insensitive: fold ASCII letters before hashing.
fn normalize(password: &str) -> String {
    password.to_ascii_lowercase()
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
