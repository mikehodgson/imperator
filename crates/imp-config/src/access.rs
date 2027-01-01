//! Semantic parser for Maximus `access.ctl` class definitions.

use imp_core::access::AccessEvaluator;

use crate::{
    ConfigItem, Diagnostic, Section, SectionKind, Severity, SourceLocation, SystemConfig, Token,
};

/// A Maximus access-class flag with its legacy bit value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessFlag {
    /// Permit uploading `.bbs`, `.gbs`, and `.rbs` files.
    UploadAny,
    /// Permit downloading hidden files or files missing from the file list.
    DownloadHidden,
    /// Show and permit downloading hidden files.
    ShowAllFiles,
    /// Show users hidden from the user list.
    ShowHidden,
    /// Hide all members of this class from the user list.
    Hide,
    /// Disconnect immediately after displaying the login file.
    Hangup,
    /// Bypass download-limit checks.
    NoFileLimit,
    /// Bypass time-limit checks.
    NoTimeLimit,
    /// Bypass both file and time limits.
    NoLimits,
}

impl AccessFlag {
    /// Returns the Maximus `CFLAGA_*` mask represented by this flag.
    pub const fn bits(self) -> u32 {
        match self {
            Self::UploadAny => 0x0000_0001,
            Self::DownloadHidden => 0x0000_0002,
            Self::ShowAllFiles => 0x0000_0004,
            Self::ShowHidden => 0x0000_0008,
            Self::Hide => 0x0000_0010,
            Self::Hangup => 0x0000_0020,
            Self::NoFileLimit => 0x0000_0040,
            Self::NoTimeLimit => 0x0000_0080,
            Self::NoLimits => 0x0000_00c0,
        }
    }
}

/// A typed set of general access-class flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AccessFlags(u32);

impl AccessFlags {
    /// Returns whether all bits represented by `flag` are set.
    pub const fn contains(self, flag: AccessFlag) -> bool {
        self.0 & flag.bits() == flag.bits()
    }

    /// Returns the Maximus-compatible bit mask.
    pub const fn bits(self) -> u32 {
        self.0
    }

    fn insert(&mut self, flag: AccessFlag) {
        self.0 |= flag.bits();
    }
}

/// A Maximus mail-class flag with its legacy bit value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailFlag {
    /// Show private messages regardless of recipient or author.
    ShowPrivate,
    /// Permit the external editor for remote users.
    Editor,
    /// Permit the external editor for local users.
    LocalEditor,
    /// Do not charge netmail against the user's allowance.
    NetFree,
    /// Permit sysop-level message-attribute overrides.
    MessageAttributeAny,
    /// Permit posting in read-only message areas.
    WriteReadOnly,
    /// Suppress the `^aREALNAME` kludge.
    NoRealName,
}

impl MailFlag {
    /// Returns the Maximus `CFLAGM_*` mask represented by this flag.
    pub const fn bits(self) -> u32 {
        match self {
            Self::ShowPrivate => 0x0100_0000,
            Self::Editor => 0x0200_0000,
            Self::LocalEditor => 0x0400_0000,
            Self::NetFree => 0x0800_0000,
            Self::MessageAttributeAny => 0x1000_0000,
            Self::WriteReadOnly => 0x4000_0000,
            Self::NoRealName => 0x8000_0000,
        }
    }
}

/// A typed set of mail-class flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MailFlags(u32);

impl MailFlags {
    /// Returns whether the flag is set.
    pub const fn contains(self, flag: MailFlag) -> bool {
        self.0 & flag.bits() == flag.bits()
    }

    /// Returns the Maximus-compatible bit mask.
    pub const fn bits(self) -> u32 {
        self.0
    }

    fn insert(&mut self, flag: MailFlag) {
        self.0 |= flag.bits();
    }
}

