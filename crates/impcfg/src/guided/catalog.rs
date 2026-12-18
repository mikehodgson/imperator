use std::ops::Range;
use std::path::{Path, PathBuf};

use imp_config::{ConfigItem, Directive, Section, SectionKind, SystemConfig, Token};
use imp_core::charset::{Charset, ControlMode};

use crate::ctl::{Control, charset};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    System,
    Network,
    Session,
    Access,
    Areas,
    Menus,
    Presentation,
    Transfers,
    Events,
    Doors,
}

use Group::{
    Access, Areas, Doors, Events, Menus, Network, Presentation, Session, System, Transfers,
};

impl Group {
    pub(super) const ALL: [Self; 10] = [
        System,
        Network,
        Session,
        Access,
        Areas,
        Menus,
        Presentation,
        Transfers,
        Events,
        Doors,
    ];

    pub(super) const fn title(self) -> &'static str {
        match self {
            System => "Identity, paths and storage",
            Network => "Caller networking and authentication",
            Session => "Session and node limits",
            Access => "Access classes",
            Areas => "Local message and file areas",
            Menus => "Menus",
            Presentation => "Language, colours and display files",
            Transfers => "Protocols, archives and offline reader",
            Events => "Scheduled events",
            Doors => "Doors",
        }
    }

    pub(super) const fn help(self) -> &'static str {
        match self {
            System => {
                "Edit Name, SysOp, Path, Uses, Log, Task and Admin Socket. Quote paths containing spaces."
            }
            Network => {
                "Listen takes Telnet, RLogin or SSH and an IP:port (or off). SSH needs a HostKey. Ban uses attempts, durations and CIDRs."
            }
            Session => {
                "Nodes must be positive. Idle Timeout accepts seconds, minutes, hours or days. Legacy session directives keep their CTL syntax."
            }
            Access => {
                "Use an Access name, Level, Alias, Key, limits or flags. Existing menu and area access expressions must still resolve."
            }
            Areas => {
                "Use MsgArea or FileArea blocks. Set the tag, path, style, access and menu overrides. This is not a message or file editor."
            }
            Menus => {
                "Use Menu blocks. Options take a command, argument, access expression and display text. Link_Menu and Display_Menu name a menu."
            }
            Presentation => {
                "Edit Language, Colors, Charset Default or Session display references. Artwork and language assets are not edited here."
            }
            Transfers => {
                "Edit native Protocol definitions, Reader settings and Archiver entries; commands are configured, never run by impcfg."
            }
            Events => {
                "Edit Event day start [end] [flags] in the selected task file, and map each exit code with Event Action in max.ctl."
            }
            Doors => {
                "Edit Door Profile, Share or Fossil. Use @profile from a menu or a Session hook; program paths are relative to the system."
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Shape {
    Statement(Option<SectionKind>),
    Header(SectionKind),
    Block(SectionKind),
    Sidecar(super::sidecar::Kind, bool),
}

#[derive(Clone)]
pub(super) struct Target {
    pub(super) file: PathBuf,
    pub(super) line: usize,
    pub(super) span: Range<usize>,
    pub(super) text: String,
    pub(super) shape: Shape,
    pub(super) keyword: Option<String>,
    pub(super) insertion: bool,
    pub(super) masked: bool,
}

pub(super) struct Row {
    pub(super) label: String,
    pub(super) edit: Target,
    pub(super) add: Option<Target>,
    pub(super) remove: Option<Range<usize>>,
}

pub(super) struct Sources<'a> {
    pub(super) control: &'a Control,
    pub(super) draft: Option<(&'a Path, &'a [u8])>,
}

impl Sources<'_> {
    pub(super) fn bytes(&self, file: &Path) -> Option<&[u8]> {
        self.draft
            .filter(|(path, _)| *path == file)
            .map(|(_, bytes)| bytes)
            .or_else(|| self.control.bytes(file))
    }
}

pub(super) fn rows(config: &SystemConfig, sources: &Sources<'_>, group: Group) -> Vec<Row> {
    let mut list = Vec::new();
    for template in TEMPLATES.iter().filter(|template| template.group == group) {
        if let Some(row) = template.row(config, sources) {
            list.push(row);
        }
    }
    for item in &config.items {
        match item {
            ConfigItem::Directive(directive) => {
                push_directive(&mut list, sources, group, None, "", directive);
            }
            ConfigItem::Section(section) => {
                let context = section_label(&section.header);
                if section_group(section.kind) == Some(group)
                    && let Some(row) = section_row(sources, section, &context)
                {
                    list.push(row);
                }
                for directive in &section.directives {
                    push_directive(
                        &mut list,
                        sources,
                        group,
                        Some(section.kind),
                        &context,
                        directive,
                    );
                }
            }
        }
    }
    list
}

