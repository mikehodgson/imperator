//! Semantic parsers for Maximus message and file area definitions.

use imp_core::ftn_address::FtnAddress;

use crate::{
    ConfigItem, Diagnostic, Directive, Section, SectionKind, Severity, SourceLocation,
    SystemConfig, Token,
};

/// Message and file area definitions loaded from the area control files.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AreaDefinitions {
    /// Ordered message-area and division entries.
    pub message: Vec<AreaEntry<MessageArea>>,
    /// Ordered file-area and division entries.
    pub file: Vec<AreaEntry<FileArea>>,
    /// Warnings for unrecognized area keywords and style values.
    pub diagnostics: Vec<Diagnostic>,
}

/// An area or nested division in a control file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaEntry<T> {
    /// A named message or file area.
    Area(T),
    /// A nested division and its children.
    Division(AreaDivision<T>),
}

/// A Maximus message or file division.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaDivision<T> {
    /// Name as declared in the control file.
    pub name: String,
    /// Fully qualified name, formed from parent divisions and this name.
    pub qualified_name: String,
    /// Area access string.
    pub access: String,
    /// Division display-file or file-list path.
    pub display_file: String,
    /// User-facing description.
    pub description: String,
    /// Nested divisions and areas in source order.
    pub children: Vec<AreaEntry<T>>,
    /// Source location of the division declaration.
    pub location: SourceLocation,
}

/// Message base format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageBaseFormat {
    /// Squish message base; this is the Maximus default.
    Squish,
    /// FidoNet `*.MSG` (SDM) message base.
    Sdm,
}

/// A recognized message-area Style value, normalized across Maximus aliases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MessageStyleFlag {
    /// Public messages are allowed.
    Public,
    /// Private messages are allowed.
    Private,
    /// The area is read-only.
    ReadOnly,
    /// Preserve high-bit message text.
    HighBit,
    /// Netmail/Matrix area.
    Netmail,
    /// Echomail area.
    EchoMail,
    /// Conference area.
    Conference,
    /// Anonymous messages are allowed.
    Anonymous,
    /// Suppress the REALNAME kludge.
    NoNameKludge,
    /// Force the user's real name.
    RealName,
    /// Force the user's alias.
    Alias,
    /// Enable message auditing.
    Audit,
    /// Hide the area from ordinary area lists.
    Hidden,
    /// Permit local file attachments.
    Attach,
    /// Skip personal-mail checking in this area.
    NoMailCheck,
    /// Explicit local distribution setting; Maximus assigns no flag to it.
    Local,
}

/// Message-area Style settings, with Maximus defaults applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageStyle {
    /// Message base format.
    pub format: MessageBaseFormat,
    /// Recognized flags in deterministic order.
    pub flags: Vec<MessageStyleFlag>,
}

impl Default for MessageStyle {
    fn default() -> Self {
        Self {
            format: MessageBaseFormat::Squish,
            flags: vec![MessageStyleFlag::Public],
        }
    }
}

/// Whether an Origin address uses the System default or an explicit address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginAddress {
    /// A `.` in Maximus means use the corresponding System address.
    SystemDefault,
    /// A syntactically valid partial or complete FTN address.
    Address(String),
}

/// Optional address and text customization for an EchoMail origin line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageOrigin {
    /// Address written to MSGID and the origin line.
    pub primary: OriginAddress,
    /// Address written to SEEN-BY.
    pub seen_by: OriginAddress,
    /// Custom origin text; empty means use the System name.
    pub text: String,
}

/// Message purge limits set by `Renum`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MessageRenum {
    /// Retain at most this many messages when renumbering.
    pub max_messages: Option<u32>,
    /// Retain messages no older than this many days.
    pub max_age_days: Option<u32>,
}

/// A menu replacement scoped to one area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaMenuName {
    /// Menu name to replace.
    pub original: String,
    /// Replacement menu name.
    pub replacement: String,
}

/// An area-specific command access override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaOverride {
    /// Menu containing the command.
    pub menu: String,
    /// Maximus command name.
    pub command: String,
    /// Access control string for the command.
    pub access: String,
    /// Optional replacement hotkey.
    pub hotkey: Option<String>,
}

