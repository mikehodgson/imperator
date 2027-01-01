//! Semantic parser for Maximus `menus.ctl` menu definitions.

use crate::SystemConfig;
use crate::{
    ConfigItem, Diagnostic, Directive, Section, SectionKind, Severity, SourceLocation, Token,
};

/// A Maximus menu command, carrying the legacy `option` enumeration value as its discriminant.
///
/// Each value is the number stored in a compiled Maximus `.mnu` option record, so it must not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum MenuCommand {
    /// `Display_Menu`: switch to the named menu.
    DisplayMenu = 101,
    /// `Display_File`: show a display file.
    DisplayFile = 102,
    /// `Message`: legacy jump to the message section.
    Message = 103,
    /// `File`: legacy jump to the file section.
    File = 104,
    /// `Other`: legacy jump to the "other" section.
    Other = 105,
    /// `Press_Enter`: wait for Enter.
    PressEnter = 106,
    /// `Key_Poke`: insert keystrokes into the input buffer.
    KeyPoke = 107,
    /// `Clear_Stacked`: discard stacked keystrokes.
    ClearStacked = 108,
    /// `If`: evaluate a condition for later `Then`/`Else` options.
    If = 109,
    /// `MenuPath`: change the directory used to find menus.
    MenuPath = 110,
    /// `Cls`: clear the screen.
    Cls = 111,
    /// `MEX`: run a MEX program.
    Mex = 112,
    /// `Link_Menu`: enter a menu and remember the caller for `Return`.
    LinkMenu = 113,
    /// `Return`: return to the menu that issued `Link_Menu`.
    Return = 114,
    /// `Xtern_Erlvl`: dispatch a named or numbered shared command action.
    XternErlvl = 201,
    /// `Xtern_Dos` (aliases `Xtern_OS2`, `Xtern_Shell`): run an external program.
    XternDos = 202,
    /// `Xtern_Run`: run an external program.
    XternRun = 203,
    /// `Xtern_Chain`: run an external program and end the call on success.
    XternChain = 204,
    /// `Xtern_Concur`: run a concurrent program (unsupported in Imperator).
    XternConcur = 205,
    /// `Goodbye`: log off.
    Goodbye = 301,
    /// `Statistics`: show system statistics (named in Imperator; Maximus reserves this code).
    Statistics = 302,
    /// `Yell`: page the sysop.
    Yell = 303,
    /// `Userlist`: list users.
    Userlist = 304,
    /// `Version`: display version information.
    Version = 305,
    /// `User_Editor`: sysop user editor.
    UserEditor = 306,
    /// `Leave_Comment`: write a message to the sysop.
    LeaveComment = 307,
    /// `Climax`: legacy command with no Maximus behaviour.
    Climax = 308,
    /// `Same_Direction`: read the next message in the current direction.
    SameDirection = 401,
    /// `Read_Next`: read the next message.
    ReadNext = 402,
    /// `Read_Previous`: read the previous message.
    ReadPrevious = 403,
    /// `Msg_Enter`: enter a new message.
    MsgEnter = 404,
    /// `Msg_Reply`: reply to the current message.
    MsgReply = 405,
    /// `Read_Nonstop`: read messages without pausing.
    ReadNonstop = 406,
    /// `Read_Original`: read the message this one replies to.
    ReadOriginal = 407,
    /// `Read_Reply`: read the reply to this message.
    ReadReply = 408,
    /// `Msg_List`: brief message listing.
    MsgList = 409,
    /// `Msg_Scan`: scan message headers.
    MsgScan = 410,
    /// `Msg_Inquire`: search messages.
    MsgInquire = 411,
    /// `Msg_Kill`: delete a message.
    MsgKill = 412,
    /// `Msg_Hurl`: move a message to another area.
    MsgHurl = 413,
    /// `Msg_Forward`: copy a message to another recipient.
    MsgForward = 414,
    /// `Msg_Upload`: upload a message body.
    MsgUpload = 415,
    /// `Msg_Xport`: export a message to disk.
    MsgXport = 416,
    /// `Read_Individual`: read a message by number.
    ReadIndividual = 417,
    /// `Msg_Checkmail`: check for personal mail.
    MsgCheckmail = 418,
    /// `Msg_Change`: edit an existing message.
    MsgChange = 419,
    /// `Msg_Tag`: tag message areas for offline reading.
    MsgTag = 420,
    /// `Msg_Browse`: browse or download messages.
    MsgBrowse = 421,
    /// `Msg_Current`: redisplay the current message.
    MsgCurrent = 422,
    /// `Msg_Edit_User`: edit the author of the current message.
    MsgEditUser = 423,
    /// `Msg_Upload_QWK`: upload QWK replies.
    MsgUploadQwk = 424,
    /// `Msg_Kludges`: toggle display of kludge lines.
    MsgKludges = 425,
    /// `Msg_Unreceive`: clear the received flag.
    MsgUnreceive = 426,
    /// `Msg_Restrict`: restrict offline downloads by date.
    MsgRestrict = 427,
    /// `Msg_Area`: change message area.
    MsgArea = 428,
    /// `Msg_Track`: message tracking.
    MsgTrack = 429,
    /// `Msg_Download_Attach`: download file attaches.
    MsgDownloadAttach = 430,
    /// `Msg_Reply_Area`: reply in another area.
    MsgReplyArea = 431,
    /// `File_Locate`: search for files.
    FileLocate = 501,
    /// `File_Titles`: list files.
    FileTitles = 502,
    /// `File_View`: view a text file.
    FileView = 503,
    /// `File_Upload`: upload files.
    FileUpload = 504,
    /// `File_Download`: download files.
    FileDownload = 505,
    /// `File_Raw`: raw directory listing.
    FileRaw = 506,
    /// `File_Kill`: delete a file.
    FileKill = 507,
    /// `File_Contents`: list archive contents.
    FileContents = 508,
    /// `File_Hurl`: move a file to another area.
    FileHurl = 509,
    /// `File_Override`: temporarily override the area path.
    FileOverride = 510,
    /// `File_NewFiles`: new-files scan.
    FileNewFiles = 511,
    /// `File_Tag`: tag files for download.
    FileTag = 512,
    /// `File_Area`: change file area.
    FileArea = 513,
    /// `Chg_City`: change city.
    ChgCity = 601,
    /// `Chg_Password`: change password.
    ChgPassword = 602,
    /// `Chg_Help`: change help level.
    ChgHelp = 603,
    /// `Chg_Nulls`: change nulls.
    ChgNulls = 604,
    /// `Chg_Width`: change screen width.
    ChgWidth = 605,
    /// `Chg_Length`: change screen length.
    ChgLength = 606,
    /// `Chg_Tabs`: toggle tabs.
    ChgTabs = 607,
    /// `Chg_More`: toggle the More prompt.
    ChgMore = 608,
    /// `Chg_Video`: change video mode.
    ChgVideo = 609,
    /// `Chg_Editor`: toggle the full-screen editor.
    ChgEditor = 610,
    /// `Chg_Clear`: toggle screen clearing.
    ChgClear = 611,
    /// `Chg_IBM`: toggle IBM characters.
    ChgIbm = 612,
    /// `Chg_Phone`: change telephone number.
    ChgPhone = 613,
    /// `Chg_RealName` (alias `Chg_Alias`): change alias or real name.
    ChgRealName = 614,
    /// `Chg_Hotkeys`: toggle hotkeys.
    ChgHotkeys = 615,
    /// `Chg_Language`: change language.
    ChgLanguage = 616,
    /// `Chg_Userlist`: toggle user-list visibility.
    ChgUserlist = 617,
    /// `Chg_Protocol`: change default protocol.
    ChgProtocol = 618,
    /// `Chg_FSR`: toggle full-screen reader.
    ChgFsr = 619,
    /// `Chg_Archiver`: change default archiver.
    ChgArchiver = 620,
    /// `Chg_RIP`: toggle RIP graphics.
    ChgRip = 621,
    /// `Edit_Save`: save the message.
    EditSave = 701,
    /// `Edit_Abort`: abort the message.
    EditAbort = 702,
    /// `Edit_List`: list the message.
    EditList = 703,
    /// `Edit_Edit`: edit a line.
    EditEdit = 704,
    /// `Edit_Insert`: insert a line.
    EditInsert = 705,
    /// `Edit_Delete`: delete a line.
    EditDelete = 706,
    /// `Edit_Continue`: continue entering text.
    EditContinue = 707,
    /// `Edit_To`: change the recipient.
    EditTo = 708,
    /// `Edit_From`: change the author.
    EditFrom = 709,
    /// `Edit_Subj`: change the subject.
    EditSubj = 710,
    /// `Edit_Handling`: change message attributes.
    EditHandling = 711,
    /// `Read_DiskFile`: import a file into the message.
    ReadDiskFile = 712,
    /// `Edit_Quote`: quote the original message.
    EditQuote = 713,
    /// `Who_Is_On`: list online users.
    WhoIsOn = 801,
    /// `Chat_Page`: page another user.
    ChatPage = 802,
    /// `Chat_CB`: enter group chat.
    ChatCb = 803,
    /// `Chat_Toggle`: toggle chat availability.
    ChatToggle = 804,
    /// `Chat_Pvt`: answer a page.
    ChatPvt = 805,
    /// `Chg_Charset`: choose the Imperator output character set.
    ChgCharset = 1001,
    /// `Chg_Colour`: choose the Imperator ANSI colour depth.
    ChgColour = 1002,
    /// `Chg_Ssh_Keys`: manage registered SSH public keys.
    ChgSshKeys = 1003,
}

