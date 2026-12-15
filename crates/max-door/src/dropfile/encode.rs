use std::fmt::Display;

use jiff::civil::Date;
use max_core::charset::{Charset, ControlMode};

use super::{DoorIo, Encoding, Error, Format, Role, Session, Transport, Video};

pub(super) fn encode(format: Format, io: DoorIo, s: &Session<'_>) -> Result<Vec<u8>, Error> {
    let remote = s.transport.is_some();
    let mode_ok = match (format, io) {
        (_, DoorIo::Local) => !remote,
        (Format::Ini { .. }, DoorIo::Socket { telnet: true, .. }) => {
            s.transport == Some(Transport::Telnet)
        }
        (Format::Door32, DoorIo::Socket { telnet: true, .. })
        | (Format::Ini { .. } | Format::Bbsdev, DoorIo::Socket { telnet: false, .. })
        | (Format::Ini { .. } | Format::Bbsdev | Format::Chain, DoorIo::Stdio)
        | (Format::DoorSys | Format::Dorinfo | Format::Chain, DoorIo::LegacyCom { .. }) => remote,
        _ => false,
    };
    if !mode_ok {
        return Err(Error::Mode { format, io });
    }
    if s.node == 0 || s.caller.number == 0 || s.terminal.size.0 == 0 || s.terminal.size.1 == 0 {
        return Err(Error::Invalid(
            "node, user number and dimensions must be positive",
        ));
    }
    if matches!(format, Format::Bbsdev | Format::Ini { .. }) && !valid_key(s.caller.key) {
        return Err(Error::Invalid("stable user key"));
    }
    if matches!(format, Format::Ini { .. }) && s.caller.number > INI_MAX {
        return Err(Error::Invalid("user number exceeds DOORDROP.INI int range"));
    }
    Ok(match format {
        Format::Bbsdev => bbsdev(io, s),
        Format::Ini { utf8 } => ini(io, s, utf8),
        Format::Door32 => door32(io, s),
        Format::DoorSys => door_sys(io, s),
        Format::Dorinfo => dorinfo(io, s),
        Format::Chain => chain(io, s),
    })
}

