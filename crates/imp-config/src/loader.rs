use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

use imp_paths::SysPath;

use crate::{Diagnostic, Severity, SourceLocation, Token, lex};

/// A line of configuration before keyword-specific interpretation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    /// Directive name with original spelling and location.
    pub keyword: Token,
    /// Remaining tokens on the line, in order.
    pub arguments: Vec<Token>,
}

impl Directive {
    /// Whether this statement is recognized by the control-file framework in its section.
    pub fn recognized_in(&self, section: Option<SectionKind>) -> bool {
        let token = directive_name(section, self);
        (!token.quoted && is_known(section, &token.text.to_ascii_lowercase()))
            || (matches!(section, None | Some(SectionKind::System))
                && crate::v3_control::is_v4_root(self))
    }
}

/// The block types recognized by the control-file framework.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionKind {
    /// System settings.
    System,
    /// Legacy modem and serial settings.
    Equipment,
    /// FTN and netmail settings.
    Matrix,
    /// BBS session settings.
    Session,
    /// Color definitions.
    Colors,
    /// Offline reader settings.
    Reader,
    /// Available languages.
    Language,
    /// Named privilege class.
    Access,
    /// Named message area.
    MsgArea,
    /// Named file area.
    FileArea,
    /// Named menu.
    Menu,
    /// Named external protocol.
    Protocol,
    /// Generic extension section.
    Extension,
}

impl SectionKind {
    fn from_keyword(token: &Token) -> Option<Self> {
        if token.quoted {
            return None;
        }
        Some(match token.text.to_ascii_lowercase().as_str() {
            "system" => Self::System,
            "equipment" => Self::Equipment,
            "matrix" => Self::Matrix,
            "session" => Self::Session,
            "color" | "colour" | "colors" | "colours" => Self::Colors,
            "reader" => Self::Reader,
            "language" => Self::Language,
            "access" => Self::Access,
            "msgarea" => Self::MsgArea,
            "filearea" => Self::FileArea,
            "menu" => Self::Menu,
            "protocol" => Self::Protocol,
            "section" => Self::Extension,
            _ => return None,
        })
    }

    fn is_named(self) -> bool {
        matches!(
            self,
            Self::Access | Self::MsgArea | Self::FileArea | Self::Menu | Self::Protocol
        )
    }
}

/// A complete block and its source-ordered directive lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// Recognized section type.
    pub kind: SectionKind,
    /// Opening directive, including any name or header text.
    pub header: Directive,
    /// Body directives. Obsolete directives are omitted.
    pub directives: Vec<Directive>,
    /// Location of the closing `End` line.
    pub end: SourceLocation,
}

/// A top-level item in the expanded control file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigItem {
    /// A directive outside any block.
    Directive(Directive),
    /// A recognized block.
    Section(Section),
}

/// The source-aware configuration loaded from an entry control file.
///
/// This is the structural model; setting-specific parsers build on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemConfig {
    /// Canonical entry filename.
    pub entry: PathBuf,
    /// Control files in visit order; repeated includes appear repeatedly.
    pub files: Vec<PathBuf>,
    /// Top-level directives and blocks, with includes expanded in place.
    pub items: Vec<ConfigItem>,
}

impl SystemConfig {
    /// Loads an entry control file, or `max.ctl` in a system directory.
    ///
    /// # Errors
    ///
    /// Returns a located error on invalid syntax or an I/O or include failure.
    pub fn load(path: impl AsRef<Path>) -> Result<(Self, Vec<Diagnostic>), Diagnostic> {
        Self::load_with_reader(path, |file| fs::read(file))
    }

    /// Loads a control tree with a caller-provided byte source for each resolved control file.
    /// Include resolution still uses the real system directory and its path policy.
    ///
    /// # Errors
    ///
    /// Returns a located error for invalid syntax, include resolution or a failed read.
    pub fn load_with_reader(
        path: impl AsRef<Path>,
        mut read: impl FnMut(&Path) -> io::Result<Vec<u8>>,
    ) -> Result<(Self, Vec<Diagnostic>), Diagnostic> {
        Self::load_system(path.as_ref(), None, &mut read)
    }