/// Every Maximus menu keyword, including aliases, mapped to its command.
const COMMANDS: &[(&str, MenuCommand)] = &[
    ("display_menu", MenuCommand::DisplayMenu),
    ("display_file", MenuCommand::DisplayFile),
    ("message", MenuCommand::Message),
    ("file", MenuCommand::File),
    ("other", MenuCommand::Other),
    ("press_enter", MenuCommand::PressEnter),
    ("key_poke", MenuCommand::KeyPoke),
    ("clear_stacked", MenuCommand::ClearStacked),
    ("if", MenuCommand::If),
    ("menupath", MenuCommand::MenuPath),
    ("cls", MenuCommand::Cls),
    ("mex", MenuCommand::Mex),
    ("link_menu", MenuCommand::LinkMenu),
    ("return", MenuCommand::Return),
    ("xtern_erlvl", MenuCommand::XternErlvl),
    ("xtern_dos", MenuCommand::XternDos),
    ("xtern_os2", MenuCommand::XternDos),
    ("xtern_shell", MenuCommand::XternDos),
    ("xtern_run", MenuCommand::XternRun),
    ("xtern_chain", MenuCommand::XternChain),
    ("xtern_concur", MenuCommand::XternConcur),
    ("goodbye", MenuCommand::Goodbye),
    ("statistics", MenuCommand::Statistics),
    ("yell", MenuCommand::Yell),
    ("userlist", MenuCommand::Userlist),
    ("version", MenuCommand::Version),
    ("user_editor", MenuCommand::UserEditor),
    ("leave_comment", MenuCommand::LeaveComment),
    ("climax", MenuCommand::Climax),
    ("same_direction", MenuCommand::SameDirection),
    ("read_next", MenuCommand::ReadNext),
    ("read_previous", MenuCommand::ReadPrevious),
    ("msg_enter", MenuCommand::MsgEnter),
    ("msg_reply", MenuCommand::MsgReply),
    ("read_nonstop", MenuCommand::ReadNonstop),
    ("read_original", MenuCommand::ReadOriginal),
    ("read_reply", MenuCommand::ReadReply),
    ("msg_list", MenuCommand::MsgList),
    ("msg_scan", MenuCommand::MsgScan),
    ("msg_inquire", MenuCommand::MsgInquire),
    ("msg_kill", MenuCommand::MsgKill),
    ("msg_hurl", MenuCommand::MsgHurl),
    ("msg_forward", MenuCommand::MsgForward),
    ("msg_upload", MenuCommand::MsgUpload),
    ("msg_xport", MenuCommand::MsgXport),
    ("read_individual", MenuCommand::ReadIndividual),
    ("msg_checkmail", MenuCommand::MsgCheckmail),
    ("msg_change", MenuCommand::MsgChange),
    ("msg_tag", MenuCommand::MsgTag),
    ("msg_browse", MenuCommand::MsgBrowse),
    ("msg_current", MenuCommand::MsgCurrent),
    ("msg_edit_user", MenuCommand::MsgEditUser),
    ("msg_upload_qwk", MenuCommand::MsgUploadQwk),
    ("msg_kludges", MenuCommand::MsgKludges),
    ("msg_unreceive", MenuCommand::MsgUnreceive),
    ("msg_restrict", MenuCommand::MsgRestrict),
    ("msg_area", MenuCommand::MsgArea),
    ("msg_track", MenuCommand::MsgTrack),
    ("msg_download_attach", MenuCommand::MsgDownloadAttach),
    ("msg_reply_area", MenuCommand::MsgReplyArea),
    ("file_locate", MenuCommand::FileLocate),
    ("file_titles", MenuCommand::FileTitles),
    ("file_view", MenuCommand::FileView),
    ("file_type", MenuCommand::FileView),
    ("file_upload", MenuCommand::FileUpload),
    ("file_download", MenuCommand::FileDownload),
    ("file_raw", MenuCommand::FileRaw),
    ("file_kill", MenuCommand::FileKill),
    ("file_contents", MenuCommand::FileContents),
    ("file_hurl", MenuCommand::FileHurl),
    ("file_override", MenuCommand::FileOverride),
    ("file_newfiles", MenuCommand::FileNewFiles),
    ("file_tag", MenuCommand::FileTag),
    ("file_area", MenuCommand::FileArea),
    ("chg_city", MenuCommand::ChgCity),
    ("chg_password", MenuCommand::ChgPassword),
    ("chg_help", MenuCommand::ChgHelp),
    ("chg_nulls", MenuCommand::ChgNulls),
    ("chg_width", MenuCommand::ChgWidth),
    ("chg_length", MenuCommand::ChgLength),
    ("chg_tabs", MenuCommand::ChgTabs),
    ("chg_more", MenuCommand::ChgMore),
    ("chg_video", MenuCommand::ChgVideo),
    ("chg_editor", MenuCommand::ChgEditor),
    ("chg_clear", MenuCommand::ChgClear),
    ("chg_ibm", MenuCommand::ChgIbm),
    ("chg_phone", MenuCommand::ChgPhone),
    ("chg_realname", MenuCommand::ChgRealName),
    ("chg_alias", MenuCommand::ChgRealName),
    ("chg_hotkeys", MenuCommand::ChgHotkeys),
    ("chg_language", MenuCommand::ChgLanguage),
    ("chg_userlist", MenuCommand::ChgUserlist),
    ("chg_protocol", MenuCommand::ChgProtocol),
    ("chg_fsr", MenuCommand::ChgFsr),
    ("chg_archiver", MenuCommand::ChgArchiver),
    ("chg_rip", MenuCommand::ChgRip),
    ("chg_charset", MenuCommand::ChgCharset),
    ("chg_colour", MenuCommand::ChgColour),
    ("chg_ssh_keys", MenuCommand::ChgSshKeys),
    ("edit_save", MenuCommand::EditSave),
    ("edit_abort", MenuCommand::EditAbort),
    ("edit_list", MenuCommand::EditList),
    ("edit_edit", MenuCommand::EditEdit),
    ("edit_insert", MenuCommand::EditInsert),
    ("edit_delete", MenuCommand::EditDelete),
    ("edit_continue", MenuCommand::EditContinue),
    ("edit_to", MenuCommand::EditTo),
    ("edit_from", MenuCommand::EditFrom),
    ("edit_subj", MenuCommand::EditSubj),
    ("edit_handling", MenuCommand::EditHandling),
    ("read_diskfile", MenuCommand::ReadDiskFile),
    ("edit_quote", MenuCommand::EditQuote),
    ("who_is_on", MenuCommand::WhoIsOn),
    ("chat_page", MenuCommand::ChatPage),
    ("chat_cb", MenuCommand::ChatCb),
    ("chat_toggle", MenuCommand::ChatToggle),
    ("chat_pvt", MenuCommand::ChatPvt),
];