/// A menu and access-control file used to barricade an area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaBarricade {
    /// Menu to show for a failed barricade check.
    pub menu: String,
    /// Barricade data file.
    pub file: String,
}

/// A parsed Maximus message-area record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageArea {
    /// Declared name qualified by enclosing divisions.
    pub name: String,
    /// Required access string, when specified.
    pub access: Option<String>,
    /// User-visible description.
    pub description: Option<String>,
    /// Squish basename or `*.MSG` directory.
    pub path: Option<String>,
    /// EchoMail tag.
    pub tag: Option<String>,
    /// Message format and Style flags.
    pub style: MessageStyle,
    /// Origin-line customization.
    pub origin: Option<MessageOrigin>,
    /// Renumbering/purge limits.
    pub renum: MessageRenum,
    /// Message attachment path.
    pub attach_path: Option<String>,
    /// Optional tracker owner text.
    pub owner: Option<String>,
    /// Area-specific menu replacements.
    pub menu_names: Vec<AreaMenuName>,
    /// Area-specific command access overrides.
    pub overrides: Vec<AreaOverride>,
    /// Barricade configuration.
    pub barricades: Vec<AreaBarricade>,
    /// Source location of the area declaration.
    pub location: SourceLocation,
}

/// Recognized file-area Type flags, normalized across Maximus aliases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileAreaFlag {
    /// Assume files exist without checking the path.
    Slow,
    /// Copy downloads to a staging directory first.
    Staged,
    /// Exclude the area from new-file scans.
    NoNew,
    /// Hide the area from ordinary area lists.
    Hidden,
    /// Use automatic date handling.
    DateAuto,
    /// Use manual date handling.
    DateManual,
    /// List file dates.
    DateList,
    /// Downloads do not count against time limits.
    FreeTime,
    /// Downloads do not count against byte limits.
    FreeBytes,
    /// Exclude the area from the global file index.
    NoIndex,
}

/// File-area Type flags with Maximus compound flags expanded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileAreaType {
    /// Recognized flags in deterministic order.
    pub flags: Vec<FileAreaFlag>,
}

/// A parsed Maximus file-area record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileArea {
    /// Declared name qualified by enclosing divisions.
    pub name: String,
    /// Required access string, when specified.
    pub access: Option<String>,
    /// User-visible description.
    pub description: Option<String>,
    /// Download directory.
    pub download: Option<String>,
    /// Upload directory.
    pub upload: Option<String>,
    /// FILES.BBS path, when it differs from the download directory.
    pub file_list: Option<String>,
    /// Area Type flags with aliases and compound values normalized.
    pub kind: FileAreaType,
    /// Area-specific menu replacements.
    pub menu_names: Vec<AreaMenuName>,
    /// Area-specific command access overrides.
    pub overrides: Vec<AreaOverride>,
    /// Barricade configuration.
    pub barricades: Vec<AreaBarricade>,
    /// Source location of the area declaration.
    pub location: SourceLocation,
}

struct DivisionFrame<T> {
    name: String,
    qualified_name: String,
    access: String,
    display_file: String,
    description: String,
    children: Vec<AreaEntry<T>>,
    location: SourceLocation,
}

struct AreaTree<T> {
    roots: Vec<AreaEntry<T>>,
    stack: Vec<DivisionFrame<T>>,
}

impl<T> Default for AreaTree<T> {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            stack: Vec::new(),
        }
    }
}