    /// Loads proposed contents in place of the entry control file without writing them.
    /// Includes still come from disk and resolve relative to the real system directory.
    ///
    /// # Errors
    ///
    /// As [`Self::load`], including if the existing entry cannot be resolved.
    pub fn load_with_contents(
        path: impl AsRef<Path>,
        contents: &[u8],
    ) -> Result<(Self, Vec<Diagnostic>), Diagnostic> {
        Self::load_system(path.as_ref(), Some(contents), &mut |file| fs::read(file))
    }

    fn load_system(
        path: &Path,
        contents: Option<&[u8]>,
        read: &mut dyn FnMut(&Path) -> io::Result<Vec<u8>>,
    ) -> Result<(Self, Vec<Diagnostic>), Diagnostic> {
        let directory_entry;
        let path = if path.is_dir() {
            directory_entry = SysPath::new(path)
                .and_then(|resolver| resolver.resolve_existing("max.ctl"))
                .map_err(|error| Diagnostic::error(start(path), error.to_string()))?;
            &directory_entry
        } else {
            path
        };
        let entry = canonical_entry(path)?;
        let root = entry.parent().unwrap_or(&entry);
        let resolver = SysPath::new(root)
            .map_err(|error| Diagnostic::error(start(path), error.to_string()))?;
        Self::load_entry(&entry, &resolver, contents, read)
    }

    /// Loads an entry control file using an explicit system-root and remap policy for includes.
    /// The entry path itself is supplied directly by the caller.
    ///
    /// # Errors
    ///
    /// Returns a located error on invalid syntax or an I/O or include failure.
    pub fn load_with_resolver(
        entry: impl AsRef<Path>,
        resolver: &SysPath,
    ) -> Result<(Self, Vec<Diagnostic>), Diagnostic> {
        Self::load_entry(
            &canonical_entry(entry.as_ref())?,
            resolver,
            None,
            &mut |file| fs::read(file),
        )
    }

    fn load_entry(
        entry: &Path,
        resolver: &SysPath,
        contents: Option<&[u8]>,
        read: &mut dyn FnMut(&Path) -> io::Result<Vec<u8>>,
    ) -> Result<(Self, Vec<Diagnostic>), Diagnostic> {
        let mut loader = Loader {
            resolver,
            read,
            active: Vec::new(),
            reported: HashSet::new(),
            diagnostics: Vec::new(),
            config: Self {
                entry: entry.to_owned(),
                files: Vec::new(),
                items: Vec::new(),
            },
        };
        if let Some(bytes) = contents {
            loader.parse_file(entry, bytes)?;
        } else {
            loader.read(entry, &start(entry))?;
        }
        Ok((loader.config, loader.diagnostics))
    }
}

fn canonical_entry(path: &Path) -> Result<PathBuf, Diagnostic> {
    fs::canonicalize(path).map_err(|error| {
        Diagnostic::error(start(path), format!("cannot open control file: {error}"))
    })
}

fn start(file: &Path) -> SourceLocation {
    SourceLocation {
        file: file.to_owned(),
        line: 1,
        column: 1,
    }
}

struct Loader<'a> {
    resolver: &'a SysPath,
    read: &'a mut dyn FnMut(&Path) -> io::Result<Vec<u8>>,
    active: Vec<PathBuf>,
    reported: HashSet<(bool, String)>,
    diagnostics: Vec<Diagnostic>,
    config: SystemConfig,
}