impl MenuCommand {
    /// Looks up a menu keyword (including aliases), ignoring ASCII case.
    pub fn from_keyword(keyword: &str) -> Option<Self> {
        COMMANDS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(keyword))
            .map(|&(_, command)| command)
    }

    /// Returns the canonical lowercase Maximus keyword for this command.
    pub fn keyword(self) -> &'static str {
        COMMANDS
            .iter()
            .find(|&&(_, command)| command == self)
            .map_or("", |&(name, _)| name)
    }

    /// Returns every keyword (canonical names and aliases) with its command.
    pub fn keywords() -> &'static [(&'static str, Self)] {
        COMMANDS
    }

    /// Returns the Maximus `option` enumeration value stored in compiled `.mnu` files.
    pub const fn code(self) -> u16 {
        self as u16
    }

    /// Returns whether the command takes an argument before its access string.
    pub const fn takes_argument(self) -> bool {
        matches!(
            self,
            Self::DisplayMenu
                | Self::DisplayFile
                | Self::XternErlvl
                | Self::XternRun
                | Self::XternDos
                | Self::XternChain
                | Self::XternConcur
                | Self::LinkMenu
                | Self::KeyPoke
                | Self::If
                | Self::MenuPath
                | Self::Mex
                | Self::MsgReplyArea
        )
    }
}