impl AreaDefinitions {
    /// Parses message areas, file areas, and their top-level division directives.
    ///
    /// # Errors
    ///
    /// Returns a source-located error for malformed area records, division nesting, styles,
    /// renumber values, origins, or modifier argument counts.
    pub fn parse(config: &SystemConfig) -> Result<Self, Diagnostic> {
        let mut result = Self::default();
        let mut message = AreaTree::default();
        let mut file = AreaTree::default();

        for item in &config.items {
            match item {
                ConfigItem::Section(section) => match section.kind {
                    SectionKind::MsgArea => {
                        let area = parse_message_area(section, &mut result.diagnostics)?;
                        let name = qualified_area_name(&message.stack, &area.name, &area.location)?;
                        message.push(AreaEntry::Area(MessageArea { name, ..area }));
                    }
                    SectionKind::FileArea => {
                        let area = parse_file_area(section, &mut result.diagnostics)?;
                        let name = qualified_area_name(&file.stack, &area.name, &area.location)?;
                        file.push(AreaEntry::Area(FileArea { name, ..area }));
                    }
                    _ => {}
                },
                ConfigItem::Directive(directive) => {
                    if directive.keyword.is_keyword("MsgDivisionBegin") {
                        message.begin(directive)?;
                    } else if directive.keyword.is_keyword("MsgDivisionEnd") {
                        message.end(directive)?;
                    } else if directive.keyword.is_keyword("FileDivisionBegin") {
                        file.begin(directive)?;
                    } else if directive.keyword.is_keyword("FileDivisionEnd") {
                        file.end(directive)?;
                    }
                }
            }
        }

        message.finish()?;
        file.finish()?;
        result.message = message.roots;
        result.file = file.roots;
        Ok(result)
    }
}

impl<T> AreaTree<T> {
    fn push(&mut self, entry: AreaEntry<T>) {
        if let Some(frame) = self.stack.last_mut() {
            frame.children.push(entry);
        } else {
            self.roots.push(entry);
        }
    }

    fn begin(&mut self, directive: &Directive) -> Result<(), Diagnostic> {
        let [name, access, display_file, description @ ..] = directive.arguments.as_slice() else {
            return Err(error(
                directive,
                "division requires a name, access, display-file path, and description",
            ));
        };
        validate_area_name(name, directive)?;
        if description.is_empty() {
            return Err(error(
                directive,
                "division requires a name, access, display-file path, and description",
            ));
        }
        if display_file.text.is_empty() || join_tokens(description).is_empty() {
            return Err(error(
                directive,
                "division display-file path and description must not be empty",
            ));
        }
        let qualified_name = self
            .stack
            .iter()
            .map(|frame| frame.name.as_str())
            .chain(std::iter::once(name.text.as_str()))
            .collect::<Vec<_>>()
            .join(".");
        self.stack.push(DivisionFrame {
            name: name.text.clone(),
            qualified_name,
            access: access.text.clone(),
            display_file: display_file.text.clone(),
            description: join_tokens(description),
            children: Vec::new(),
            location: directive.keyword.location.clone(),
        });
        Ok(())
    }

    fn end(&mut self, directive: &Directive) -> Result<(), Diagnostic> {
        if !directive.arguments.is_empty() {
            return Err(error(directive, "division end does not take arguments"));
        }
        let Some(frame) = self.stack.pop() else {
            return Err(error(directive, "division end without an open division"));
        };
        self.push(AreaEntry::Division(AreaDivision {
            name: frame.name,
            qualified_name: frame.qualified_name,
            access: frame.access,
            display_file: frame.display_file,
            description: frame.description,
            children: frame.children,
            location: frame.location,
        }));
        Ok(())
    }

    fn finish(&self) -> Result<(), Diagnostic> {
        if let Some(frame) = self.stack.last() {
            return Err(Diagnostic::error(
                frame.location.clone(),
                format!("unclosed division `{}`", frame.qualified_name),
            ));
        }
        Ok(())
    }
}

fn qualified_area_name<T>(
    stack: &[DivisionFrame<T>],
    name: &str,
    location: &SourceLocation,
) -> Result<String, Diagnostic> {
    if name.contains('.') {
        return Err(Diagnostic::error(
            location.clone(),
            "area name cannot contain `.`",
        ));
    }
    Ok(stack
        .iter()
        .map(|frame| frame.name.as_str())
        .chain(std::iter::once(name))
        .collect::<Vec<_>>()
        .join("."))
}