/// A parsed Maximus privilege class from `access.ctl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessClass {
    /// Class name used in ACS expressions.
    pub name: String,
    /// Human-readable description; defaults to the class name.
    pub description: String,
    /// Optional alias accepted as a class name.
    pub alias: Option<String>,
    /// Numeric privilege level.
    pub level: u16,
    /// Legacy key letter; defaults to the uppercased first class-name character.
    pub key: char,
    /// Per-call time allowance, in minutes.
    pub call_time_minutes: u16,
    /// Daily cumulative time allowance, in minutes.
    pub daily_time_minutes: u16,
    /// Maximum logons per day; `None` means unlimited.
    pub calls_per_day: Option<u16>,
    /// Minimum logon baud rate, rounded down to a multiple of 100 as in Maximus.
    pub minimum_logon_baud: u32,
    /// Minimum file-transfer baud rate, rounded down to a multiple of 100 as in Maximus.
    pub minimum_transfer_baud: u32,
    /// Daily download limit in kilobytes.
    pub file_limit_kilobytes: u32,
    /// Maximum files downloaded per day; `None` means unlimited.
    pub file_count_limit: Option<u32>,
    /// Required upload-to-download ratio.
    pub file_ratio: u16,
    /// Download allowance in kilobytes before the file ratio applies.
    pub free_ratio_kilobytes: u16,
    /// Time credit for uploads, as a percentage.
    pub upload_reward_percent: u16,
    /// Optional file shown at login.
    pub login_file: Option<String>,
    /// General access flags.
    pub access_flags: AccessFlags,
    /// Message-entry flags.
    pub mail_flags: MailFlags,
    /// User-defined 32-bit flags.
    pub user_flags: u32,
    /// Legacy privilege equivalent; `None` represents the Maximus `-1` sentinel.
    pub old_privilege: Option<i16>,
    /// Source location of the class declaration.
    pub location: SourceLocation,
}

/// Access classes and warnings parsed from an `access.ctl` control file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccessDefinitions {
    /// Classes in source order.
    pub classes: Vec<AccessClass>,
    /// Warnings for unrecognized flag values.
    pub diagnostics: Vec<Diagnostic>,
}

impl AccessDefinitions {
    /// Builds the runtime evaluator from the configured names, aliases, and levels.
    #[must_use]
    pub fn evaluator(&self) -> AccessEvaluator {
        AccessEvaluator::new(
            self.classes
                .iter()
                .map(|class| imp_core::access::AccessClass {
                    name: class.name.clone(),
                    aliases: class.alias.iter().cloned().collect(),
                    level: class.level,
                })
                .collect(),
        )
    }

    /// Parses access-class sections from a loaded control file.
    ///
    /// # Errors
    ///
    /// Returns a located error for an invalid class name, duplicate class name, or malformed
    /// class setting.
    pub fn parse(config: &SystemConfig) -> Result<Self, Diagnostic> {
        let mut definitions = Self::default();
        for item in &config.items {
            let ConfigItem::Section(section) = item else {
                continue;
            };
            if section.kind != SectionKind::Access {
                continue;
            }
            let class = parse_class(section, &mut definitions.diagnostics)?;
            if definitions
                .classes
                .iter()
                .any(|existing| existing.name.eq_ignore_ascii_case(&class.name))
            {
                return Err(Diagnostic::error(
                    section.header.arguments[0].location.clone(),
                    format!("duplicate access class `{}`", class.name),
                ));
            }
            for existing in &definitions.classes {
                if existing.level == class.level {
                    warn(
                        &mut definitions.diagnostics,
                        class.location.clone(),
                        format!(
                            "access class `{}` has the same privilege level as `{}` ({})",
                            class.name, existing.name, class.level
                        ),
                    );
                }
                if existing.key == class.key {
                    warn(
                        &mut definitions.diagnostics,
                        class.location.clone(),
                        format!(
                            "access class `{}` has the same privilege key as `{}` ({})",
                            class.name, existing.name, class.key
                        ),
                    );
                }
            }
            definitions.classes.push(class);
        }
        Ok(definitions)
    }
}