/// A per-option modifier with its Maximus `OFLAG_*` bit value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionModifier {
    /// `NoDsp`: do not show the option in generated menus.
    NoDisplay,
    /// `Ctl`: write a `.ctl` drop file for external commands.
    Ctl,
    /// `NoCls`: do not clear the screen for `Display_Menu`.
    NoCls,
    /// `Then`: run only if the last `If` was true (implies `NoDsp`).
    Then,
    /// `Else`: run only if the last `If` was false (implies `NoDsp`).
    Else,
    /// `UsrLocal`: only for local users.
    UserLocal,
    /// `UsrRemote`: only for remote users.
    UserRemote,
    /// `ReRead`: re-read the user record after the command.
    Reread,
    /// `Stay`: skip menu clean-up.
    Stay,
    /// `RIP`: only for RIP callers.
    Rip,
    /// `NoRIP`: only for non-RIP callers.
    NoRip,
}

impl OptionModifier {
    /// Returns the Maximus `OFLAG_*` mask this modifier sets.
    pub const fn bits(self) -> u16 {
        match self {
            Self::NoDisplay => 0x0001,
            Self::Ctl => 0x0002,
            Self::NoCls => 0x0004,
            Self::Then => 0x0009,
            Self::Else => 0x0011,
            Self::UserLocal => 0x0020,
            Self::UserRemote => 0x0040,
            Self::Reread => 0x0080,
            Self::Stay => 0x0100,
            Self::Rip => 0x0200,
            Self::NoRip => 0x0400,
        }
    }