fn section_label(header: &Directive) -> String {
    header.arguments.first().map_or_else(
        || header.keyword.text.clone(),
        |name| format!("{} {}", header.keyword.text, name.text),
    )
}

fn section_row(sources: &Sources<'_>, section: &Section, label: &str) -> Option<Row> {
    let edit = target(sources, &section.header, Shape::Header(section.kind), false)?;
    let bytes = sources.bytes(&edit.file)?;
    let (_, end) = line(bytes, section.end.line)?;
    let parent_start = line(bytes, edit.line)?.0;
    let body_end = line(bytes, section.end.line)?.0;
    let add = Target {
        file: edit.file.clone(),
        line: section.end.line,
        span: body_end..body_end,
        text: String::new(),
        shape: Shape::Statement(Some(section.kind)),
        keyword: None,
        insertion: true,
        masked: false,
    };
    Some(Row {
        label: format!("[{label}]"),
        remove: named(section.kind).then_some(parent_start..end),
        edit,
        add: Some(add),
    })
}

fn push_directive(
    list: &mut Vec<Row>,
    sources: &Sources<'_>,
    group: Group,
    section: Option<SectionKind>,
    label: &str,
    directive: &Directive,
) {
    if statement_group(section, directive) != Some(group) {
        return;
    }
    let masked = needs_mask(section, directive);
    if let Some(edit) = target(sources, directive, Shape::Statement(section), masked) {
        let context = if label.is_empty() {
            String::new()
        } else {
            format!("{label} / ")
        };
        let label = if matches!(section, None | Some(SectionKind::System))
            && [
                "listen", "ssh", "rlogin", "ban", "path", "door", "event", "admin",
            ]
            .iter()
            .any(|word| directive.keyword.is_keyword(word))
            && let Some(arg) = directive.arguments.first()
            && !arg.quoted
            && arg.text.chars().all(|ch| ch.is_ascii_alphabetic())
        {
            format!("{context}{} {}", directive.keyword.text, arg.text)
        } else {
            format!("{context}{}", directive.keyword.text)
        };
        list.push(Row {
            label,
            remove: Some(edit.span.clone()),
            edit,
            add: None,
        });
    }
}

pub(super) const fn named(kind: SectionKind) -> bool {
    matches!(
        kind,
        SectionKind::Access
            | SectionKind::MsgArea
            | SectionKind::FileArea
            | SectionKind::Menu
            | SectionKind::Protocol
    )
}

fn section_group(kind: SectionKind) -> Option<Group> {
    Some(match kind {
        SectionKind::System => System,
        SectionKind::Session => Session,
        SectionKind::Access => Access,
        SectionKind::MsgArea | SectionKind::FileArea => Areas,
        SectionKind::Menu => Menus,
        SectionKind::Language | SectionKind::Colors => Presentation,
        SectionKind::Protocol | SectionKind::Reader => Transfers,
        SectionKind::Equipment | SectionKind::Matrix | SectionKind::Extension => return None,
    })
}

pub(super) fn statement_group(
    section: Option<SectionKind>,
    directive: &Directive,
) -> Option<Group> {
    if !directive.recognized_in(section) {
        return None;
    }
    let keyword = directive.keyword.text.to_ascii_lowercase();
    let arg = directive
        .arguments
        .first()
        .map(|token| token.text.to_ascii_lowercase());
    if matches!(
        keyword.as_str(),
        "app" | "application" | "areafix" | "binkp"
    ) {
        return None;
    }
    match section {
        None | Some(SectionKind::System) => Some(match keyword.as_str() {
            "listen" | "ssh" | "rlogin" | "ban" => Network,
            "nodes" | "idle" => Session,
            "charset" => Presentation,
            "door" => Doors,
            "event" => Events,
            "msgdivisionbegin" | "msgdivisionend" | "filedivisionbegin" | "filedivisionend"
            | "messagedata" | "filedata" => Areas,
            _ if section.is_some() || matches!(keyword.as_str(), "path" | "admin") => System,
            _ => return None,
        }),
        Some(SectionKind::Session) => Some(match (keyword.as_str(), arg.as_deref()) {
            ("archiver" | "protocol" | "protocolctl" | "external", _) => Transfers,
            ("first", Some("menu")) => Menus,
            ("uses", Some("leaving" | "returning"))
                if directive
                    .arguments
                    .get(1)
                    .is_some_and(|token| token.is_keyword("door")) =>
            {
                Doors
            }
            ("uses" | "charset" | "rip", _) => Presentation,
            _ => Session,
        }),
        Some(kind) => section_group(kind),
    }
}

