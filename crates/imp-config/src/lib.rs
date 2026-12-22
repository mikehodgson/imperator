//! Source-aware parsing and loading of Maximus control files.

mod access;
mod archivers;
pub mod areafix;
mod areas;
pub mod binkp;
mod check;
mod colors;
pub mod doors;
mod events;
mod language;
mod lexer;
mod loader;
mod ltf;
mod menus;
mod protocols;
mod reader;
pub mod squish;
mod v3_control;

pub use access::{AccessClass, AccessDefinitions, AccessFlag, AccessFlags, MailFlag, MailFlags};
pub use archivers::{ArchiveSignature, Archiver, ArchiverCommand, ArchiverDefinitions};
pub use areas::{
    AreaBarricade, AreaDefinitions, AreaDivision, AreaEntry, AreaMenuName, AreaOverride, FileArea,
    FileAreaFlag, FileAreaType, MessageArea, MessageBaseFormat, MessageOrigin, MessageRenum,
    MessageStyle, MessageStyleFlag, OriginAddress,
};
pub use check::{CheckSummary, ConfigCheck, system_resolver};
pub use colors::{ColorDefinitions, ColorSlot, parse_attribute};
pub use events::{
    DAY_ALL, DAY_SUNDAY, DAY_WEEKDAYS, DAY_WEEKEND, Event, EventFile, EventTime, MAX_TUNE_NAME,
};
pub use language::{
    LanguageDefinitions, LanguageEntry, LanguageSymbol, MAX_HEAP_BYTES, MAX_HEAP_NAME_BYTES,
    MAX_HEAP_STRINGS, MAX_HEAPS, MAX_LANGUAGES, MadFile, StringHeap, StringTable, V3Platform,
    expand_rle,
};
pub use lexer::{Diagnostic, Severity, SourceLocation, Token, lex};
pub use loader::{ConfigItem, Directive, Section, SectionKind, SystemConfig};
pub use ltf::{LtfError, LtfFile, LtfSummary};
pub use menus::{
    AreaTypes, DisplayLevels, MenuCommand, MenuDefinition, MenuDefinitions, MenuDisplayFile,
    MenuHeader, MenuHotkey, MenuOption, OptionModifier, OptionModifiers,
};
pub use protocols::{
    ExternalProtocol, MAX_EXTERNAL_PROTOCOLS, ProtocolDefinitions, ProtocolIo, ProtocolType,
};
pub use reader::{MAX_PACKET_NAME, ReaderSettings};
pub use v3_control::{
    DebugLog, DisplayFileKeyword, EventAction, EventActionKind, LogMode, MatrixKeyword,
    MaxCtlSettings, NodelistVersion, ParsedSetting, SessionKeyword, SshGuest, SystemFile,
    SystemKeyword, SystemPath, SystemSettings, TossDirection, Transport, V4Settings,
};