    fn from_keyword(keyword: &str) -> Option<Self> {
        Some(match keyword.to_ascii_lowercase().as_str() {
            "nodsp" => Self::NoDisplay,
            "ctl" => Self::Ctl,
            "nocls" => Self::NoCls,
            "then" => Self::Then,
            "else" => Self::Else,
            "usrlocal" => Self::UserLocal,
            "usrremote" => Self::UserRemote,
            "reread" => Self::Reread,
            "stay" => Self::Stay,
            "rip" => Self::Rip,
            "norip" => Self::NoRip,
            _ => return None,
        })
    }
}

/// A set of option modifiers with Maximus-compatible bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OptionModifiers(u16);

impl OptionModifiers {
    /// Returns whether every bit of `modifier` is set.
    pub const fn contains(self, modifier: OptionModifier) -> bool {
        self.0 & modifier.bits() == modifier.bits()
    }

    /// Returns the Maximus `OFLAG_*` bit mask.
    pub const fn bits(self) -> u16 {
        self.0
    }
}

/// Message-area types an option is restricted to, with Maximus `AREATYPE_*` bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaTypes(u8);

impl AreaTypes {
    /// Local areas.
    pub const LOCAL: Self = Self(0x01);
    /// Netmail (matrix) areas.
    pub const MATRIX: Self = Self(0x02);
    /// Echomail areas.
    pub const ECHO: Self = Self(0x04);
    /// Conference areas.
    pub const CONF: Self = Self(0x08);
    /// Every area type (the default).
    pub const ALL: Self = Self(0x0f);

