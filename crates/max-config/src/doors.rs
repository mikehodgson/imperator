//! Native door profiles and per-door disclosure settings.

use crate::{
    Diagnostic, Directive, DisplayFileKeyword, ParsedSetting, SessionKeyword, Severity, Token,
};

/// Recognizes the explicit program form of a leaving or returning display hook.
pub fn hook(setting: &ParsedSetting<SessionKeyword>) -> Option<(DisplayFileKeyword, &str)> {
    let SessionKeyword::DisplayFile(
        kind @ (DisplayFileKeyword::Leaving | DisplayFileKeyword::Returning),
    ) = setting.keyword
    else {
        return None;
    };
    match setting.arguments.as_slice() {
        [door, profile] if door.is_keyword("door") => Some((kind, &profile.text)),
        _ => None,
    }
}

/// Door-facing I/O for a remote caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DoorMode {
    /// PTY or `ConPTY`.
    Stdio,
    /// Inherited socket with terminal bytes.
    Socket,
    /// Inherited socket with Telnet framing.
    Telnet,
}

/// Door drop-file selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DoorDrop {
    /// Do not write a drop file.
    None,
    /// 31-line DOOR.SYS.
    DoorSys,
    /// DORINFOx.DEF.
    Dorinfo,
    /// WWIV CHAIN.TXT.
    Chain,
    /// DOOR32.SYS Revision 1.
    Door32,
    /// BBSDEV.DRP.
    Bbsdev,
    /// DOORDROP.INI with CP437 text.
    Ini,
    /// DOORDROP.INI with UTF-8 text.
    IniUtf8,
}

/// A personal field explicitly authorized for a door.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DoorShare {
    /// Real name.
    RealName,
    /// Caller location.
    Location,
    /// Birth date.
    BirthDate,
    /// Gender.
    Gender,
    /// Remote client address.
    Ip,
}

/// One configured executable and its argument templates.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DoorProfile {
    /// Case-insensitive name used by `Xtern_Run @name`.
    pub name: String,
    /// I/O for a remote caller.
    pub mode: DoorMode,
    /// Selected drop file.
    pub drop: DoorDrop,
    /// Executable resolved with the system path rules.
    pub program: String,
    /// Individual argument templates.
    pub args: Vec<String>,
    /// Personal fields this door is allowed to see.
    pub share: Vec<DoorShare>,
}

pub(crate) fn apply(
    profiles: &mut Vec<DoorProfile>,
    directive: &Directive,
) -> Result<(), Diagnostic> {
    let error = |token: Option<&Token>, message: &str| Diagnostic {
        location: token.unwrap_or(&directive.keyword).location.clone(),
        severity: Severity::Error,
        message: message.to_owned(),
    };
    match directive.arguments.as_slice() {
        [kind, name, mode, file, program, args @ ..] if kind.is_keyword("profile") => {
            if name.text.is_empty()
                || !name
                    .text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            {
                return Err(error(Some(name), "invalid door profile name"));
            }
            if profiles
                .iter()
                .any(|profile| profile.name.eq_ignore_ascii_case(&name.text))
            {
                return Err(error(Some(name), "duplicate door profile name"));
            }
            let mode = match mode.text.to_ascii_lowercase().as_str() {
                "stdio" => DoorMode::Stdio,
                "socket" => DoorMode::Socket,
                "telnet" => DoorMode::Telnet,
                _ => return Err(error(Some(mode), "expected stdio, socket, or telnet")),
            };
            let drop = match file.text.to_ascii_lowercase().as_str() {
                "none" => DoorDrop::None,
                "door.sys" => DoorDrop::DoorSys,
                "dorinfo" => DoorDrop::Dorinfo,
                "chain.txt" => DoorDrop::Chain,
                "door32.sys" => DoorDrop::Door32,
                "bbsdev.drp" => DoorDrop::Bbsdev,
                "doordrop.ini" => DoorDrop::Ini,
                "doordrop-utf8" => DoorDrop::IniUtf8,
                _ => return Err(error(Some(file), "unknown drop file format")),
            };
            let supported = match drop {
                DoorDrop::Door32 => mode == DoorMode::Telnet,
                DoorDrop::Bbsdev => mode != DoorMode::Telnet,
                DoorDrop::DoorSys | DoorDrop::Dorinfo | DoorDrop::Chain => mode == DoorMode::Stdio,
                _ => true,
            };
            if !supported {
                return Err(error(
                    Some(file),
                    "door mode is incompatible with drop file format",
                ));
            }
            if program.text.is_empty() {
                return Err(error(Some(program), "empty door executable path"));
            }
            profiles.push(DoorProfile {
                name: name.text.clone(),
                mode,
                drop,
                program: program.text.clone(),
                args: args.iter().map(|arg| arg.text.clone()).collect(),
                share: Vec::new(),
            });
        }
        [kind, name, fields @ ..] if kind.is_keyword("share") && !fields.is_empty() => {
            let profile = profiles
                .iter_mut()
                .find(|profile| profile.name.eq_ignore_ascii_case(&name.text))
                .ok_or_else(|| error(Some(name), "Door Share requires a preceding Door Profile"))?;
            for field in fields {
                let value = match field.text.to_ascii_lowercase().as_str() {
                    "realname" => DoorShare::RealName,
                    "location" => DoorShare::Location,
                    "birthdate" => DoorShare::BirthDate,
                    "gender" => DoorShare::Gender,
                    "ip" => DoorShare::Ip,
                    _ => return Err(error(Some(field), "unknown door disclosure field")),
                };
                if !profile.share.contains(&value) {
                    profile.share.push(value);
                }
            }
        }
        _ => {
            return Err(error(
                None,
                "expected Door Profile name mode format program [args], or Door Share name fields",
            ));
        }
    }
    Ok(())
}