fn parse_class(
    section: &Section,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<AccessClass, Diagnostic> {
    let [name] = section.header.arguments.as_slice() else {
        return Err(Diagnostic::error(
            section.header.keyword.location.clone(),
            "Access section requires exactly one class name",
        ));
    };
    validate_class_name(name)?;
    let first =
        name.text.chars().next().ok_or_else(|| {
            Diagnostic::error(name.location.clone(), "class name must not be empty")
        })?;
    let mut class = default_class(name, first.to_ascii_uppercase(), section);

    for directive in &section.directives {
        parse_class_directive(&mut class, directive, diagnostics)?;
    }

    Ok(class)
}

fn default_class(name: &Token, key: char, section: &Section) -> AccessClass {
    AccessClass {
        name: name.text.clone(),
        description: name.text.clone(),
        alias: None,
        level: 10,
        key,
        call_time_minutes: 45,
        daily_time_minutes: 60,
        calls_per_day: None,
        minimum_logon_baud: 300,
        minimum_transfer_baud: 300,
        file_limit_kilobytes: 1000,
        file_count_limit: None,
        file_ratio: 0,
        free_ratio_kilobytes: 0,
        upload_reward_percent: 0,
        login_file: None,
        access_flags: AccessFlags::default(),
        mail_flags: MailFlags::default(),
        user_flags: 0,
        old_privilege: None,
        location: section.header.keyword.location.clone(),
    }
}

fn parse_class_directive(
    class: &mut AccessClass,
    directive: &crate::Directive,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), Diagnostic> {
    let keyword = directive.keyword.text.to_ascii_lowercase();
    match keyword.as_str() {
        "level" => class.level = parse_u16(directive, "Level")?,
        "key" => {
            let token = required_single(directive, "Key")?;
            class.key = token
                .text
                .chars()
                .next()
                .ok_or_else(|| invalid_value(token, "Key must not be empty"))?
                .to_ascii_uppercase();
        }
        "desc" | "description" => {
            class.description = required_text(directive, "description")?;
        }
        "alias" => class.alias = Some(required_text(directive, "alias")?),
        "time" => class.call_time_minutes = parse_u16(directive, "Time")?,
        "cume" => class.daily_time_minutes = parse_u16(directive, "Cume")?,
        "calls" => class.calls_per_day = parse_calls(directive)?,
        "logonbaud" | "logon" => {
            class.minimum_logon_baud = parse_baud(directive, "LogonBaud")?;
        }
        "xferbaud" | "xfer" => {
            class.minimum_transfer_baud = parse_baud(directive, "XferBaud")?;
        }
        "filelimit" => class.file_limit_kilobytes = parse_u32(directive, "FileLimit")?,
        "filecountlimit" => class.file_count_limit = Some(parse_u32(directive, "FileCountLimit")?),
        "fileratio" => class.file_ratio = parse_u16(directive, "FileRatio")?,
        "ratiofree" | "free" => class.free_ratio_kilobytes = parse_u16(directive, "RatioFree")?,
        "uploadreward" | "reward" => {
            class.upload_reward_percent = parse_u16(directive, "UploadReward")?;
        }
        "loginfile" | "file" => {
            class.login_file = Some(required_text(directive, "login file")?);
        }
        "flags" => parse_access_flags(&mut class.access_flags, directive, diagnostics),
        "mailflags" | "mail" => parse_mail_flags(&mut class.mail_flags, directive, diagnostics),
        "userflags" | "user" => class.user_flags = parse_user_flags(directive)?,
        "oldpriv" => class.old_privilege = parse_old_privilege(directive)?,
        _ => {}
    }
    Ok(())
}

fn validate_class_name(name: &Token) -> Result<(), Diagnostic> {
    let mut chars = name.text.chars();
    let valid = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if !valid {
        return Err(Diagnostic::error(
            name.location.clone(),
            "class name must start with an ASCII letter and contain only letters, digits, or underscores",
        ));
    }
    Ok(())
}

fn parse_access_flags(
    flags: &mut AccessFlags,
    directive: &crate::Directive,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for token in &directive.arguments {
        let flag = match token.text.to_ascii_lowercase().as_str() {
            "uploadany" => Some(AccessFlag::UploadAny),
            "dloadhidden" => Some(AccessFlag::DownloadHidden),
            "showallfiles" => Some(AccessFlag::ShowAllFiles),
            "showhidden" => Some(AccessFlag::ShowHidden),
            "hide" => Some(AccessFlag::Hide),
            "hangup" => Some(AccessFlag::Hangup),
            "nofilelimit" => Some(AccessFlag::NoFileLimit),
            "notimelimit" => Some(AccessFlag::NoTimeLimit),
            "nolimits" => Some(AccessFlag::NoLimits),
            _ => None,
        };
        if let Some(flag) = flag {
            flags.insert(flag);
        } else {
            unknown_flag(diagnostics, token, "access");
        }
    }
}

fn parse_mail_flags(
    flags: &mut MailFlags,
    directive: &crate::Directive,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for token in &directive.arguments {
        let flag = match token.text.to_ascii_lowercase().as_str() {
            "showpvt" => Some(MailFlag::ShowPrivate),
            "editor" => Some(MailFlag::Editor),
            "localeditor" => Some(MailFlag::LocalEditor),
            "netfree" => Some(MailFlag::NetFree),
            "msgattrany" => Some(MailFlag::MessageAttributeAny),
            "writerdonly" => Some(MailFlag::WriteReadOnly),
            "norealname" => Some(MailFlag::NoRealName),
            _ => None,
        };
        if let Some(flag) = flag {
            flags.insert(flag);
        } else {
            unknown_flag(diagnostics, token, "mail");
        }
    }
}

fn parse_calls(directive: &crate::Directive) -> Result<Option<u16>, Diagnostic> {
    let token = required_single(directive, "Calls")?;
    let value = token
        .text
        .parse::<i32>()
        .map_err(|_| invalid_value(token, "Calls must be -1 or a non-negative 16-bit integer"))?;
    if value == -1 {
        Ok(None)
    } else {
        u16::try_from(value)
            .map(Some)
            .map_err(|_| invalid_value(token, "Calls must be -1 or a non-negative 16-bit integer"))
    }
}

fn parse_baud(directive: &crate::Directive, name: &str) -> Result<u32, Diagnostic> {
    let token = required_single(directive, name)?;
    let value = token
        .text
        .parse::<u32>()
        .map_err(|_| invalid_value(token, format!("{name} must be a non-negative baud rate")))?;
    let hundreds = value / 100;
    if hundreds > u32::from(u16::MAX) {
        return Err(invalid_value(
            token,
            format!("{name} exceeds the Maximus field range"),
        ));
    }
    Ok(hundreds * 100)
}

fn parse_user_flags(directive: &crate::Directive) -> Result<u32, Diagnostic> {
    let token = required_single(directive, "UserFlags")?;
    let value = token.text.as_str();
    let parsed = if let Some(hex) = value
        .strip_prefix('$')
        .or_else(|| value.strip_prefix("0x"))
        .or_else(|| value.strip_prefix("0X"))
        .or_else(|| value.strip_prefix('x'))
        .or_else(|| value.strip_prefix('X'))
    {
        u32::from_str_radix(hex, 16)
    } else if value.starts_with('-') {
        value
            .parse::<i32>()
            .map(|signed| u32::from_le_bytes(signed.to_le_bytes()))
    } else {
        value.parse::<u32>()
    };
    parsed.map_err(|_| {
        invalid_value(
            token,
            "UserFlags must be a 32-bit decimal or hexadecimal value",
        )
    })
}

fn parse_old_privilege(directive: &crate::Directive) -> Result<Option<i16>, Diagnostic> {
    let token = required_single(directive, "Oldpriv")?;
    let value = token
        .text
        .parse::<i16>()
        .map_err(|_| invalid_value(token, "Oldpriv must be a signed 16-bit integer"))?;
    Ok((value != -1).then_some(value))
}

fn parse_unsigned(
    directive: &crate::Directive,
    name: &str,
    maximum: u64,
) -> Result<u64, Diagnostic> {
    let token = required_single(directive, name)?;
    let value = token
        .text
        .parse::<u64>()
        .map_err(|_| invalid_value(token, format!("{name} must be a non-negative integer")))?;
    if value > maximum {
        return Err(invalid_value(
            token,
            format!("{name} exceeds its Maximus field range"),
        ));
    }
    Ok(value)
}

fn parse_u16(directive: &crate::Directive, name: &str) -> Result<u16, Diagnostic> {
    let value = parse_unsigned(directive, name, u64::from(u16::MAX))?;
    u16::try_from(value)
        .map_err(|_| error(directive, format!("{name} exceeds its Maximus field range")))
}

fn parse_u32(directive: &crate::Directive, name: &str) -> Result<u32, Diagnostic> {
    let value = parse_unsigned(directive, name, u64::from(u32::MAX))?;
    u32::try_from(value)
        .map_err(|_| error(directive, format!("{name} exceeds its Maximus field range")))
}

fn required_single<'a>(
    directive: &'a crate::Directive,
    name: &str,
) -> Result<&'a Token, Diagnostic> {
    let [token] = directive.arguments.as_slice() else {
        return Err(Diagnostic::error(
            directive.keyword.location.clone(),
            format!("{name} requires exactly one value"),
        ));
    };
    if token.text.is_empty() {
        return Err(invalid_value(token, format!("{name} must not be empty")));
    }
    Ok(token)
}

fn required_text(directive: &crate::Directive, name: &str) -> Result<String, Diagnostic> {
    if directive.arguments.is_empty() {
        return Err(Diagnostic::error(
            directive.keyword.location.clone(),
            format!("{} requires a {name}", directive.keyword.text),
        ));
    }
    let value = directive
        .arguments
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if value.trim().is_empty() {
        return Err(Diagnostic::error(
            directive.arguments[0].location.clone(),
            format!("{name} must not be empty"),
        ));
    }
    Ok(value)
}

fn invalid_value(token: &Token, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(token.location.clone(), message)
}

fn error(directive: &crate::Directive, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(directive.keyword.location.clone(), message)
}

fn unknown_flag(diagnostics: &mut Vec<Diagnostic>, token: &Token, group: &str) {
    diagnostics.push(Diagnostic {
        location: token.location.clone(),
        severity: Severity::Warning,
        message: format!("unknown {group} flag: {}", token.text),
    });
}

fn warn(diagnostics: &mut Vec<Diagnostic>, location: SourceLocation, message: String) {
    diagnostics.push(Diagnostic {
        location,
        severity: Severity::Warning,
        message,
    });
}