fn needs_mask(section: Option<SectionKind>, directive: &Directive) -> bool {
    let word = directive.keyword.text.to_ascii_lowercase();
    matches!(
        word.as_str(),
        "door" | "event" | "external" | "uploadcmd" | "downloadcmd"
    ) || (section == Some(SectionKind::Menu)
        && directive
            .arguments
            .iter()
            .chain([&directive.keyword])
            .any(|token| !token.quoted && token.text.to_ascii_lowercase().starts_with("xtern_")))
}

pub(super) fn sensitive(target: &Target, text: &str) -> bool {
    if matches!(
        target.shape,
        Shape::Sidecar(super::sidecar::Kind::Events, _)
    ) {
        return false;
    }
    target.masked
        || text.lines().any(|line| {
            line.split_ascii_whitespace()
                .map(str::to_ascii_lowercase)
                .any(|word| {
                    matches!(
                        word.as_str(),
                        "door"
                            | "event"
                            | "external"
                            | "uploadcmd"
                            | "downloadcmd"
                            | "areafix"
                            | "binkp"
                    ) || word.starts_with("xtern_")
                        || (matches!(
                            target.shape,
                            Shape::Sidecar(super::sidecar::Kind::Archivers, _)
                        ) && super::sidecar::archive_command(&word))
                })
        })
}

pub(super) fn line(bytes: &[u8], number: usize) -> Option<(usize, usize)> {
    let bom = usize::from(bytes.starts_with(b"\xef\xbb\xbf")) * 3;
    let mut offset = bom;
    for (index, line) in bytes
        .get(bom..)?
        .split_inclusive(|&byte| byte == b'\n')
        .enumerate()
    {
        let end = offset + line.len();
        if index + 1 == number {
            return Some((offset, end));
        }
        offset = end;
    }
    None
}

fn target(
    sources: &Sources<'_>,
    directive: &Directive,
    shape: Shape,
    masked: bool,
) -> Option<Target> {
    let location = &directive.keyword.location;
    let bytes = sources.bytes(&location.file)?;
    let (start, end) = line(bytes, location.line)?;
    let text = charset(bytes)
        .decode(&bytes[start..end], ControlMode::Text)
        .ok()?;
    let at = |column| {
        text.char_indices()
            .map(|(index, _)| index)
            .chain([text.len()])
            .nth(column)
    };
    let last = directive.arguments.last().unwrap_or(&directive.keyword);
    let lo = location.column - 1;
    let hi = last.location.column - 1 + width(last);
    let value = text.get(at(lo)?..at(hi)?)?;
    let span = match charset(bytes) {
        Charset::Utf8 => start + at(lo)?..start + at(hi)?,
        _ => start + lo..start + hi,
    };
    Some(Target {
        file: location.file.clone(),
        line: location.line,
        span,
        text: if masked {
            directive.keyword.text.clone()
        } else {
            value.to_owned()
        },
        shape,
        keyword: Some(directive.keyword.text.clone()),
        insertion: false,
        masked,
    })
}

fn width(token: &Token) -> usize {
    token.text.chars().count() + 2 * usize::from(token.quoted)
}

struct Template {
    group: Group,
    label: &'static str,
    text: &'static str,
    kind: SectionKind,
    block: bool,
}

impl Template {
    fn row(&self, config: &SystemConfig, sources: &Sources<'_>) -> Option<Row> {
        let section = config.items.iter().rev().find_map(|item| match item {
            ConfigItem::Section(section) if section.kind == self.kind => Some(section),
            _ => None,
        });
        let in_section = !self.block && section.is_some();
        if !self.block && !in_section && self.kind != SectionKind::System {
            return None;
        }
        if self.block && section.is_some() && !named(self.kind) {
            return None;
        }
        let file = section
            .filter(|_| in_section)
            .map_or(config.entry.as_path(), |section| section.end.file.as_path());
        let bytes = sources.bytes(file)?;
        let (offset, number) = if let Some(section) = section.filter(|_| in_section) {
            (line(bytes, section.end.line)?.0, section.end.line)
        } else {
            (
                bytes.len(),
                bytes.split_inclusive(|&byte| byte == b'\n').count() + 1,
            )
        };
        let shape = if self.block {
            Shape::Block(self.kind)
        } else {
            Shape::Statement(in_section.then_some(self.kind))
        };
        Some(Row {
            label: format!("+ {}", self.label),
            edit: Target {
                file: file.to_owned(),
                line: number,
                span: offset..offset,
                text: self.text.into(),
                shape,
                keyword: None,
                insertion: true,
                masked: false,
            },
            add: None,
            remove: None,
        })
    }
}

