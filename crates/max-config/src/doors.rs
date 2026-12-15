//! Door profiles and per-door disclosure settings.

use std::num::NonZeroU8;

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
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DoorMode {
    /// PTY or `ConPTY`.
    Stdio,
    /// Inherited socket with terminal bytes.
    Socket,
    /// Inherited socket with Telnet framing.
    Telnet,
    /// External DOSBox-X with a virtual serial port.
    Dosbox(DosboxDoor),
}

/// Guest command and persistent data for a DOSBox-X profile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DosboxDoor {
    /// Host directory mounted as the guest's C: drive.
    pub directory: String,
    /// Emulated serial port, one-based.
    pub port: NonZeroU8,
    /// DOS-relative executable or batch file under C:.
    pub program: String,
    /// Optional host path to the compatible WWIVFOSS DOS executable.
    pub fossil: Option<String>,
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
    /// Native executable or DOSBox-X executable resolved with the system path rules.
    pub program: String,
    /// Individual argument templates.
    pub args: Vec<String>,
    /// Personal fields this door is allowed to see.
    pub share: Vec<DoorShare>,
}

fn parse_mode<'a>(mode: &Token, args: &'a [Token]) -> Result<(DoorMode, &'a [Token]), Diagnostic> {
    let error = |token: &Token, message: &str| Diagnostic {
        location: token.location.clone(),
        severity: Severity::Error,
        message: message.to_owned(),
    };
    let native = match mode.text.to_ascii_lowercase().as_str() {
        "stdio" => DoorMode::Stdio,
        "socket" => DoorMode::Socket,
        "telnet" => DoorMode::Telnet,
        "dosbox" => {
            let [directory, port, guest, args @ ..] = args else {
                return Err(error(
                    mode,
                    "expected DOSBox-X executable, door directory, COM port (1-4), and guest command",
                ));
            };
            let port = port
                .text
                .parse::<NonZeroU8>()
                .ok()
                .filter(|port| port.get() <= 4)
                .ok_or_else(|| error(port, "expected DOSBox COM port 1-4"))?;
            if directory.text.is_empty() || guest.text.is_empty() {
                return Err(error(mode, "empty DOSBox directory or guest command"));
            }
            return Ok((
                DoorMode::Dosbox(DosboxDoor {
                    directory: directory.text.clone(),
                    port,
                    program: guest.text.clone(),
                    fossil: None,
                }),
                args,
            ));
        }
        _ => return Err(error(mode, "expected stdio, socket, telnet, or dosbox")),
    };
    Ok((native, args))
}

fn parse_drop(file: &Token, mode: &DoorMode) -> Result<DoorDrop, Diagnostic> {
    let error = |message: &str| Diagnostic {
        location: file.location.clone(),
        severity: Severity::Error,
        message: message.to_owned(),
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
        _ => return Err(error("unknown drop file format")),
    };
    let supported = match (mode, drop) {
        (DoorMode::Dosbox(_), DoorDrop::DoorSys | DoorDrop::Dorinfo | DoorDrop::Chain) => true,
        (DoorMode::Dosbox(_), _) => false,
        (mode, DoorDrop::Door32) => *mode == DoorMode::Telnet,
        (mode, DoorDrop::Bbsdev) => *mode != DoorMode::Telnet,
        (mode, DoorDrop::DoorSys | DoorDrop::Dorinfo | DoorDrop::Chain) => *mode == DoorMode::Stdio,
        _ => true,
    };
    if !supported {
        return Err(error("door mode is incompatible with drop file format"));
    }
    Ok(drop)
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
            let (mode, args) = parse_mode(mode, args)?;
            let drop = parse_drop(file, &mode)?;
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
        [kind, name, program] if kind.is_keyword("fossil") => {
            let profile = profiles
                .iter_mut()
                .find(|profile| profile.name.eq_ignore_ascii_case(&name.text))
                .ok_or_else(|| {
                    error(Some(name), "Door Fossil requires a preceding Door Profile")
                })?;
            let DoorMode::Dosbox(guest) = &mut profile.mode else {
                return Err(error(Some(name), "Door Fossil requires a DOSBox profile"));
            };
            if program.text.is_empty() || guest.fossil.is_some() {
                return Err(error(Some(program), "empty or duplicate Door Fossil path"));
            }
            guest.fossil = Some(program.text.clone());
        }
        _ => {
            return Err(error(
                None,
                "expected Door Profile name mode format program [args], Door Share name fields, or Door Fossil name program",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{MaxCtlSettings, SystemConfig};

    #[test]
    fn dosbox_door_rejects_incompatible_profiles_and_drivers() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("max.ctl");
        std::fs::write(&entry, "").unwrap();
        for (contents, expected) in [
            (
                "Door Profile game dosbox door.sys dosbox-x Game 5 GAME.EXE\n",
                "expected DOSBox COM port 1-4",
            ),
            (
                "Door Profile game dosbox door32.sys dosbox-x Game 1 GAME.EXE\n",
                "door mode is incompatible with drop file format",
            ),
            (
                "Door Profile game socket none game\nDoor Fossil game wwivfoss.exe\n",
                "Door Fossil requires a DOSBox profile",
            ),
        ] {
            let (config, _) =
                SystemConfig::load_with_contents(&entry, contents.as_bytes()).unwrap();
            assert_eq!(
                MaxCtlSettings::parse(&config).unwrap_err().message,
                expected
            );
        }
    }
}