    /// Returns whether all bits in `other` are present.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Returns the Maximus bit mask.
    pub const fn bits(self) -> u8 {
        self.0
    }

    fn from_keyword(keyword: &str) -> Option<Self> {
        Some(match keyword.to_ascii_lowercase().as_str() {
            "local" => Self::LOCAL,
            "matrix" => Self::MATRIX,
            "echo" => Self::ECHO,
            "conf" => Self::CONF,
            _ => return None,
        })
    }
}

/// The automatic heading shown when entering a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuHeader {
    /// No heading (Maximus `HEADER_NONE`).
    #[default]
    None,
    /// Message-area heading.
    Message,
    /// File-area heading.
    File,
    /// Change-setup heading.
    Change,
    /// Chat heading.
    Chat,
}

impl MenuHeader {
    /// Returns the Maximus `HEADER_*` value.
    pub const fn code(self) -> u16 {
        match self {
            Self::None => 0,
            Self::Message => 1,
            Self::File => 2,
            Self::Change => 3,
            Self::Chat => 4,
        }
    }
}

/// Help levels and terminal types a custom menu or header file applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent Maximus MFLAG bits, not states"
)]
pub struct DisplayLevels {
    /// Shown to novice users.
    pub novice: bool,
    /// Shown to regular users.
    pub regular: bool,
    /// Shown to expert users.
    pub expert: bool,
    /// Shown to RIP callers.
    pub rip: bool,
}

/// A `MenuFile` or `HeaderFile` setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuDisplayFile {
    /// Display-file path as written, without extension.
    pub path: String,
    /// Help levels the file applies to; with no qualifiers Maximus uses novice, regular, and expert.
    pub levels: DisplayLevels,
    /// Source location of the directive.
    pub location: SourceLocation,
}

/// A selectable menu option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuOption {
    /// Command performed.
    pub command: MenuCommand,
    /// Keyword spelling as written in the control file.
    pub keyword: String,
    /// Command argument, if the command takes one.
    pub argument: Option<String>,
    /// Access-control string (class name or ACS expression), stored unevaluated.
    pub access: String,
    /// Option text; its first character selects the option.
    pub description: String,
    /// Keystrokes stuffed after the option is chosen.
    pub key_poke: Option<String>,
    /// Option modifiers.
    pub modifiers: OptionModifiers,
    /// Area types the option is available in.
    pub area_types: AreaTypes,
    /// Source location of the option line.
    pub location: SourceLocation,
}

/// The key that selects a menu option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuHotkey {
    /// An ordinary character, compared case-insensitively.
    Char(char),
    /// An extended (scan-code) key written as a backquote and decimal code, such as `` `75 ``.
    Scan(u8),
}

impl MenuOption {
    /// Returns the key that selects this option, if the description is not empty.
    pub fn hotkey(&self) -> Option<MenuHotkey> {
        if let Some(code) = self.description.strip_prefix('`') {
            let digits: String = code.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(value) = digits.parse::<u8>() {
                return Some(MenuHotkey::Scan(value));
            }
        }
        self.description.chars().next().map(MenuHotkey::Char)
    }
}

/// A parsed `Menu` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuDefinition {
    /// Menu name followed by any additional names that receive copies.
    pub names: Vec<String>,
    /// Title shown in the menu prompt, with `%` tokens unexpanded.
    pub title: Option<String>,
    /// Automatic heading.
    pub header: MenuHeader,
    /// Whether the heading was declared with `SilentMenuHeader`.
    pub silent_header: bool,
    /// Custom header display file.
    pub header_file: Option<MenuDisplayFile>,
    /// Custom menu display file that replaces the generated menu.
    pub menu_file: Option<MenuDisplayFile>,
    /// Number of lines in the custom menu file (`MenuLength`).
    pub menu_length: u16,
    /// Hotkey echo colour (`MenuColour`); `None` is the Maximus `-1` sentinel.
    pub menu_colour: Option<u8>,
    /// Column width of generated options, clamped to 6..=80 as in Maximus.
    pub option_width: u16,
    /// Whether `Reset` was specified.
    pub reset: bool,
    /// Options in source order.
    pub options: Vec<MenuOption>,
    /// Source location of the `Menu` line.
    pub location: SourceLocation,
}