const TEMPLATES: &[Template] = &[
    Template {
        group: System,
        label: "System section",
        text: "System\n    Name New BBS\nEnd System",
        kind: SectionKind::System,
        block: true,
    },
    Template {
        group: System,
        label: "System setting",
        text: "Path Misc Misc",
        kind: SectionKind::System,
        block: false,
    },
    Template {
        group: Network,
        label: "Listener or authentication setting",
        text: "Listen Telnet 127.0.0.1:2323",
        kind: SectionKind::System,
        block: false,
    },
    Template {
        group: Session,
        label: "Node or idle limit",
        text: "Nodes 32",
        kind: SectionKind::System,
        block: false,
    },
    Template {
        group: Session,
        label: "Session setting",
        text: "Logon Timelimit 10",
        kind: SectionKind::Session,
        block: false,
    },
    Template {
        group: Session,
        label: "Session section",
        text: "Session\n    Logon Timelimit 10\nEnd Session",
        kind: SectionKind::Session,
        block: true,
    },
    Template {
        group: Access,
        label: "Access class",
        text: "Access NewClass\n    Level 100\nEnd Access",
        kind: SectionKind::Access,
        block: true,
    },
    Template {
        group: Areas,
        label: "Message area",
        text: "MsgArea NEWMSG\n    Desc New message area\n    Style Squish Local Pub\n    Path Msg\\New\nEnd MsgArea",
        kind: SectionKind::MsgArea,
        block: true,
    },
    Template {
        group: Areas,
        label: "File area",
        text: "FileArea NEWFILE\n    Desc New file area\n    Download File\\New\nEnd FileArea",
        kind: SectionKind::FileArea,
        block: true,
    },
    Template {
        group: Menus,
        label: "Menu",
        text: "Menu Main\n    Title Main menu\nEnd Menu",
        kind: SectionKind::Menu,
        block: true,
    },
    Template {
        group: Menus,
        label: "First menu",
        text: "First Menu Main",
        kind: SectionKind::Session,
        block: false,
    },
    Template {
        group: Presentation,
        label: "Display reference",
        text: "Uses Welcome Misc\\Welcome",
        kind: SectionKind::Session,
        block: false,
    },
    Template {
        group: Presentation,
        label: "Default charset",
        text: "Charset Default CP437",
        kind: SectionKind::System,
        block: false,
    },
    Template {
        group: Presentation,
        label: "Language section",
        text: "Language\n    Language English\nEnd Language",
        kind: SectionKind::Language,
        block: true,
    },
    Template {
        group: Presentation,
        label: "Colors section",
        text: "Colors\nEnd Colors",
        kind: SectionKind::Colors,
        block: true,
    },
    Template {
        group: Transfers,
        label: "External protocol",
        text: "Protocol NewProtocol\n    Type Errorlevel\nEnd Protocol",
        kind: SectionKind::Protocol,
        block: true,
    },
    Template {
        group: Transfers,
        label: "Session transfer setting",
        text: "Protocolctl protocol.ctl",
        kind: SectionKind::Session,
        block: false,
    },
    Template {
        group: Transfers,
        label: "Reader section",
        text: "Reader\n    Archivers compress.cfg\nEnd Reader",
        kind: SectionKind::Reader,
        block: true,
    },
    Template {
        group: Events,
        label: "Action mapping",
        text: "Event Action 30 pack exclusive maintenance",
        kind: SectionKind::System,
        block: false,
    },
    Template {
        group: Doors,
        label: "Door profile",
        text: "Door Profile game stdio none bin/game",
        kind: SectionKind::System,
        block: false,
    },
    Template {
        group: Doors,
        label: "Session door hook",
        text: "Uses Leaving Door @game",
        kind: SectionKind::Session,
        block: false,
    },
];
