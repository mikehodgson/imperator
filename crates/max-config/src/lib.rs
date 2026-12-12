//! Source-aware parsing and loading of Maximus control files.

mod access;
mod areas;
mod lexer;
mod loader;
mod maxctl;
mod menus;

pub use access::{AccessClass, AccessDefinitions, AccessFlag, AccessFlags, MailFlag, MailFlags};
pub use areas::{
    AreaBarricade, AreaDefinitions, AreaDivision, AreaEntry, AreaMenuName, AreaOverride, FileArea,
    FileAreaFlag, FileAreaType, MessageArea, MessageBaseFormat, MessageOrigin, MessageRenum,
    MessageStyle, MessageStyleFlag, OriginAddress,
};
pub use lexer::{Diagnostic, Severity, SourceLocation, Token, lex};
pub use loader::{ConfigItem, Directive, Section, SectionKind, SystemConfig};
pub use maxctl::{
    DisplayFileKeyword, LogMode, MatrixKeyword, MaxCtlSettings, NodelistVersion, ParsedSetting,
    SessionKeyword, SshGuest, SystemFile, SystemKeyword, SystemPath, SystemSettings, Transport,
    V4Settings,
};
pub use menus::{
    AreaTypes, DisplayLevels, MenuCommand, MenuDefinition, MenuDefinitions, MenuDisplayFile,
    MenuHeader, MenuHotkey, MenuOption, OptionModifier, OptionModifiers,
};