/// Menus and warnings parsed from `menus.ctl`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MenuDefinitions {
    /// Menus in source order.
    pub menus: Vec<MenuDefinition>,
    /// Warnings for unknown commands and qualifiers.
    pub diagnostics: Vec<Diagnostic>,
}

impl MenuDefinitions {
    /// Parses every `Menu` section in a loaded control file.
    ///
    /// # Errors
    ///
    /// Returns a located error for a malformed menu option or setting.
    pub fn parse(config: &SystemConfig) -> Result<Self, Diagnostic> {
        let mut definitions = Self::default();
        for item in &config.items {
            let ConfigItem::Section(section) = item else {
                continue;
            };
            if section.kind == SectionKind::Menu {
                let menu = parse_menu(section, &mut definitions.diagnostics)?;
                definitions.menus.push(menu);
            }
        }
        Ok(definitions)
    }

    /// Finds a menu by any of its names, ignoring ASCII case.
    pub fn find(&self, name: &str) -> Option<&MenuDefinition> {
        self.menus.iter().find(|menu| {
            menu.names
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(name))
        })
    }
}

fn parse_menu(
    section: &Section,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<MenuDefinition, Diagnostic> {
    let mut menu = MenuDefinition {
        names: section
            .header
            .arguments
            .iter()
            .map(|token| token.text.clone())
            .collect(),
        title: None,
        header: MenuHeader::None,
        silent_header: false,
        header_file: None,
        menu_file: None,
        menu_length: 0,
        menu_colour: None,
        option_width: 20,
        reset: false,
        options: Vec::new(),
        location: section.header.keyword.location.clone(),
    };
    for directive in &section.directives {
        parse_menu_line(&mut menu, directive, diagnostics)?;
    }
    Ok(menu)
}

fn parse_menu_line(
    menu: &mut MenuDefinition,
    directive: &Directive,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), Diagnostic> {
    let keyword = directive.keyword.text.to_ascii_lowercase();
    match keyword.as_str() {
        "menuheader" | "silentmenuheader" => {
            menu.silent_header |= keyword == "silentmenuheader";
            menu.header = parse_header(directive)?;
        }
        "title" => menu.title = Some(joined(&directive.arguments)),
        "menufile" => menu.menu_file = Some(parse_display_file(directive, diagnostics)?),
        "headerfile" => menu.header_file = Some(parse_display_file(directive, diagnostics)?),
        "menulength" => {
            menu.menu_length = parse_number(directive)?
                .clamp(0, i64::from(u16::MAX))
                .try_into()
                .unwrap_or_default();
        }
        "optionwidth" => {
            menu.option_width = parse_number(directive)?
                .clamp(6, 80)
                .try_into()
                .unwrap_or(20);
        }
        "menucolour" | "menucolor" => {
            let value = parse_number(directive)?;
            menu.menu_colour = u8::try_from(value).ok();
        }
        "reset" => menu.reset = true,
        "app" | "application" => {}
        _ => {
            if let Some(option) = parse_option(directive, diagnostics)? {
                menu.options.push(option);
            }
        }
    }
    Ok(())
}

fn parse_header(directive: &Directive) -> Result<MenuHeader, Diagnostic> {
    let token = directive.arguments.first().ok_or_else(|| {
        Diagnostic::error(
            directive.keyword.location.clone(),
            "MenuHeader requires a header type",
        )
    })?;
    Ok(match token.text.to_ascii_lowercase().as_str() {
        "none" => MenuHeader::None,
        "message" => MenuHeader::Message,
        "file" => MenuHeader::File,
        "change" => MenuHeader::Change,
        "chat" => MenuHeader::Chat,
        _ => {
            return Err(Diagnostic::error(
                token.location.clone(),
                format!("unknown menu header type `{}`", token.text),
            ));
        }
    })
}

fn parse_display_file(
    directive: &Directive,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<MenuDisplayFile, Diagnostic> {
    let (path, qualifiers) = directive.arguments.split_first().ok_or_else(|| {
        Diagnostic::error(
            directive.keyword.location.clone(),
            format!("{} requires a file name", directive.keyword.text),
        )
    })?;
    let mut levels = DisplayLevels::default();
    for token in qualifiers {
        match token.text.to_ascii_lowercase().as_str() {
            "novice" => levels.novice = true,
            "regular" => levels.regular = true,
            "expert" => levels.expert = true,
            "rip" => levels.rip = true,
            _ => warn(
                diagnostics,
                token.location.clone(),
                format!("unknown display-file level `{}`", token.text),
            ),
        }
    }
    if qualifiers.is_empty() {
        levels = DisplayLevels {
            novice: true,
            regular: true,
            expert: true,
            rip: false,
        };
    }
    Ok(MenuDisplayFile {
        path: path.text.clone(),
        levels,
        location: directive.keyword.location.clone(),
    })
}

fn parse_number(directive: &Directive) -> Result<i64, Diagnostic> {
    let token = directive.arguments.first().ok_or_else(|| {
        Diagnostic::error(
            directive.keyword.location.clone(),
            format!("{} requires a number", directive.keyword.text),
        )
    })?;
    token.text.parse::<i64>().map_err(|_| {
        Diagnostic::error(
            token.location.clone(),
            format!("{} must be a decimal integer", directive.keyword.text),
        )
    })
}

fn parse_option(
    directive: &Directive,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Option<MenuOption>, Diagnostic> {
    let tokens: Vec<&Token> = std::iter::once(&directive.keyword)
        .chain(&directive.arguments)
        .collect();
    let mut modifiers = 0_u16;
    let mut area_types: Option<u8> = None;
    let mut index = 0;
    let command = loop {
        let Some(token) = tokens.get(index) else {
            return Err(Diagnostic::error(
                directive.keyword.location.clone(),
                "menu option modifiers must be followed by a command",
            ));
        };
        index += 1;
        if let Some(command) = MenuCommand::from_keyword(&token.text) {
            break (command, *token);
        }
        if let Some(modifier) = OptionModifier::from_keyword(&token.text) {
            modifiers |= modifier.bits();
        } else if let Some(area) = AreaTypes::from_keyword(&token.text) {
            area_types = Some(area_types.unwrap_or(0) | area.bits());
        } else {
            warn(
                diagnostics,
                token.location.clone(),
                format!("unknown menu command `{}`", token.text),
            );
            return Ok(None);
        }
    };
    let (command, keyword) = command;
    let mut rest = tokens[index..].iter();
    let argument = if command.takes_argument() {
        let token = rest.next().ok_or_else(|| {
            Diagnostic::error(
                keyword.location.clone(),
                format!("menu command `{}` requires an argument", keyword.text),
            )
        })?;
        if command == MenuCommand::MsgReplyArea && token.text.starts_with('.') {
            None
        } else {
            Some(token.text.clone())
        }
    } else {
        None
    };
    let access = rest.next().ok_or_else(|| {
        Diagnostic::error(
            keyword.location.clone(),
            format!("menu command `{}` requires an access level", keyword.text),
        )
    })?;
    let remaining: Vec<Token> = rest.map(|token| (*token).clone()).collect();
    let (description, key_poke) = parse_text(&remaining);
    Ok(Some(MenuOption {
        command,
        keyword: keyword.text.clone(),
        argument,
        access: access.text.clone(),
        description,
        key_poke,
        modifiers: OptionModifiers(modifiers),
        area_types: AreaTypes(area_types.unwrap_or(AreaTypes::ALL.0)),
        location: directive.keyword.location.clone(),
    }))
}

/// Splits the text after the access string into description and key-poke text.
fn parse_text(tokens: &[Token]) -> (String, Option<String>) {
    match tokens {
        [] => (String::new(), None),
        [first, rest @ ..] if first.quoted => {
            let poke = rest
                .iter()
                .find(|token| token.quoted)
                .map(|t| t.text.clone());
            (first.text.clone(), poke)
        }
        _ => (joined(tokens), None),
    }
}

fn joined(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn warn(diagnostics: &mut Vec<Diagnostic>, location: SourceLocation, message: String) {
    diagnostics.push(Diagnostic {
        location,
        severity: Severity::Warning,
        message,
    });
}