impl Loader<'_> {
    fn read(&mut self, path: &Path, site: &SourceLocation) -> Result<(), Diagnostic> {
        if self.active.iter().any(|active| active == path) {
            let chain = self
                .active
                .iter()
                .map(PathBuf::as_path)
                .chain([path])
                .map(|file| file.display().to_string())
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(Diagnostic::error(
                site.clone(),
                format!("include cycle: {chain}"),
            ));
        }
        if self.active.len() >= 64 {
            return Err(Diagnostic::error(
                site.clone(),
                "include nesting exceeds 64 files",
            ));
        }
        let bytes = (self.read)(path).map_err(|error| {
            Diagnostic::error(
                site.clone(),
                format!("cannot read {}: {error}", path.display()),
            )
        })?;
        self.parse_file(path, &bytes)
    }

    fn parse_file(&mut self, path: &Path, bytes: &[u8]) -> Result<(), Diagnostic> {
        let lines = lex(path, bytes)?;
        self.active.push(path.to_owned());
        self.config.files.push(path.to_owned());
        let result = self.parse(lines);
        self.active.pop();
        result
    }

    fn parse(&mut self, lines: Vec<Vec<Token>>) -> Result<(), Diagnostic> {
        let mut section: Option<Section> = None;
        for line in lines {
            let mut tokens = line.into_iter();
            let Some(keyword) = tokens.next() else {
                continue;
            };
            let directive = Directive {
                keyword,
                arguments: tokens.collect(),
            };
            if directive.keyword.is_keyword("end") {
                let mut current = section.take().ok_or_else(|| {
                    Diagnostic::error(
                        directive.keyword.location.clone(),
                        "End without an open section",
                    )
                })?;
                if let Some(kind) = directive.arguments.first()
                    && current.kind != SectionKind::Extension
                    && SectionKind::from_keyword(kind) != Some(current.kind)
                {
                    return Err(Diagnostic::error(
                        kind.location.clone(),
                        format!("expected End {}", current.header.keyword.text),
                    ));
                }
                current.end = directive.keyword.location;
                self.config.items.push(ConfigItem::Section(current));
            } else if let Some(current) = section.as_mut() {
                if directive.keyword.is_keyword("include") && current.kind != SectionKind::Extension
                {
                    return Err(Diagnostic::error(
                        directive.keyword.location,
                        "Include is only allowed outside sections",
                    ));
                }
                if current.kind == SectionKind::Extension
                    || self.keep(&directive, Some(current.kind))
                {
                    current.directives.push(directive);
                }
            } else if directive.keyword.is_keyword("include") {
                self.include(&directive)?;
            } else if let Some(kind) = SectionKind::from_keyword(&directive.keyword) {
                if kind.is_named()
                    && directive
                        .arguments
                        .first()
                        .is_none_or(|token| token.text.is_empty())
                {
                    return Err(Diagnostic::error(
                        directive.keyword.location,
                        "section requires a name",
                    ));
                }
                section = Some(Section {
                    kind,
                    end: directive.keyword.location.clone(),
                    header: directive,
                    directives: Vec::new(),
                });
            } else if self.keep(&directive, None) {
                self.config.items.push(ConfigItem::Directive(directive));
            }
        }
        if let Some(current) = section {
            return Err(Diagnostic::error(
                current.header.keyword.location,
                format!("unclosed {} section", current.header.keyword.text),
            ));
        }
        Ok(())
    }

    fn include(&mut self, directive: &Directive) -> Result<(), Diagnostic> {
        let [target] = directive.arguments.as_slice() else {
            let site = directive.arguments.get(1).unwrap_or(&directive.keyword);
            return Err(Diagnostic::error(
                site.location.clone(),
                "Include requires exactly one path",
            ));
        };
        let path = self
            .resolver
            .resolve_existing(&target.text)
            .map_err(|error| {
                Diagnostic::error(
                    target.location.clone(),
                    format!("cannot resolve Include: {error}"),
                )
            })?;
        self.read(&path, &target.location)
    }

    fn keep(&mut self, directive: &Directive, section: Option<SectionKind>) -> bool {
        let token = directive_name(section, directive);
        let keyword = token.text.to_ascii_lowercase();
        let obsolete = !token.quoted && is_obsolete(section, &keyword);
        let known = directive.recognized_in(section);
        if (obsolete || !known) && self.reported.insert((obsolete, keyword)) {
            let (severity, reason) = if obsolete {
                (Severity::Info, "obsolete keyword ignored")
            } else {
                (Severity::Warning, "unknown keyword")
            };
            self.diagnostics.push(Diagnostic {
                location: token.location.clone(),
                severity,
                message: format!("{reason}: {}", token.text),
            });
        }
        !obsolete
    }
}

