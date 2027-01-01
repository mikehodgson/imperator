//! `protocol.ctl` external protocol definitions.
//!
//! Imperator offers each external protocol alongside its built-in ones, running the program with the
//! caller's connection handed over as a socket handle or bridged to stdin/stdout (see
//! [`ProtocolIo`]). Definitions that Imperator could never run successfully produce warnings.

use crate::{
    ConfigItem, Diagnostic, Directive, SectionKind, Severity, SourceLocation, SystemConfig, Token,
};

/// Maximum number of external protocols Maximus accepts.
pub const MAX_EXTERNAL_PROTOCOLS: usize = 16;

/// A `Type` flag of an external protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolType {
    /// Sends several files per session (`Type Batch`).
    Batch,
    /// Transfers in both directions at once (`Type Bi`).
    Bidirectional,
    /// Uses an Opus-style control file (`Type Opus`).
    Opus,
    /// Reports the result through the errorlevel (`Type Errorlevel`).
    Errorlevel,
}

/// How an external protocol program reaches the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolIo {
    /// The command line uses `%P` or `%p`, which Imperator expands to an inheritable socket handle
    /// (as Maximus did on Windows NT). Socket-mode drivers such as SEXYZ use this.
    Socket,
    /// The program talks to the caller through its standard input and output.
    Stdio,
}

/// One `Protocol` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalProtocol {
    /// Protocol name from the `Protocol` line.
    pub name: String,
    /// `Type` flags in file order.
    pub types: Vec<ProtocolType>,
    /// `LogFile` path template.
    pub log_file: Option<String>,
    /// `ControlFile` path template.
    pub control_file: Option<String>,
    /// `DownloadCmd` command template.
    pub download_command: Option<String>,
    /// `UploadCmd` command template.
    pub upload_command: Option<String>,
    /// `DownloadString` control-file line template.
    pub download_string: Option<String>,
    /// `UploadString` control-file line template.
    pub upload_string: Option<String>,
    /// `DownloadKeyword` log keyword.
    pub download_keyword: Option<String>,
    /// `UploadKeyword` log keyword.
    pub upload_keyword: Option<String>,
    /// `FilenameWord`: file-name position in the log line, counting the keyword as word 0.
    pub filename_word: Option<u16>,
    /// `DescriptWord`: first description word, counting the keyword as word 1 (`0` = none).
    pub description_word: Option<u16>,
    /// Location of the `Protocol` line.
    pub location: SourceLocation,
}

impl ExternalProtocol {
    /// Whether the block has the given `Type` flag.
    pub fn has_type(&self, kind: ProtocolType) -> bool {
        self.types.contains(&kind)
    }

    /// How the program for the given direction reaches the caller, or `None` when the
    /// protocol has no command for that direction.
    pub fn io(&self, upload: bool) -> Option<ProtocolIo> {
        let command = if upload {
            self.upload_command.as_deref()
        } else {
            self.download_command.as_deref()
        };
        command.map(|command| {
            if uses_port_token(command) {
                ProtocolIo::Socket
            } else {
                ProtocolIo::Stdio
            }
        })
    }
}

/// Whether a Maximus `%` template contains a `%p` or `%P` token (not `%%P`).
fn uses_port_token(template: &str) -> bool {
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c == '%' && matches!(chars.next(), Some('p' | 'P')) {
            return true;
        }
    }
    false
}

/// External protocols parsed from `protocol.ctl`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtocolDefinitions {
    /// Protocols in file order.
    pub protocols: Vec<ExternalProtocol>,
    /// Warnings for definitions Imperator cannot run, plus any limit warnings.
    pub diagnostics: Vec<Diagnostic>,
}

impl ProtocolDefinitions {
    /// Parses every `Protocol` section.
    ///
    /// # Errors
    ///
    /// Returns a located error for a missing name, an unknown `Type`, or a non-numeric word
    /// index.
    pub fn parse(config: &SystemConfig) -> Result<Self, Diagnostic> {
        let mut definitions = Self::default();
        for item in &config.items {
            let ConfigItem::Section(section) = item else {
                continue;
            };
            if section.kind != SectionKind::Protocol {
                continue;
            }
            let protocol = parse_protocol(&section.header, &section.directives)?;
            if definitions.protocols.len() == MAX_EXTERNAL_PROTOCOLS {
                definitions.diagnostics.push(warning(
                    &protocol.location,
                    format!("more than {MAX_EXTERNAL_PROTOCOLS} external protocols"),
                ));
            }
            check_usable(&protocol, &mut definitions.diagnostics);
            definitions.protocols.push(protocol);
        }
        Ok(definitions)
    }
}