fn parse_message_area(
    section: &Section,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<MessageArea, Diagnostic> {
    let name = section_name(section)?;
    let mut area = MessageArea {
        name,
        access: None,
        description: None,
        path: None,
        tag: None,
        style: MessageStyle {
            format: MessageBaseFormat::Squish,
            flags: Vec::new(),
        },
        origin: None,
        renum: MessageRenum::default(),
        attach_path: None,
        owner: None,
        menu_names: Vec::new(),
        overrides: Vec::new(),
        barricades: Vec::new(),
        location: section.header.keyword.location.clone(),
    };

    for directive in &section.directives {
        match directive.keyword.text.to_ascii_lowercase().as_str() {
            "acs" => area.access = Some(required_text(directive, "access string")?),
            "desc" | "description" => {
                area.description = Some(required_text(directive, "description")?);
            }
            "path" => area.path = Some(required_text(directive, "message path")?),
            "tag" => area.tag = Some(required_single(directive, "EchoMail tag")?),
            "style" => parse_message_style(&mut area.style, directive, diagnostics),
            "origin" => area.origin = Some(parse_origin(directive)?),
            "renum" => parse_renum(&mut area.renum, directive)?,
            "attachpath" => area.attach_path = Some(required_text(directive, "attachment path")?),
            "owner" => area.owner = Some(required_text(directive, "owner")?),
            "menuname" => area.menu_names.push(parse_menu_name(directive)?),
            "override" => area.overrides.push(parse_override(directive)?),
            "barricade" => area.barricades.push(parse_barricade(directive)?),
            "app" | "application" => {}
            _ => warn_unknown(diagnostics, directive),
        }
    }

    if !area
        .style
        .flags
        .iter()
        .any(|flag| matches!(flag, MessageStyleFlag::Public | MessageStyleFlag::Private))
    {
        area.style.flags.push(MessageStyleFlag::Public);
    }
    Ok(area)
}

fn parse_file_area(
    section: &Section,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<FileArea, Diagnostic> {
    let mut area = FileArea {
        name: section_name(section)?,
        access: None,
        description: None,
        download: None,
        upload: None,
        file_list: None,
        kind: FileAreaType::default(),
        menu_names: Vec::new(),
        overrides: Vec::new(),
        barricades: Vec::new(),
        location: section.header.keyword.location.clone(),
    };

    for directive in &section.directives {
        match directive.keyword.text.to_ascii_lowercase().as_str() {
            "acs" => area.access = Some(required_text(directive, "access string")?),
            "desc" | "description" => {
                area.description = Some(required_text(directive, "description")?);
            }
            "download" => area.download = Some(required_text(directive, "download path")?),
            "upload" => area.upload = Some(required_text(directive, "upload path")?),
            "filelist" => area.file_list = Some(required_text(directive, "file-list path")?),
            "type" => parse_file_type(&mut area.kind, directive, diagnostics),
            "menuname" => area.menu_names.push(parse_menu_name(directive)?),
            "override" => area.overrides.push(parse_override(directive)?),
            "barricade" => area.barricades.push(parse_barricade(directive)?),
            "app" | "application" => {}
            _ => warn_unknown(diagnostics, directive),
        }
    }
    Ok(area)
}

fn section_name(section: &Section) -> Result<String, Diagnostic> {
    let [name] = section.header.arguments.as_slice() else {
        return Err(Diagnostic::error(
            section.header.keyword.location.clone(),
            "area section requires exactly one name",
        ));
    };
    validate_area_name(name, &section.header)?;
    Ok(name.text.clone())
}

fn validate_area_name(name: &Token, directive: &Directive) -> Result<(), Diagnostic> {
    if name.text.contains('.') {
        return Err(Diagnostic::error(
            name.location.clone(),
            "area or division name cannot contain `.`",
        ));
    }
    if name.text.is_empty() {
        return Err(error(directive, "area or division name must not be empty"));
    }
    Ok(())
}

fn parse_message_style(
    style: &mut MessageStyle,
    directive: &Directive,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for value in &directive.arguments {
        let normalized = value.text.to_ascii_lowercase();
        match normalized.as_str() {
            "squish" => style.format = MessageBaseFormat::Squish,
            "*.msg" | "sdm" => style.format = MessageBaseFormat::Sdm,
            "pvt" | "private" => add_flag(&mut style.flags, MessageStyleFlag::Private),
            "pub" | "public" => add_flag(&mut style.flags, MessageStyleFlag::Public),
            "readonly" => add_flag(&mut style.flags, MessageStyleFlag::ReadOnly),
            "hibit" | "highbit" => add_flag(&mut style.flags, MessageStyleFlag::HighBit),
            "net" | "matrix" => add_flag(&mut style.flags, MessageStyleFlag::Netmail),
            "echo" | "echomail" => add_flag(&mut style.flags, MessageStyleFlag::EchoMail),
            "conf" | "conference" => add_flag(&mut style.flags, MessageStyleFlag::Conference),
            "loc" | "local" => add_flag(&mut style.flags, MessageStyleFlag::Local),
            "anon" | "anonymous" => add_flag(&mut style.flags, MessageStyleFlag::Anonymous),
            "nonamekludge" => add_flag(&mut style.flags, MessageStyleFlag::NoNameKludge),
            "realname" => add_flag(&mut style.flags, MessageStyleFlag::RealName),
            "alias" => add_flag(&mut style.flags, MessageStyleFlag::Alias),
            "audit" => add_flag(&mut style.flags, MessageStyleFlag::Audit),
            "hidden" => add_flag(&mut style.flags, MessageStyleFlag::Hidden),
            "attach" => add_flag(&mut style.flags, MessageStyleFlag::Attach),
            "nomailcheck" => add_flag(&mut style.flags, MessageStyleFlag::NoMailCheck),
            _ => diagnostics.push(Diagnostic {
                location: value.location.clone(),
                severity: Severity::Warning,
                message: format!("unknown message-area Style value: {}", value.text),
            }),
        }
    }
}

fn parse_file_type(
    kind: &mut FileAreaType,
    directive: &Directive,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for value in &directive.arguments {
        match value.text.to_ascii_lowercase().as_str() {
            "slow" => add_flag(&mut kind.flags, FileAreaFlag::Slow),
            "staged" => add_flag(&mut kind.flags, FileAreaFlag::Staged),
            "nonew" => add_flag(&mut kind.flags, FileAreaFlag::NoNew),
            "cd" => {
                add_flag(&mut kind.flags, FileAreaFlag::Slow);
                add_flag(&mut kind.flags, FileAreaFlag::Staged);
                add_flag(&mut kind.flags, FileAreaFlag::NoNew);
            }
            "hidden" => add_flag(&mut kind.flags, FileAreaFlag::Hidden),
            "dateauto" => add_flag(&mut kind.flags, FileAreaFlag::DateAuto),
            "datemanual" => add_flag(&mut kind.flags, FileAreaFlag::DateManual),
            "datelist" => add_flag(&mut kind.flags, FileAreaFlag::DateList),
            "freetime" => add_flag(&mut kind.flags, FileAreaFlag::FreeTime),
            "freesize" | "freebytes" => add_flag(&mut kind.flags, FileAreaFlag::FreeBytes),
            "free" => {
                add_flag(&mut kind.flags, FileAreaFlag::FreeTime);
                add_flag(&mut kind.flags, FileAreaFlag::FreeBytes);
            }
            "noindex" => add_flag(&mut kind.flags, FileAreaFlag::NoIndex),
            _ => diagnostics.push(Diagnostic {
                location: value.location.clone(),
                severity: Severity::Warning,
                message: format!("unknown file-area Type value: {}", value.text),
            }),
        }
    }
}

fn parse_origin(directive: &Directive) -> Result<MessageOrigin, Diagnostic> {
    let [primary, seen_by, text @ ..] = directive.arguments.as_slice() else {
        return Err(error(
            directive,
            "Origin requires primary and SEEN-BY addresses",
        ));
    };
    Ok(MessageOrigin {
        primary: parse_origin_address(primary)?,
        seen_by: parse_origin_address(seen_by)?,
        text: join_tokens(text),
    })
}

fn parse_origin_address(token: &Token) -> Result<OriginAddress, Diagnostic> {
    if token.text == "." {
        return Ok(OriginAddress::SystemDefault);
    }
    let zero = FtnAddress {
        zone: 0,
        net: 0,
        node: 0,
        point: 0,
        domain: None,
    };
    FtnAddress::parse_relative(&token.text, &zero).map_err(|_| {
        Diagnostic::error(
            token.location.clone(),
            format!("invalid Origin address `{}`", token.text),
        )
    })?;
    Ok(OriginAddress::Address(token.text.clone()))
}

fn parse_renum(renum: &mut MessageRenum, directive: &Directive) -> Result<(), Diagnostic> {
    let [mode, amount] = directive.arguments.as_slice() else {
        return Err(error(directive, "Renum requires Max|Days and a number"));
    };
    let amount = amount.text.parse::<u32>().map_err(|_| {
        Diagnostic::error(
            amount.location.clone(),
            "Renum value must be a non-negative integer",
        )
    })?;
    match mode.text.to_ascii_lowercase().as_str() {
        "max" => renum.max_messages = Some(amount),
        "days" => renum.max_age_days = Some(amount),
        _ => {
            return Err(Diagnostic::error(
                mode.location.clone(),
                "Renum mode must be Max or Days",
            ));
        }
    }
    Ok(())
}

fn parse_menu_name(directive: &Directive) -> Result<AreaMenuName, Diagnostic> {
    let [original, replacement] = directive.arguments.as_slice() else {
        return Err(error(
            directive,
            "MenuName requires an original and replacement menu",
        ));
    };
    Ok(AreaMenuName {
        original: original.text.clone(),
        replacement: replacement.text.clone(),
    })
}

fn parse_override(directive: &Directive) -> Result<AreaOverride, Diagnostic> {
    let [menu, command, access, hotkey @ ..] = directive.arguments.as_slice() else {
        return Err(error(
            directive,
            "Override requires a menu, command, and access string",
        ));
    };
    if hotkey.len() > 1 {
        return Err(error(directive, "Override accepts at most one hotkey"));
    }
    Ok(AreaOverride {
        menu: menu.text.clone(),
        command: command.text.clone(),
        access: access.text.clone(),
        hotkey: hotkey.first().map(|token| token.text.clone()),
    })
}

fn parse_barricade(directive: &Directive) -> Result<AreaBarricade, Diagnostic> {
    let [menu, file] = directive.arguments.as_slice() else {
        return Err(error(
            directive,
            "Barricade requires a menu and data-file path",
        ));
    };
    Ok(AreaBarricade {
        menu: menu.text.clone(),
        file: file.text.clone(),
    })
}

fn required_single(directive: &Directive, description: &str) -> Result<String, Diagnostic> {
    let [value] = directive.arguments.as_slice() else {
        return Err(error(
            directive,
            format!("{} requires exactly one value", directive.keyword.text),
        ));
    };
    if value.text.is_empty() {
        return Err(Diagnostic::error(
            value.location.clone(),
            format!("{description} must not be empty"),
        ));
    }
    Ok(value.text.clone())
}

fn required_text(directive: &Directive, description: &str) -> Result<String, Diagnostic> {
    if directive.arguments.is_empty() {
        return Err(error(
            directive,
            format!("{} requires a {description}", directive.keyword.text),
        ));
    }
    Ok(join_tokens(&directive.arguments))
}

fn join_tokens(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn add_flag<T: Copy + PartialEq>(flags: &mut Vec<T>, flag: T) {
    if !flags.contains(&flag) {
        flags.push(flag);
    }
}

fn warn_unknown(diagnostics: &mut Vec<Diagnostic>, directive: &Directive) {
    diagnostics.push(Diagnostic {
        location: directive.keyword.location.clone(),
        severity: Severity::Warning,
        message: format!("unknown area keyword: {}", directive.keyword.text),
    });
}

fn error(directive: &Directive, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(directive.keyword.location.clone(), message)
}