fn directive_name(section: Option<SectionKind>, directive: &Directive) -> &Token {
    if section == Some(SectionKind::Menu) {
        std::iter::once(&directive.keyword)
            .chain(&directive.arguments)
            .find(|token| !is_menu_modifier(token))
            .unwrap_or(&directive.keyword)
    } else {
        &directive.keyword
    }
}

fn is_menu_modifier(token: &Token) -> bool {
    const MODIFIERS: &str =
        "ctl nodsp nocls then stay else usrlocal usrremote reread rip norip local echo matrix conf";
    MODIFIERS
        .split_ascii_whitespace()
        .any(|word| token.is_keyword(word))
}

fn is_obsolete(section: Option<SectionKind>, keyword: &str) -> bool {
    in_words(obsolete_words(section), keyword)
}

fn obsolete_words(section: Option<SectionKind>) -> &'static str {
    match section {
        Some(SectionKind::Equipment) => {
            "answer baud busy connect fossil handshaking init local mask modem no output ring send"
        }
        Some(SectionKind::System) | None => {
            "answer baud busy dos fossil mcp modem multitasker reboot swap video version14 version17"
        }
        _ => "",
    }
}

fn is_known(section: Option<SectionKind>, keyword: &str) -> bool {
    if section == Some(SectionKind::Extension) {
        return true;
    }
    in_words(known_words(section), keyword)
}

fn known_words(section: Option<SectionKind>) -> &'static str {
    use SectionKind::{
        Access, Colors, Equipment, Extension, FileArea, Language, Matrix, Menu, MsgArea, Protocol,
        Reader, Session, System,
    };
    let words = match section {
        None => {
            "app application areafix door max20area messagedata filedata msgdivisionbegin msgdivisionend filedivisionbegin filedivisionend"
        }
        Some(System) => {
            "admin app application areafix ban binkp charset debug door event file idle listen log name no nodes path rlogin snoop ssh sysop task uses"
        }
        Some(Equipment) => "app application",
        Some(Matrix) => {
            "address after app application ask assume echomail edit fidouser gate log message netinfo nodelist path seenby send show"
        }
        Some(Session) => {
            "after alias app application archiver area arrow ask attach capture change charset chat check comment define directories disable download edit errorlevel external file filedata filelist first format free input kill log logon mailchecker maxed maxmsgsize menu message messagedata min no phone protocol protocolctl reply rip save stage statusline time timelimit track upload userlist uses view virus welcome yell ratio strict"
        }
        Some(Colors) => "status popup wfc",
        Some(Reader) => "app application archivers max packet phone work",
        Some(Language) => "app application language",
        Some(Access) => {
            "alias app application calls cume desc description file filecountlimit filelimit fileratio flags free key level loginfile logon logonbaud mail mailflags oldpriv ratiofree reward time uploadreward user userflags xfer xferbaud"
        }
        Some(MsgArea) => {
            "acs app application attach barricade desc description division kill menuname origin override owner path renum style tag type"
        }
        Some(FileArea) => {
            "acs app application barricade desc description division download filelist filesbbs menuname override path style tag type upload"
        }
        Some(Menu) => concat!(
            "app application headerfile menucolor menucolour menufile menuheader menulength optionwidth reset silentmenuheader statistics title ",
            "chat_cb chat_page chat_pvt chat_toggle chg_alias chg_archiver chg_city chg_clear chg_editor chg_fsr chg_help ",
            "chg_hotkeys chg_ibm chg_language chg_length chg_more chg_nulls chg_password chg_phone chg_protocol ",
            "chg_rip chg_tabs chg_userlist chg_video chg_width chg_charset chg_colour chg_ssh_keys display_file display_menu edit_abort edit_continue ",
            "edit_delete edit_edit edit_from edit_handling edit_insert edit_list edit_quote edit_save edit_subj edit_to ",
            "file_contents file_download file_hurl file_kill file_locate file_newfiles file_override file_raw file_tag ",
            "file_titles file_upload file_view goodbye mex msg_browse msg_change msg_current msg_download_attach ",
            "msg_edit_user msg_enter msg_forward msg_hurl msg_kill msg_kludges msg_list msg_reply msg_reply_area ",
            "msg_restrict msg_tag msg_unreceive msg_upload msg_upload_qwk msg_xport read_diskfile read_next ",
            "read_nonstop read_original read_previous read_reply user_editor userlist version who_is_on",
            " chg_realname clear_stacked climax cls file file_area file_newfiles if key_poke leave_comment ",
            "link_menu menupath message msg_area msg_checkmail msg_inquire msg_scan msg_track other press_enter ",
            "read_individual return same_direction xtern_chain xtern_concur xtern_dos xtern_erlvl xtern_os2 ",
            "xtern_run xtern_shell yell",
        ),
        Some(Protocol) => {
            "app application controlfile descriptword downloadcmd downloadkeyword downloadstring filenameword logfile type uploadcmd uploadkeyword uploadstring"
        }
        Some(Extension) => "",
    };
    words
}

