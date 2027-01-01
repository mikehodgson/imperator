//! `reader.ctl` offline-reader (QWK) settings.

use crate::{ConfigItem, Diagnostic, SectionKind, Severity, SourceLocation, SystemConfig, Token};

/// Maximum length of the QWK packet name; Maximus truncates longer names.
pub const MAX_PACKET_NAME: usize = 8;

/// Settings from the `Reader` section.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReaderSettings {
    /// `Archivers`: path of the archiver definitions (normally `compress.cfg`).
    pub archivers: Option<String>,
    /// `Packet Name`: base name of QWK packets, at most eight characters.
    pub packet_name: Option<String>,
    /// `Work Directory`: scratch directory for packing and unpacking.
    pub work_directory: Option<String>,
    /// `Phone Number`: phone number written into the QWK control file.
    pub phone_number: Option<String>,
    /// `Max Messages`: most messages in one downloaded packet.
    pub max_messages: Option<u16>,
    /// Warnings, such as a truncated packet name.
    pub diagnostics: Vec<Diagnostic>,
}

impl ReaderSettings {
    /// Parses the `Reader` section of a loaded control file.
    ///
    /// # Errors
    ///
    /// Returns a located error when a setting has no value or `Max Messages` is not a number.
    pub fn parse(config: &SystemConfig) -> Result<Self, Diagnostic> {
        let mut settings = Self::default();
        for item in &config.items {
            let ConfigItem::Section(section) = item else {
                continue;
            };
            if section.kind != SectionKind::Reader {
                continue;
            }
            for directive in &section.directives {
                let keyword = &directive.keyword;
                let arguments = directive.arguments.as_slice();
                let location = &keyword.location;
                match keyword.text.to_ascii_lowercase().as_str() {
                    "archivers" => settings.archivers = Some(value(location, arguments, 0)?),
                    "packet" => {
                        let mut name = value(location, arguments, 1)?;
                        if name.chars().count() > MAX_PACKET_NAME {
                            settings.diagnostics.push(Diagnostic {
                                location: location.clone(),
                                severity: Severity::Warning,
                                message: format!(
                                    "packet name `{name}` is longer than {MAX_PACKET_NAME} characters and is truncated"
                                ),
                            });
                            name = name.chars().take(MAX_PACKET_NAME).collect();
                        }
                        settings.packet_name = Some(name);
                    }
                    "work" => settings.work_directory = Some(value(location, arguments, 1)?),
                    "phone" => {
                        value(location, arguments, 1)?;
                        settings.phone_number = Some(joined(&arguments[1..]));
                    }
                    "max" => {
                        let count = value(location, arguments, 1)?;
                        let count = count.parse().map_err(|_| {
                            Diagnostic::error(
                                location.clone(),
                                format!("Max Messages must be a number, not `{count}`"),
                            )
                        })?;
                        settings.max_messages = Some(count);
                    }
                    _ => {}
                }
            }
        }
        Ok(settings)
    }
}

/// Returns argument `index`, which follows any second keyword word such as `Name` in
/// `Packet Name`.
fn value(
    location: &SourceLocation,
    arguments: &[Token],
    index: usize,
) -> Result<String, Diagnostic> {
    arguments
        .get(index)
        .map(|token| token.text.clone())
        .ok_or_else(|| Diagnostic::error(location.clone(), "reader setting requires a value"))
}

fn joined(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}