fn check_usable(protocol: &ExternalProtocol, diagnostics: &mut Vec<Diagnostic>) {
    let name = &protocol.name;
    if protocol.download_command.is_none() && protocol.upload_command.is_none() {
        diagnostics.push(warning(
            &protocol.location,
            format!("external protocol `{name}` has no DownloadCmd or UploadCmd"),
        ));
    }
    if protocol.log_file.is_none() {
        diagnostics.push(warning(
            &protocol.location,
            format!(
                "external protocol `{name}` has no LogFile, so transfers can never be confirmed"
            ),
        ));
    }
    let wants_control_file = protocol.has_type(ProtocolType::Opus)
        || [&protocol.download_string, &protocol.upload_string]
            .into_iter()
            .flatten()
            .any(|line| !line.is_empty());
    if wants_control_file && protocol.control_file.is_none() {
        diagnostics.push(warning(
            &protocol.location,
            format!("external protocol `{name}` writes control lines but has no ControlFile"),
        ));
    }
}

fn warning(location: &SourceLocation, message: String) -> Diagnostic {
    Diagnostic {
        location: location.clone(),
        severity: Severity::Warning,
        message,
    }
}

fn parse_protocol(header: &Directive, body: &[Directive]) -> Result<ExternalProtocol, Diagnostic> {
    if header.arguments.is_empty() {
        return Err(Diagnostic::error(
            header.keyword.location.clone(),
            "Protocol requires a name",
        ));
    }
    let mut protocol = ExternalProtocol {
        name: joined(&header.arguments),
        types: Vec::new(),
        log_file: None,
        control_file: None,
        download_command: None,
        upload_command: None,
        download_string: None,
        upload_string: None,
        download_keyword: None,
        upload_keyword: None,
        filename_word: None,
        description_word: None,
        location: header.keyword.location.clone(),
    };
    for directive in body {
        let keyword = directive.keyword.text.to_ascii_lowercase();
        let value = joined(&directive.arguments);
        let first = directive.arguments.first().map(|token| token.text.clone());
        match keyword.as_str() {
            "type" => protocol.types.push(protocol_type(directive)?),
            "logfile" => protocol.log_file = first,
            "controlfile" => protocol.control_file = first,
            "downloadcmd" => {
                protocol.download_command = Some(command_template(&directive.arguments));
            }
            "uploadcmd" => protocol.upload_command = Some(command_template(&directive.arguments)),
            "downloadstring" => protocol.download_string = Some(value),
            "uploadstring" => protocol.upload_string = Some(value),
            "downloadkeyword" => protocol.download_keyword = Some(value),
            "uploadkeyword" => protocol.upload_keyword = Some(value),
            "filenameword" => protocol.filename_word = Some(word_index(directive)?),
            "descriptword" => protocol.description_word = Some(word_index(directive)?),
            _ => {}
        }
    }
    Ok(protocol)
}

fn protocol_type(directive: &Directive) -> Result<ProtocolType, Diagnostic> {
    let value = directive.arguments.first();
    match value
        .map(|token| token.text.to_ascii_lowercase())
        .as_deref()
    {
        Some("batch") => Ok(ProtocolType::Batch),
        Some("bi") => Ok(ProtocolType::Bidirectional),
        Some("opus") => Ok(ProtocolType::Opus),
        Some("errorlevel") => Ok(ProtocolType::Errorlevel),
        _ => Err(Diagnostic::error(
            value
                .map_or(&directive.keyword, |token| token)
                .location
                .clone(),
            "Type must be Batch, Bi, Opus, or Errorlevel",
        )),
    }
}

fn word_index(directive: &Directive) -> Result<u16, Diagnostic> {
    directive
        .arguments
        .first()
        .and_then(|token| token.text.parse().ok())
        .ok_or_else(|| {
            Diagnostic::error(
                directive.keyword.location.clone(),
                format!("{} requires a word number", directive.keyword.text),
            )
        })
}

fn joined(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn command_template(tokens: &[Token]) -> String {
    let mut command = String::new();
    let mut end = None;
    for token in tokens {
        if end.is_some_and(|end| end != token.location.column) {
            command.push(' ');
        }
        let quotes = if token.quoted {
            command.push('"');
            2
        } else {
            0
        };
        command.push_str(&token.text);
        if token.quoted {
            command.push('"');
        }
        end = Some(token.location.column + token.text.chars().count() + quotes);
    }
    command
}