fn in_words(words: &str, keyword: &str) -> bool {
    words.split_ascii_whitespace().any(|word| word == keyword)
}

#[cfg(test)]
mod tests {
    use super::{SectionKind, known_words, obsolete_words};
    use crate::MenuCommand;

    const KEYWORD_REFERENCE: &str = concat!(
        include_str!("../../../docs/v3-reference/config-keywords.md"),
        include_str!("../../../docs/v3-reference/config-syntax.md"),
        include_str!("../../../docs/v3-reference/areas.md"),
        include_str!("../../../docs/v3-reference/access.md"),
        include_str!("../../../docs/v3-reference/menu-commands.md"),
        include_str!("../../../docs/v3-reference/transfer-config.md"),
        include_str!("../../../docs/v3-reference/language-files.md"),
        include_str!("../../../docs/v3-reference/events.md"),
    );

    fn missing_keywords<'a>(keywords: impl Iterator<Item = &'a str>) -> Vec<String> {
        keywords
            .filter(|keyword| {
                !KEYWORD_REFERENCE
                    .to_ascii_lowercase()
                    .contains(&format!("`{keyword}`"))
            })
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn every_structural_parser_keyword_is_documented() {
        let mut missing = Vec::new();
        for section in [
            None,
            Some(SectionKind::System),
            Some(SectionKind::Equipment),
            Some(SectionKind::Matrix),
            Some(SectionKind::Session),
            Some(SectionKind::Colors),
            Some(SectionKind::Reader),
            Some(SectionKind::Language),
            Some(SectionKind::Access),
            Some(SectionKind::MsgArea),
            Some(SectionKind::FileArea),
            Some(SectionKind::Menu),
            Some(SectionKind::Protocol),
        ] {
            missing.extend(missing_keywords(
                known_words(section).split_ascii_whitespace(),
            ));
            missing.extend(missing_keywords(
                obsolete_words(section).split_ascii_whitespace(),
            ));
        }
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "parser keywords missing from the configuration reference: {missing:?}"
        );
    }

    #[test]
    fn every_menu_command_keyword_is_documented() {
        let missing = missing_keywords(MenuCommand::keywords().iter().map(|(keyword, _)| *keyword));
        assert!(
            missing.is_empty(),
            "menu command keywords missing from the configuration reference: {missing:?}"
        );
    }
}