fn valid_key(key: &str) -> bool {
    key.len() <= 64
        && key
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn revision(value: &str) -> bool {
    value.contains('.')
        && value
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn language(value: &str) -> bool {
    let (primary, region) = value
        .split_once('-')
        .map_or((value, None), |(a, b)| (a, Some(b)));
    let letters = |text: &str| text.bytes().all(|b| b.is_ascii_alphabetic());
    matches!(primary.len(), 2 | 3)
        && letters(primary)
        && region.is_none_or(|r| {
            (r.len() == 2 && letters(r)) || (r.len() == 3 && r.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn safe_char(c: char) -> char {
    match c {
        '\u{a0}' => ' ',
        _ if c.is_control() || c == '\u{feff}' => '?',
        _ => c,
    }
}

fn clean(value: &str) -> String {
    value
        .chars()
        .map(safe_char)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn required(value: &str) -> String {
    let text = clean(value);
    if text.is_empty() {
        "?".to_owned()
    } else {
        text
    }
}

fn display_name(s: &Session<'_>) -> String {
    required(s.caller.disclosure.real_name.unwrap_or(s.caller.alias))
}

fn write_cp437(bytes: &mut Vec<u8>, text: &str, max_len: usize) {
    for c in text.chars().take(max_len) {
        let mut buf = [0; 4];
        match Charset::Cp437.encode(c.encode_utf8(&mut buf), ControlMode::Text) {
            Ok(encoded) => bytes.extend_from_slice(&encoded),
            Err(_) => bytes.push(b'?'),
        }
    }
}

fn lines<const N: usize>(fields: [String; N], utf8: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    for text in fields {
        if utf8 {
            bytes.extend_from_slice(text.as_bytes());
        } else {
            write_cp437(&mut bytes, &text, usize::MAX);
        }
        bytes.extend_from_slice(b"\r\n");
    }
    bytes
}

fn seconds_left(s: &Session<'_>) -> Option<u64> {
    let deadline = s.deadline?;
    let duration = deadline.duration_since(s.now);
    if duration.is_negative() {
        return Some(0);
    }
    Some(duration.as_secs().unsigned_abs() + u64::from(duration.subsec_nanos() > 0))
}

fn yes(value: bool) -> String {
    if value { "Y" } else { "N" }.into()
}

fn bbsdev(io: DoorIo, s: &Session<'_>) -> Vec<u8> {
    let (mode, parameter) = match io {
        DoorIo::Local => ("local", String::new()),
        DoorIo::Socket { handle, .. } => ("socket", handle.to_string()),
        _ => ("stdio", String::new()),
    };
    let terminal = &s.terminal;
    lines(
        [
            "1.0".into(),
            mode.into(),
            parameter,
            required(s.caller.alias),
            s.caller.key.into(),
            terminal.size.0.to_string(),
            terminal.size.1.to_string(),
            yes(terminal.video != Video::Tty),
            yes(terminal.video == Video::Rip),
            terminal.cterm.filter(|v| revision(v)).unwrap_or("").into(),
            s.deadline.map_or_else(String::new, |time| {
                time.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
            }),
            if terminal.encoding == Encoding::Cp437 {
                "IBM437"
            } else {
                "UTF-8"
            }
            .into(),
            s.caller
                .language
                .filter(|v| language(v))
                .unwrap_or("und")
                .into(),
            required(s.board.software),
            required(s.board.name),
            required(s.board.sysop),
            match s.caller.role {
                Role::Sysop => "sysop".into(),
                Role::Cosysop => "cosysop".into(),
                _ => s.caller.access.to_string(),
            },
            s.node.to_string(),
            yes(s.local_display),
        ],
        true,
    )
}

const INI_MAX: u64 = 2_147_483_647;
const INI_LINE: usize = 255;
const INI_VALUE: usize = 222;

struct Ini {
    bytes: Vec<u8>,
    utf8: bool,
}

impl Ini {
    fn section(&mut self, name: &str) {
        self.bytes
            .extend_from_slice(format!("[{name}]\r\n").as_bytes());
    }

    fn field(&mut self, key: &str, value: impl Display) {
        let value = value.to_string();
        if !value.is_empty()
            && value.len() <= INI_VALUE.min(INI_LINE - key.len() - 1)
            && value.bytes().all(|b| b.is_ascii_graphic())
        {
            self.bytes
                .extend_from_slice(format!("{key}={value}\r\n").as_bytes());
        }
    }

    fn text(&mut self, key: &str, value: Option<&str>, mandatory: bool) {
        let text = value.map_or_else(String::new, clean);
        if text.is_empty() && !mandatory {
            return;
        }
        let text = if text.is_empty() { "?" } else { &text };
        let limit = INI_VALUE.min(INI_LINE - key.len() - 1);
        self.bytes.extend_from_slice(key.as_bytes());
        self.bytes.push(b'=');
        if self.utf8 {
            let end = text.floor_char_boundary(text.len().min(limit));
            self.bytes
                .extend_from_slice(text[..end].trim_end().as_bytes());
        } else {
            let end = text
                .char_indices()
                .nth(limit)
                .map_or(text.len(), |(i, _)| i);
            write_cp437(&mut self.bytes, text[..end].trim_end(), limit);
        }
        self.bytes.extend_from_slice(b"\r\n");
    }
}

fn ini(io: DoorIo, s: &Session<'_>, utf8: bool) -> Vec<u8> {
    let mut out = Ini {
        bytes: Vec::new(),
        utf8,
    };
    ini_system(&mut out, s);
    out.section("comm");
    out.field(
        "COMM_TYPE",
        match io {
            DoorIo::Local => "local",
            DoorIo::Socket { telnet: true, .. } => "telnet",
            DoorIo::Socket { .. } => "socket",
            _ => "stdio",
        },
    );
    if io != DoorIo::Local {
        out.field("COMM_CHARSET", s.terminal.encoding.name());
    }
    if let DoorIo::Socket { handle, .. } = io {
        out.field("COMM_HANDLE", handle);
    }
    ini_caller(&mut out, s);
    ini_terminal(&mut out, s);
    out.section("session");
    if let Some(seconds) = seconds_left(s).filter(|&v| v <= INI_MAX) {
        out.field("TIME_LEFT", seconds);
    }
    if let Some(seconds) = s.idle_limit.filter(|&v| u64::from(v) <= INI_MAX) {
        out.field("IDLE_LIMIT", seconds);
    }
    if io != DoorIo::Local && !s.local_display {
        out.field("LOCAL_DISPLAY", 0);
    }
    out.section("door");
    if let Some(code) = s.board.door_code {
        out.field("DOOR_CODE", code);
    }
    out.text("DOOR_NAME", s.board.door_name, false);
    out.section("preferences");
    let prefs = &s.caller.preferences;
    for (key, value) in [
        ("PREF_PAUSE", prefs.pause),
        ("PREF_EXPERT", prefs.expert),
        ("PREF_PAGEABLE", prefs.pageable),
        ("PREF_QUIET", prefs.quiet),
    ] {
        if let Some(value) = value {
            out.field(key, u8::from(value));
        }
    }
    out.bytes
}

fn ini_system(out: &mut Ini, s: &Session<'_>) {
    out.section("file");
    if out.utf8 {
        out.field("FILE_UTF8", 1);
    }
    let now = s.now.to_zoned_datetime(s.zone.clone());
    out.field("FILE_TIME", now.strftime("%Y-%m-%dT%H:%M:%S%:z"));
    out.section("system");
    out.text("SYS_SOFTWARE", Some(s.board.software), true);
    out.text("SYS_NAME", Some(s.board.name), true);
    out.text("SYS_OP", Some(s.board.sysop), true);
    out.field("SYS_NODE_NUM", s.node);
    if let Some(nodes) = s.board.nodes.filter(|&v| v >= s.node) {
        out.field("SYS_NODE_COUNT", nodes);
    }
    if let Some(id) = s.board.qwk_id.filter(|v| {
        !v.is_empty()
            && v.len() <= 8
            && !v.as_bytes()[0].is_ascii_digit()
            && v.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    }) {
        out.field("SYS_QWKID", id);
    }
}

fn ini_caller(out: &mut Ini, s: &Session<'_>) {
    out.section("user");
    let caller = &s.caller;
    out.text("USER_ALIAS", Some(caller.alias), true);
    out.field("USER_NUMBER", caller.number);
    out.field("USER_KEY", caller.key);
    match caller.role {
        Role::Guest => out.field("USER_ROLE", "guest"),
        Role::Cosysop => out.field("USER_ROLE", "cosysop"),
        Role::Sysop => out.field("USER_ROLE", "sysop"),
        Role::User => {}
    }
    if let Some(transport) = s.transport {
        out.field("USER_PROTOCOL", transport.name());
    }
    if let Some(lang) = caller.language.filter(|v| language(v)) {
        out.field("USER_LANG", lang);
    }
    let disclosure = &caller.disclosure;
    out.text("USER_REALNAME", disclosure.real_name, false);
    out.text("USER_LOCATION", disclosure.location, false);
    out.text("USER_GENDER", disclosure.gender, false);
    if let Some(date) = disclosure.birth_date {
        out.field("USER_BIRTHDATE", date);
    }
    if let Some(ip) = disclosure.ip {
        out.field("USER_IP", ip);
    }
}

fn ini_terminal(out: &mut Ini, s: &Session<'_>) {
    out.section("terminal");
    let term = &s.terminal;
    out.field(
        "TERM_TYPE",
        match term.video {
            Video::Tty => "dumb",
            Video::Avatar => "avatar",
            _ => "ansi",
        },
    );
    out.field("TERM_COLS", term.size.0);
    out.field("TERM_ROWS", term.size.1);
    out.field(
        "TERM_CHARSET",
        term.caller_encoding.unwrap_or(term.encoding).name(),
    );
    out.text("TERM_NAME", term.name, false);
    if term.video == Video::Rip {
        out.field(
            "TERM_RIP",
            term.rip.filter(|v| revision(v)).unwrap_or("unknown"),
        );
    }
    if let Some(value) = term.cterm.filter(|v| revision(v)) {
        out.field("TERM_CTERM", value);
    }
    if matches!(term.video, Video::Ansi | Video::Rip) {
        if let Some(colors) = term
            .colors
            .filter(|v| matches!(v, 8 | 16 | 256 | 16_777_216))
        {
            out.field("TERM_COLORS", colors);
        }
        if term.bright_bg {
            out.field("TERM_BRIGHT_BG", 1);
        }
        if term.font_select {
            out.field("TERM_FONT_SELECT", 1);
        }
    }
}

fn minutes(s: &Session<'_>) -> u64 {
    seconds_left(s).map_or(0, |seconds| seconds.div_ceil(60))
}

fn door32(io: DoorIo, s: &Session<'_>) -> Vec<u8> {
    let (mode, handle, speed) = match io {
        DoorIo::Socket { handle, .. } => ("2", handle, "38400"),
        _ => ("0", 0, "0"),
    };
    lines(
        [
            mode.into(),
            handle.to_string(),
            speed.into(),
            required(s.board.software),
            s.caller.number.to_string(),
            display_name(s),
            required(s.caller.alias),
            s.caller.access.to_string(),
            minutes(s).to_string(),
            match s.terminal.video {
                Video::Tty => "0",
                Video::Ansi => "1",
                Video::Avatar => "2",
                Video::Rip => "3",
            }
            .into(),
            s.node.to_string(),
        ],
        false,
    )
}

fn legacy_com(io: DoorIo) -> (u8, u32, bool) {
    match io {
        DoorIo::LegacyCom { port, rate, fossil } => (port.get(), rate.get(), fossil),
        _ => (0, 0, false),
    }
}

fn legacy_date(date: Option<Date>) -> String {
    date.map_or_else(|| "00/00/00".into(), |d| d.strftime("%m/%d/%y").to_string())
}

fn door_sys(io: DoorIo, s: &Session<'_>) -> Vec<u8> {
    let (port, rate, _) = legacy_com(io);
    lines(
        [
            format!("COM{port}:"),
            rate.to_string(),
            "8".into(),
            s.node.to_string(),
            "N".into(),
            yes(s.local_display),
            "N".into(),
            "N".into(),
            "N".into(),
            display_name(s),
            clean(s.caller.disclosure.location.unwrap_or("")),
            String::new(),
            String::new(),
            String::new(),
            s.caller.access.to_string(),
            s.caller.calls.to_string(),
            legacy_date(s.caller.last_call),
            seconds_left(s).unwrap_or(0).to_string(),
            minutes(s).to_string(),
            if s.terminal.video == Video::Tty {
                "NG"
            } else {
                "GR"
            }
            .into(),
            s.terminal.size.1.to_string(),
            yes(s.caller.preferences.expert == Some(true)),
            "1".into(),
            "1".into(),
            legacy_date(s.caller.expires),
            s.caller.number.to_string(),
            "X".into(),
            "0".into(),
            "0".into(),
            "0".into(),
            "0".into(),
        ],
        false,
    )
}

fn split_name(name: &str) -> (String, String) {
    name.split_once(' ').map_or_else(
        || (name.to_owned(), "NLN".into()),
        |(first, last)| (first.to_owned(), last.trim_start().to_owned()),
    )
}

fn dorinfo(io: DoorIo, s: &Session<'_>) -> Vec<u8> {
    let (port, rate, fossil) = legacy_com(io);
    let (sys_first, sys_last) = split_name(&required(s.board.sysop));
    let (first, last) = split_name(&display_name(s));
    lines(
        [
            required(s.board.name),
            sys_first,
            sys_last,
            format!("COM{port}"),
            format!("{rate} BAUD,N,8,1"),
            " 0".into(),
            first.to_uppercase(),
            last.to_uppercase(),
            clean(s.caller.disclosure.location.unwrap_or("")),
            u8::from(s.terminal.video != Video::Tty).to_string(),
            s.caller.access.to_string(),
            minutes(s).to_string(),
            if fossil { "-1" } else { "0" }.into(),
        ],
        false,
    )
}

fn chain(io: DoorIo, s: &Session<'_>) -> Vec<u8> {
    let (port, rate, _) = legacy_com(io);
    let (sysop, assistant) = match s.caller.role {
        Role::Sysop => ("1", "1"),
        Role::Cosysop => ("0", "1"),
        _ => ("0", "0"),
    };
    lines(
        [
            s.caller.number.to_string(),
            required(s.caller.alias),
            display_name(s),
            String::new(),
            "0".into(),
            clean(s.caller.disclosure.gender.unwrap_or("")),
            "0.0".into(),
            legacy_date(s.caller.last_call),
            s.terminal.size.0.to_string(),
            s.terminal.size.1.to_string(),
            s.caller.access.to_string(),
            sysop.into(),
            assistant.into(),
            u8::from(s.terminal.video != Video::Tty).to_string(),
            u8::from(io != DoorIo::Local).to_string(),
            seconds_left(s).unwrap_or(0).to_string(),
            ".\\".into(),
            ".\\".into(),
            "MAX.LOG".into(),
            rate.to_string(),
            port.to_string(),
            required(s.board.software),
            required(s.board.sysop),
            "0".into(),
            "0".into(),
            "0".into(),
            "0".into(),
            "0".into(),
            "0".into(),
            "8N1".into(),
            rate.to_string(),
        ],
        false,
    )
}
