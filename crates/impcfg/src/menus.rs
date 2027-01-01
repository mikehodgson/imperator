//! The menu tree and the settings each menu edits.

use imp_config::SectionKind;

use crate::model::{Kind, Scope, Setting};

pub(crate) enum Item {
    Menu(&'static Menu),
    Setting(Scope, Setting),
    /// A list of named blocks, such as access classes or protocols.
    Records(&'static Records),
    /// An ordered area list with divisions.
    Areas(&'static Records),
    Archivers,
    /// `Door Profile` entries with their `Door Share` and `Door Fossil` lines.
    Doors,
    /// The scheduled-events file of this task.
    Events,
    /// The FTN `squish.cfg` file and its main settings.
    Squish,
    /// Authorized binkp peers with separate credential entry.
    BinkpPeers,
    Links,
    /// SQLite-backed FTN echo subscriptions.
    Subscriptions,
    Check,
}

pub(crate) struct Menu {
    pub(crate) title: &'static str,
    pub(crate) items: &'static [(&'static str, Item)],
}

/// A kind of named block and the settings of one block.
pub(crate) struct Records {
    pub(crate) title: &'static str,
    /// What one block is called, such as "class".
    pub(crate) noun: &'static str,
    pub(crate) kind: SectionKind,
    pub(crate) fields: &'static [Setting],
}

const fn setting(
    keyword: &'static str,
    kind: Kind,
    default: &'static str,
    help: &'static str,
) -> Setting {
    Setting {
        label: "",
        keyword,
        kind,
        default,
        help,
    }
}

const fn system(
    keyword: &'static str,
    kind: Kind,
    default: &'static str,
    help: &'static str,
) -> Item {
    Item::Setting(Scope::System, setting(keyword, kind, default, help))
}

const fn session(
    keyword: &'static str,
    kind: Kind,
    default: &'static str,
    help: &'static str,
) -> Item {
    Item::Setting(
        Scope::Section(SectionKind::Session),
        setting(keyword, kind, default, help),
    )
}

const fn matrix(
    keyword: &'static str,
    kind: Kind,
    default: &'static str,
    help: &'static str,
) -> Item {
    Item::Setting(
        Scope::Section(SectionKind::Matrix),
        setting(keyword, kind, default, help),
    )
}

const fn reader(
    keyword: &'static str,
    kind: Kind,
    default: &'static str,
    help: &'static str,
) -> Item {
    Item::Setting(
        Scope::Section(SectionKind::Reader),
        setting(keyword, kind, default, help),
    )
}

const TEXT: Kind = Kind::Text;
const TOGGLE: Kind = Kind::Toggle;
const DURATION_HELP: &str = "A duration such as 30s, 15m, or 1h; a bare number means seconds.";
const LISTEN_HELP: &str = "An address and port such as 0.0.0.0:23, [::1]:2323, or *:23 for \
    every IPv4 and IPv6 address. Use off to disable this transport.";

pub(crate) static MAIN: Menu = Menu {
    title: "Configure",
    items: &[
        ("System", Item::Menu(&SYSTEM)),
        ("Paths and Files", Item::Menu(&PATHS)),
        ("Nodes and Logon", Item::Menu(&LOGON)),
        ("Servers and Security", Item::Menu(&SERVERS)),
        ("Access Classes", Item::Records(&CLASSES)),
        ("Message Areas", Item::Areas(&MSG_AREAS)),
        ("Message Options", Item::Menu(&MESSAGES)),
        ("File Areas", Item::Areas(&FILE_AREAS)),
        ("File Options", Item::Menu(&FILES)),
        ("Doors and External Programs", Item::Menu(&DOORS)),
        ("Events", Item::Menu(&EVENTS)),
        ("Display and Menus", Item::Menu(&DISPLAY)),
        ("Mail Networks", Item::Menu(&NETWORKS)),
        ("Configuration Check", Item::Check),
    ],
};

static SYSTEM: Menu = Menu {
    title: "System",
    items: &[
        (
            "BBS name",
            system(
                "Name",
                TEXT,
                "",
                "The board name shown to callers and in messages.",
            ),
        ),
        (
            "Sysop name",
            system("SysOp", TEXT, "", "The system operator's name."),
        ),
        (
            "Task number",
            system(
                "Task",
                Kind::Number(0, 255),
                "0",
                "Selects the scheduled-events file (events00.bbs for task 0) and tags log lines.",
            ),
        ),
        (
            "Log file",
            system(
                "Log File",
                TEXT,
                "",
                "The system log. No log is written when this is unset.",
            ),
        ),
        (
            "Log mode",
            system(
                "Log Mode|Level",
                Kind::Choice(&["Terse", "Verbose", "Trace"]),
                "Terse",
                "How much detail the system log records.",
            ),
        ),
        (
            "Default charset",
            system(
                "Charset Default",
                Kind::Choice(&["CP437", "CP850", "Latin-1", "UTF-8"]),
                "CP437",
                "The character set of legacy display and language text.",
            ),
        ),
        (
            "Local snoop",
            system(
                "Snoop",
                TOGGLE,
                "No",
                "Shows caller sessions on the local console.",
            ),
        ),
        (
            "Store plain passwords",
            system(
                "No Password Encryption",
                TOGGLE,
                "No",
                "Stores new passwords without hashing. Leave this off.",
            ),
        ),
        (
            "Admin socket",
            system(
                "Admin Socket",
                TEXT,
                "platform default",
                "The local admin endpoint: a Unix socket path inside the system directory, or \
                 a Windows \\\\.\\pipe\\<name>.",
            ),
        ),
        (
            "Debug log",
            system(
                "Debug Log",
                Kind::Words,
                "off",
                "<path|off> [filter]. Appends diagnostic events to a file relative to the system \
                 directory. The filter uses MAX_LOG syntax and defaults to info,imp=debug.",
            ),
        ),
        ("Legacy Maximus options", Item::Menu(&LEGACY)),
    ],
};

static PATHS: Menu = Menu {
    title: "Paths and Files",
    items: &[
        (
            "System",
            system(
                "Path System",
                TEXT,
                "",
                "The system directory; other relative paths start here.",
            ),
        ),
        (
            "Miscellaneous",
            system(
                "Path Misc",
                TEXT,
                "",
                "Display files such as the logo and bulletins.",
            ),
        ),
        (
            "Language",
            system("Path Language", TEXT, "", "Compiled language files."),
        ),
        (
            "Temporary",
            system(
                "Path Temp",
                TEXT,
                "",
                "Scratch space for transfers and packets.",
            ),
        ),
        (
            "Inbound",
            system("Path Inbound", TEXT, "", "Received mail and files."),
        ),
        (
            "Outbound",
            system(
                "Path Outbound",
                TEXT,
                "",
                "Mail and files waiting to be sent.",
            ),
        ),
        (
            "IPC",
            system("Path IPC", TEXT, "", "Inter-node message files."),
        ),
        (
            "Database",
            system(
                "Path Database",
                TEXT,
                "Imperator.db",
                "The SQLite database file.",
            ),
        ),
        (
            "Path remaps",
            system(
                "Path Remap",
                Kind::Lines,
                "",
                "<DOS-prefix> <native-prefix>, for example C:\\Max\\ /opt/max. Maps Maximus paths to \
                 this host; the longest prefix wins.",
            ),
        ),
        (
            "Password file",
            system(
                "File|Uses Password",
                TEXT,
                "",
                "Maximus user file used for migration.",
            ),
        ),
        (
            "Access file",
            system(
                "File|Uses Access",
                TEXT,
                "",
                "Maximus compiled access file.",
            ),
        ),
        (
            "Callers log",
            system(
                "File|Uses Callers",
                TEXT,
                "",
                "Appends a line for each call.",
            ),
        ),
    ],
};

static LOGON: Menu = Menu {
    title: "Nodes and Logon",
    items: &[
        (
            "Nodes",
            system(
                "Nodes",
                Kind::Number(1, 999),
                "32",
                "The most callers online at once.",
            ),
        ),
        (
            "Idle timeout",
            system("Idle Timeout", TEXT, "15m", DURATION_HELP),
        ),
        (
            "Logon time limit",
            session(
                "Logon TimeLimit",
                Kind::Number(1, 1440),
                "10",
                "Minutes a caller may spend at the logon prompts.",
            ),
        ),
        (
            "New user class",
            session(
                "Logon Level",
                Kind::Class,
                "",
                "The access class given to new users.",
            ),
        ),
        (
            "Preregistered only",
            session(
                "Logon Preregistered",
                TOGGLE,
                "No",
                "Only existing users may log on; new callers are refused.",
            ),
        ),
        (
            "First menu",
            session("First Menu", TEXT, "MAIN", "The menu shown after logon."),
        ),
        (
            "Ask for alias",
            session("Ask Alias", TOGGLE, "No", "New users choose an alias."),
        ),
        (
            "Ask for real name",
            session(
                "Ask Real",
                TOGGLE,
                "No",
                "New users who log on by alias give a real name.",
            ),
        ),
        (
            "Ask for phone",
            session("Ask Phone", TOGGLE, "No", "New users give a phone number."),
        ),
        (
            "Alias system",
            session(
                "Alias System",
                TOGGLE,
                "No",
                "Users are known by their alias everywhere.",
            ),
        ),
        (
            "Single-word names",
            session(
                "Single Word Names",
                TOGGLE,
                "No",
                "Accepts one-word user names.",
            ),
        ),
    ],
};

static SERVERS: Menu = Menu {
    title: "Servers and Security",
    items: &[
        (
            "Telnet listener",
            system("Listen Telnet", TEXT, "0.0.0.0:23", LISTEN_HELP),
        ),
        (
            "RLogin listener",
            system("Listen RLogin", TEXT, "off", LISTEN_HELP),
        ),
        (
            "SSH listener",
            system(
                "Listen SSH",
                TEXT,
                "off",
                "An address and port such as *:22, or off. SSH needs a host key.",
            ),
        ),
        (
            "SSH host key",
            system(
                "SSH HostKey",
                TEXT,
                "",
                "Host-key path. A missing file is generated as an Ed25519 key on first run.",
            ),
        ),
        (
            "SSH ECDSA host key",
            system(
                "SSH ECDSAHostKey",
                TEXT,
                "",
                "An additional ECDSA P-256 key for clients such as SyncTERM 1.9.",
            ),
        ),
        (
            "SSH guest name",
            system(
                "SSH Guest",
                TEXT,
                "",
                "An SSH user name, such as new, that opens the normal sign-in with any password.",
            ),
        ),
        (
            "SSH auto-login",
            system(
                "SSH AutoLogin",
                Kind::Switch,
                "on",
                "Signs in an authenticated SSH account without the BBS login prompt.",
            ),
        ),
        (
            "RLogin auto-login",
            system(
                "RLogin AutoLogin",
                Kind::Switch,
                "off",
                "Deprecated and ignored; RLogin usernames are unauthenticated and always require a password.",
            ),
        ),
        (
            "Connections per address",
            system(
                "Ban Rate",
                Kind::Number(1, 1000),
                "10",
                "Connections allowed per address within the connection window.",
            ),
        ),
        (
            "Connection window",
            system("Ban RateWindow", TEXT, "1m", DURATION_HELP),
        ),
        (
            "Failed logins before ban",
            system(
                "Ban Attempts",
                Kind::Number(1, 1000),
                "5",
                "Failed logins before a temporary ban.",
            ),
        ),
        (
            "Ban window",
            system("Ban Window", TEXT, "15m", DURATION_HELP),
        ),
        (
            "Ban duration",
            system("Ban Duration", TEXT, "1h", DURATION_HELP),
        ),
        (
            "Denied addresses",
            system(
                "Ban Deny",
                Kind::Lines,
                "",
                "IP addresses or CIDR networks that may not connect.",
            ),
        ),
        (
            "Allowed addresses",
            system(
                "Ban Allow",
                Kind::Lines,
                "",
                "When this list is not empty, only these addresses or networks may connect.",
            ),
        ),
        (
            "Trusted PROXY v2 senders",
            system(
                "Proxy Allow",
                Kind::Lines,
                "",
                "IP addresses or CIDR networks trusted to provide client addresses on all TCP listeners.",
            ),
        ),
    ],
};

static NETWORKS: Menu = Menu {
    title: "Mail Networks",
    items: &[
        (
            "Addresses",
            matrix(
                "Address",
                Kind::Lines,
                "",
                "This system's FidoNet addresses, such as 1:249/128; the first is the main one.",
            ),
        ),
        (
            "Gate NetMail",
            matrix(
                "Gate NetMail",
                TOGGLE,
                "No",
                "Routes inter-zone NetMail through the zone gate.",
            ),
        ),
        (
            "Nodelist path",
            matrix(
                "Path NetInfo",
                TEXT,
                "",
                "The directory that holds the compiled nodelist.",
            ),
        ),
        (
            "Nodelist version",
            matrix(
                "Nodelist Version",
                Kind::Choice(&["5", "6", "7", "FD"]),
                "6",
                "The format of the compiled nodelist.",
            ),
        ),
        (
            "FidoUser list",
            matrix(
                "FidoUser",
                TEXT,
                "",
                "The FidoUser.Lst file used to look up NetMail addresses by name.",
            ),
        ),
        (
            "NetMail exit level",
            matrix(
                "After Edit Exit",
                Kind::Number(0, 255),
                "",
                "The Maximus exit level after a caller enters NetMail.",
            ),
        ),
        (
            "EchoMail exit level",
            matrix(
                "After EchoMail Exit",
                Kind::Number(0, 255),
                "",
                "The Maximus exit level after a caller enters EchoMail.",
            ),
        ),
        (
            "Local mail exit level",
            matrix(
                "After Local Exit",
                Kind::Number(0, 255),
                "",
                "The Maximus exit level after a caller enters local mail.",
            ),
        ),
        (
            "Binkp listener",
            system(
                "Binkp Listen",
                Kind::Text,
                "off",
                "Use off to disable the listener, or enter an IP address and port such as 0.0.0.0:24554. Restart impd after saving.",
            ),
        ),
        (
            "Binkp Squish file",
            system(
                "Binkp Squish",
                Kind::Text,
                "squish.cfg",
                "Select the Squish configuration containing addresses, inbound and outbound spool paths.",
            ),
        ),
        (
            "Binkp automatic mail jobs",
            system(
                "Binkp Auto-Toss",
                Kind::Switch,
                "on",
                "Scan and toss automatically around sessions when enabled.",
            ),
        ),
        ("Binkp peers", Item::BinkpPeers),
        ("Squish configuration", Item::Squish),
        (
            "AreaFix policy",
            system(
                "AreaFix",
                Kind::Lines,
                "",
                "AreaFix switches, robot names, help, uplinks, and per-echo access groups.",
            ),
        ),
        ("FTN echo subscriptions", Item::Subscriptions),
        ("FTN links", Item::Links),
    ],
};

pub(crate) static BINKP_PEER: Setting =
    setting("Binkp Peer", Kind::Lines, "", "Authorized binkp peers.");

static DOORS: Menu = Menu {
    title: "Doors and External Programs",
    items: &[("Door profiles", Item::Doors)],
};

static EVENTS: Menu = Menu {
    title: "Events",
    items: &[
        ("Scheduled events", Item::Events),
        (
            "Event actions",
            system(
                "Event Action",
                Kind::Lines,
                "",
                "<exit level> <name> <shared|exclusive> <action>. Maps a scheduled event's \
                 exit=N to what Imperator runs: command <program> [arguments], the Maximus \
                 maxtoss action <in|out> [program], or maintenance (exclusive only).",
            ),
        ),
    ],
};

static DISPLAY: Menu = Menu {
    title: "Display and Menus",
    items: &[
        ("BBS menus", Item::Records(&BBS_MENUS)),
        ("Display files", Item::Menu(&DISPLAY_FILES)),
        ("List formats", Item::Menu(&FORMATS)),
        (
            "Detect RIP graphics",
            session(
                "Check RIP",
                TOGGLE,
                "No",
                "Tests whether a caller's terminal supports RIP graphics at logon.",
            ),
        ),
        (
            "RIP path",
            session(
                "RIP Path",
                TEXT,
                "",
                "The directory that holds RIP scenes and icons.",
            ),
        ),
        (
            "Editor menu",
            session("Edit Menu", TEXT, "", "The menu shown by the line editor."),
        ),
        (
            "First message area",
            session(
                "First Message Area",
                TEXT,
                "",
                "The message area a new caller starts in.",
            ),
        ),
        (
            "First file area",
            session(
                "First File Area",
                TEXT,
                "",
                "The file area a new caller starts in.",
            ),
        ),
    ],
};

const DISPLAY_HELP: &str = "A display file shown at this point, without its extension. \
    Leave it unset to show nothing.";

macro_rules! display_files {
    ($($name:literal),* ; $($hook:literal),*) => {
        &[
            $(($name, session(concat!("Uses|File ", $name), TEXT, "", DISPLAY_HELP)),)*
            $((
                $hook,
                session(
                    concat!("Uses|File ", $hook),
                    Kind::Words,
                    "",
                    "A display file, or Door and a door profile name to run a door instead.",
                ),
            ),)*
        ]
    };
}

static DISPLAY_FILES: Menu = Menu {
    title: "Display Files",
    items: display_files!(
        "Logo", "Application", "NewUser1", "NewUser2", "Welcome", "Rookie", "Quote",
        "DayLimit", "TimeWarn", "TooSlow", "LocateHelp", "ContentsHelp", "XferBaud",
        "FileAreas", "MsgAreas", "OpedHelp", "MagnetHelp", "MaxedHelp", "LoreHelp",
        "BoredHelp", "ReplaceHelp", "InquireHelp", "ByeBye", "Barricade", "BadLogon",
        "NoSpace", "BeginChat", "EndChat", "Shell_Leaving", "Shell_Returning", "NoMail",
        "NotFound", "Cant_Enter_Area", "Filename_Format", "ScanHelp", "ProtocolDump",
        "Tunes", "ListHelp", "HeaderHelp", "EntryHelp", "Configure";
        "Leaving", "Returning"
    ),
};

const FORMAT_HELP: &str = "A Maximus format string, kept for Maximus compatibility. Runs of spaces \
    between words are written as one.";

static FORMATS: Menu = Menu {
    title: "List Formats",
    items: &[
        ("Time", session("Format Time", Kind::Words, "", FORMAT_HELP)),
        ("Date", session("Format Date", Kind::Words, "", FORMAT_HELP)),
        (
            "Message area header",
            session("Format MsgHeader", Kind::Words, "", FORMAT_HELP),
        ),
        (
            "Message area line",
            session("Format MsgFormat", Kind::Words, "", FORMAT_HELP),
        ),
        (
            "Message area footer",
            session("Format MsgFooter", Kind::Words, "", FORMAT_HELP),
        ),
        (
            "File area header",
            session("Format FileHeader", Kind::Words, "", FORMAT_HELP),
        ),
        (
            "File area line",
            session("Format FileFormat", Kind::Words, "", FORMAT_HELP),
        ),
        (
            "File area footer",
            session("Format FileFooter", Kind::Words, "", FORMAT_HELP),
        ),
    ],
};

const LEGACY_HELP: &str = "Kept for Maximus compatibility; Imperator does not act on it.";

static LEGACY: Menu = Menu {
    title: "Legacy Maximus Options",
    items: &[
        (
            "Minimum logon speed",
            session("Min Logon Baud", Kind::Number(0, 65535), "", LEGACY_HELP),
        ),
        (
            "Minimum non-TTY speed",
            session("Min NonTTY Baud", Kind::Number(0, 65535), "", LEGACY_HELP),
        ),
        (
            "Minimum RIP speed",
            session("Min RIP Baud", Kind::Number(0, 65535), "", LEGACY_HELP),
        ),
        (
            "Compatible local baud",
            session("Compatible Local Baud", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "Status line",
            session("StatusLine", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "Arrow keys to read",
            session("Arrow Keys to Read", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "Strict time limit",
            session("Strict Time Limit", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "Character set",
            session(
                "Charset",
                Kind::Choice(&["Chinese", "Swedish"]),
                "",
                LEGACY_HELP,
            ),
        ),
        (
            "Global high bit",
            session("Global High Bit", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "Check ANSI",
            session("Check ANSI", TOGGLE, "No", LEGACY_HELP),
        ),
        ("Yell off", session("Yell Off", TOGGLE, "No", LEGACY_HELP)),
        (
            "Save directories",
            session("Save Directories", TEXT, "", LEGACY_HELP),
        ),
        (
            "Input timeout",
            session("Input Timeout", Kind::Number(1, 255), "", LEGACY_HELP),
        ),
        (
            "Local input timeout",
            session("Local Input Timeout", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "Local editor",
            session("Local Editor", Kind::Words, "", LEGACY_HELP),
        ),
        (
            "External chat",
            session("Chat External", Kind::Words, "", LEGACY_HELP),
        ),
        (
            "Capture chat",
            session("Chat Capture On", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "No real-name kludge",
            session("No RealName Kludge", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "Disable editor user list",
            session("Edit Disable UserList", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "Disable ImpEd",
            session("Edit Disable Magnet|MaxEd", TOGGLE, "No", LEGACY_HELP),
        ),
        (
            "After-call exit level",
            session("After Call Exit", Kind::Number(0, 255), "", LEGACY_HELP),
        ),
        (
            "File list margin",
            session("FileList Margin", Kind::Number(0, 255), "", LEGACY_HELP),
        ),
        (
            "Track exclude file",
            session("Track Exclude", TEXT, "", LEGACY_HELP),
        ),
        (
            "Protocol control file",
            session("ProtocolCtl", TEXT, "", LEGACY_HELP),
        ),
        (
            "Message data file",
            session("MessageData", TEXT, "", LEGACY_HELP),
        ),
        ("File data file", session("FileData", TEXT, "", LEGACY_HELP)),
        (
            "Area change keys",
            session("Area Change Keys", TEXT, "", LEGACY_HELP),
        ),
        (
            "Highest file area",
            session("Highest FileArea", TEXT, "", LEGACY_HELP),
        ),
        (
            "Highest message area",
            session("Highest MsgArea", TEXT, "", LEGACY_HELP),
        ),
        ("Menu path", session("Menu Path", TEXT, "", LEGACY_HELP)),
    ],
};

const CLASS_HELP: &str = "The lowest access class that is allowed this.";

static MESSAGES: Menu = Menu {
    title: "Message Options",
    items: &[
        (
            "Comment area",
            session(
                "Comment Area",
                TEXT,
                "",
                "The message area that receives callers' comments to the sysop.",
            ),
        ),
        (
            "Largest message",
            session(
                "MaxMsgSize",
                Kind::Number(1024, 65536),
                "8192",
                "The largest message, in bytes, a caller may upload.",
            ),
        ),
        (
            "Read others' private mail",
            matrix(
                "Message Show Private To",
                Kind::Class,
                "nobody",
                "This class (and callers with the ShowPvt mail flag) may read, kill, and \
                 forward other users' private messages.",
            ),
        ),
        (
            "See control lines",
            matrix("Message Show Ctl_A To", Kind::Class, "nobody", CLASS_HELP),
        ),
        (
            "See SEEN-BY lines",
            matrix("Message Show Seenby To", Kind::Class, "nobody", CLASS_HELP),
        ),
        (
            "Unlisted netmail",
            matrix(
                "Message Send Unlisted",
                Kind::Words,
                "",
                "<class> <cost>: who may send netmail to nodes missing from the nodelist, \
                 and the charge in cents.",
            ),
        ),
        ("Netmail attributes", Item::Menu(&ATTRIBUTES)),
        (
            "Delete private mail",
            session(
                "Kill Private",
                Kind::Choice(&["Never", "Always", "Ask"]),
                "Never",
                "Whether a private message is deleted after its recipient reads it.",
            ),
        ),
        (
            "Delete read attachments",
            session(
                "Kill Attach",
                Kind::Words,
                "",
                "<Never|Always|Ask> [class]: whether a file attach is deleted once it is \
                 received.",
            ),
        ),
        (
            "Attachment base",
            session(
                "Attach Base",
                TEXT,
                "",
                "The message base that indexes local file attaches.",
            ),
        ),
        (
            "Attachment path",
            session(
                "Attach Path",
                TEXT,
                "",
                "The directory that holds local file attaches.",
            ),
        ),
        (
            "Attachment archiver",
            session(
                "Attach Archiver",
                TEXT,
                "",
                "The archiver used to compress local file attaches.",
            ),
        ),
        (
            "Mail checker deletes",
            session("Mailchecker Kill", Kind::Class, "", CLASS_HELP),
        ),
        (
            "Mail checker replies",
            session("Mailchecker Reply", Kind::Class, "", CLASS_HELP),
        ),
        (
            "Unique message IDs",
            session(
                "Use UMSGIDs",
                TOGGLE,
                "No",
                "Numbers every message by a unique ID that never changes.",
            ),
        ),
        (
            "Tracking base",
            session(
                "Track Base",
                TEXT,
                "",
                "The message-tracking database. Tracking is off when this is unset.",
            ),
        ),
        (
            "Tracking viewers",
            session("Track View", Kind::Class, "", CLASS_HELP),
        ),
        (
            "Tracking editors",
            session("Track Modify", Kind::Class, "", CLASS_HELP),
        ),
        (
            "EchoMail log",
            matrix(
                "Log EchoMail",
                TEXT,
                "",
                "Names each area that received EchoMail, for an external tosser.",
            ),
        ),
    ],
};

const ATTRIBUTE_ASK: &str = "The lowest class asked whether to set this attribute on netmail.";
const ATTRIBUTE_ASSUME: &str = "The lowest class whose netmail gets this attribute by default.";

macro_rules! attributes {
    ($($name:literal),*) => {
        &[$(
            (
                concat!("Ask ", $name),
                matrix(concat!("Message Edit Ask ", $name), Kind::Class, "nobody", ATTRIBUTE_ASK),
            ),
            (
                concat!("Assume ", $name),
                matrix(
                    concat!("Message Edit Assume ", $name),
                    Kind::Class,
                    "nobody",
                    ATTRIBUTE_ASSUME,
                ),
            ),
        )*]
    };
}

static ATTRIBUTES: Menu = Menu {
    title: "Netmail Attributes",
    items: attributes!(
        "Private",
        "Crash",
        "FileAttach",
        "KillSent",
        "Hold",
        "FileRequest",
        "UpdateRequest",
        "LocalAttach",
        "FromFile"
    ),
};

static FILES: Menu = Menu {
    title: "File Options",
    items: &[
        ("Transfer protocols", Item::Records(&PROTOCOLS)),
        ("Archivers", Item::Archivers),
        ("Offline reader", Item::Menu(&READER)),
        (
            "File dates",
            session(
                "File Date",
                Kind::Words,
                "Automatic mm-dd-yy",
                "<Automatic|Manual|None> [mm-dd-yy|dd-mm-yy|yy-mm-dd|yymmdd]: where file \
                 dates come from and how they are shown.",
            ),
        ),
        (
            "Minimum free upload space",
            session(
                "Upload Space Free",
                Kind::Number(0, 4_294_967_295),
                "0",
                "Kilobytes that must be free before uploads are accepted.",
            ),
        ),
        (
            "Upload log",
            session("Upload Log", TEXT, "", "Appends a line for each upload."),
        ),
        (
            "Duplicate check",
            session(
                "Upload Check Dupe",
                TOGGLE,
                "No",
                "Refuses an upload whose name is already in a file area.",
            ),
        ),
        (
            "Duplicate check ignores extension",
            session(
                "Upload Check Dupe Extension",
                TOGGLE,
                "No",
                "Compares upload names without their extensions.",
            ),
        ),
        (
            "Virus check",
            session(
                "Upload Check Virus",
                Kind::Words,
                "",
                "A command run on each staged upload; a failure quarantines the file.",
            ),
        ),
        (
            "Protocol exit level",
            session(
                "External Protocol|BatchProtocol|BatchExitProtocol|ExitProtocol Errorlevel",
                Kind::Number(0, 255),
                "",
                "The exit level of a Maximus external-protocol batch file.",
            ),
        ),
        (
            "Staging path",
            session(
                "Stage Path",
                TEXT,
                "",
                "Where files from slow or staged areas are copied before a download.",
            ),
        ),
    ],
};

static READER: Menu = Menu {
    title: "Offline Reader",
    items: &[
        (
            "Archiver file",
            reader(
                "Archivers",
                TEXT,
                "compress.cfg",
                "The file that defines archivers for packets.",
            ),
        ),
        (
            "Packet name",
            reader(
                "Packet Name",
                TEXT,
                "",
                "The base name of QWK packets, up to eight characters.",
            ),
        ),
        (
            "Work directory",
            reader(
                "Work Directory",
                TEXT,
                "",
                "Scratch space for building and unpacking packets.",
            ),
        ),
        (
            "Phone number",
            reader(
                "Phone Number",
                TEXT,
                "",
                "The phone number written in packet headers.",
            ),
        ),
        (
            "Messages per packet",
            reader(
                "Max Messages",
                Kind::Number(0, 65535),
                "",
                "The most messages in one downloaded packet.",
            ),
        ),
    ],
};

pub(crate) static CLASSES: Records = Records {
    title: "Access Classes",
    noun: "class",
    kind: SectionKind::Access,
    fields: CLASS,
};

pub(crate) static MSG_AREAS: Records = Records {
    title: "Message Areas",
    noun: "area",
    kind: SectionKind::MsgArea,
    fields: MSG_AREA,
};

pub(crate) static FILE_AREAS: Records = Records {
    title: "File Areas",
    noun: "area",
    kind: SectionKind::FileArea,
    fields: FILE_AREA,
};

pub(crate) static BBS_MENUS: Records = Records {
    title: "BBS Menus",
    noun: "menu",
    kind: SectionKind::Menu,
    fields: BBS_MENU,
};

pub(crate) static PROTOCOLS: Records = Records {
    title: "Transfer Protocols",
    noun: "protocol",
    kind: SectionKind::Protocol,
    fields: PROTOCOL,
};

const DESCRIPTION: Setting = class(
    "Description",
    "Desc|Description",
    TEXT,
    "",
    "Shown in area lists.",
);

const ACCESS: Setting = class(
    "Access",
    "ACS",
    TEXT,
    "",
    "An access expression, such as a class name, that may use this area.",
);

const AREA_SHARED: [Setting; 4] = [
    class(
        "Menu name",
        "MenuName",
        Kind::Lines,
        "",
        "<menu> <replacement>: shows the replacement menu in this area.",
    ),
    class(
        "Override",
        "Override",
        Kind::Lines,
        "",
        "<menu> <command> <access> [key]: changes who may use a menu option here.",
    ),
    class(
        "Barricade",
        "Barricade",
        Kind::Words,
        "",
        "<menu> <file>: a privilege file that applies inside this area.",
    ),
    class("Owner", "Owner", TEXT, "", "The user who owns this area."),
];

static MSG_AREA: &[Setting] = &[
    DESCRIPTION,
    ACCESS,
    class(
        "Message base",
        "Path",
        TEXT,
        "",
        "The message base: a Squish base name, or a directory of *.MSG files.",
    ),
    class(
        "Style",
        "Style",
        Kind::Flags(&[
            "Squish",
            "*.MSG|SDM",
            "Pvt|Private",
            "Pub|Public",
            "ReadOnly",
            "HiBit|HighBit",
            "Net|Matrix",
            "Echo|EchoMail",
            "Conf|Conference",
            "Loc|Local",
            "Anon|Anonymous",
            "NoNameKludge",
            "RealName",
            "Alias",
            "Audit",
            "Hidden",
            "Attach",
            "NoMailCheck",
        ]),
        "Squish Local Pub",
        "The base format, the area type, and who may post what.",
    ),
    class(
        "EchoMail tag",
        "Tag",
        TEXT,
        "",
        "The area tag exchanged with other systems.",
    ),
    class(
        "Origin",
        "Origin",
        Kind::Words,
        "",
        "<address|.> <seen-by address|.> [text]: the origin line of EchoMail.",
    ),
    class(
        "Renumber",
        "Renum",
        Kind::Words,
        "",
        "<Max|Days> <n>: purges the oldest messages beyond a count or age.",
    ),
    class(
        "Attachment path",
        "AttachPath",
        TEXT,
        "",
        "Where file attaches posted in this area are stored.",
    ),
    AREA_SHARED[3],
    AREA_SHARED[0],
    AREA_SHARED[1],
    AREA_SHARED[2],
];

static FILE_AREA: &[Setting] = &[
    DESCRIPTION,
    ACCESS,
    class(
        "Download path",
        "Download",
        TEXT,
        "",
        "The directory files are downloaded from; it must exist.",
    ),
    class(
        "Upload path",
        "Upload",
        TEXT,
        "",
        "Where uploads to this area are placed.",
    ),
    class(
        "File list",
        "FileList",
        TEXT,
        "files.bbs in the download path",
        "The list of file names and descriptions.",
    ),
    class(
        "Type",
        "Type",
        Kind::Flags(&[
            "Slow",
            "Staged",
            "NoNew",
            "CD",
            "Hidden",
            "DateAuto",
            "DateManual",
            "DateList",
            "FreeTime",
            "FreeSize|FreeBytes",
            "Free",
            "NoIndex",
        ]),
        "",
        "How the area's files are stored, dated, and charged.",
    ),
    AREA_SHARED[0],
    AREA_SHARED[1],
    AREA_SHARED[2],
];

/// The keywords of a menu block that are not options.
const MENU_PROPERTIES: &[&str] = &[
    "MenuHeader",
    "SilentMenuHeader",
    "Title",
    "MenuFile",
    "HeaderFile",
    "MenuLength",
    "OptionWidth",
    "MenuColour",
    "MenuColor",
    "Reset",
    "App",
    "Application",
];

static BBS_MENU: &[Setting] = &[
    class(
        "Title",
        "Title",
        Kind::Words,
        "",
        "The menu title; %t is the time left.",
    ),
    class(
        "Options",
        "",
        Kind::Options(MENU_PROPERTIES),
        "",
        "One line per option: [modifiers] <command> [argument] <access> \"description\" \
         [\"key poke\"], such as Goodbye Demoted \"Goodbye\". [ and ] move an option; \
         options appear in this order.",
    ),
    class(
        "Header",
        "MenuHeader|SilentMenuHeader",
        Kind::Choice(&["None", "Message", "File", "Change", "Chat"]),
        "None",
        "The status line shown above the menu.",
    ),
    class(
        "Header file",
        "HeaderFile",
        Kind::Words,
        "",
        "<file> [Novice] [Regular] [Expert] [RIP]. Shown before the menu, for the listed \
         help levels (all but RIP when none are listed).",
    ),
    class(
        "Menu file",
        "MenuFile",
        Kind::Words,
        "",
        "<file> [Novice] [Regular] [Expert] [RIP]. Shown instead of the generated option list.",
    ),
    class(
        "Menu length",
        "MenuLength",
        Kind::Number(0, 65535),
        "0",
        "The number of lines the menu file takes, so hotkeys work while it is shown.",
    ),
    class(
        "Option width",
        "OptionWidth",
        Kind::Number(6, 80),
        "20",
        "The column width of each option in the generated list.",
    ),
    class(
        "Menu colour",
        "MenuColour|MenuColor",
        Kind::Number(0, 255),
        "",
        "The colour attribute used to echo a hotkey pressed while the menu file shows.",
    ),
    class(
        "Reset",
        "Reset",
        TOGGLE,
        "No",
        "Resets a RIP caller's screen before running an option.",
    ),
];

static PROTOCOL: &[Setting] = &[
    class(
        "Type",
        "Type",
        Kind::FlagLines(&["Batch", "Bi", "Opus", "Errorlevel"]),
        "",
        "Batch sends several files at once, Bi sends both ways, Opus writes an Opus \
         control file, and Errorlevel reports success by exit code.",
    ),
    class(
        "Download command",
        "DownloadCmd",
        Kind::Words,
        "",
        "The command that sends files. %P is the connection, %F the file list, %K the node.",
    ),
    class(
        "Upload command",
        "UploadCmd",
        Kind::Words,
        "",
        "The command that receives files. %v is the upload directory.",
    ),
    class(
        "Log file",
        "LogFile",
        TEXT,
        "",
        "The protocol's transfer log; files listed there count as sent or received.",
    ),
    class(
        "Control file",
        "ControlFile",
        TEXT,
        "",
        "A file listing what to send, written before the command runs.",
    ),
    class(
        "Download line",
        "DownloadString",
        Kind::Words,
        "",
        "The control-file line for each file sent; %s is the file name.",
    ),
    class(
        "Upload line",
        "UploadString",
        Kind::Words,
        "",
        "The control-file line for each file received.",
    ),
    class(
        "Download keyword",
        "DownloadKeyword",
        TEXT,
        "",
        "The word in a log line that marks a file sent.",
    ),
    class(
        "Upload keyword",
        "UploadKeyword",
        TEXT,
        "",
        "The word in a log line that marks a file received.",
    ),
    class(
        "File name word",
        "FilenameWord",
        Kind::Number(0, 255),
        "",
        "Which word of a log line, counting from 0, is the file name.",
    ),
    class(
        "Description word",
        "DescriptWord",
        Kind::Number(0, 255),
        "",
        "Which word of a log line is an upload's description; 0 means none.",
    ),
];

const ACCESS_FLAGS: &[&str] = &[
    "UploadAny",
    "DloadHidden",
    "ShowAllFiles",
    "ShowHidden",
    "Hide",
    "Hangup",
    "NoFileLimit",
    "NoTimeLimit",
    "NoLimits",
];

const MAIL_FLAGS: &[&str] = &[
    "ShowPvt",
    "Editor",
    "LocalEditor",
    "NetFree",
    "MsgAttrAny",
    "WriteRdOnly",
    "NoRealName",
];

const fn class(
    label: &'static str,
    keyword: &'static str,
    kind: Kind,
    default: &'static str,
    help: &'static str,
) -> Setting {
    Setting {
        label,
        keyword,
        kind,
        default,
        help,
    }
}

static CLASS: &[Setting] = &[
    class(
        "Level",
        "Level",
        Kind::Number(0, 65535),
        "10",
        "Higher levels pass more access checks.",
    ),
    class(
        "Key",
        "Key",
        TEXT,
        "first letter",
        "One letter used in Maximus-style access expressions.",
    ),
    class(
        "Description",
        "Desc|Description",
        TEXT,
        "class name",
        "Shown to users and the sysop.",
    ),
    class(
        "Alias",
        "Alias",
        TEXT,
        "",
        "Another name accepted for this class.",
    ),
    class(
        "Minutes per call",
        "Time",
        Kind::Number(0, 65535),
        "45",
        "Time allowed for one call.",
    ),
    class(
        "Minutes per day",
        "Cume",
        Kind::Number(0, 65535),
        "60",
        "Total time allowed per day.",
    ),
    class(
        "Calls per day",
        "Calls",
        Kind::Number(-1, 65535),
        "-1",
        "Calls allowed per day; -1 means unlimited.",
    ),
    class(
        "Logon baud",
        "LogonBaud|Logon",
        Kind::Number(0, 6_553_500),
        "300",
        "Slowest speed that may log on.",
    ),
    class(
        "Transfer baud",
        "XferBaud|Xfer",
        Kind::Number(0, 6_553_500),
        "300",
        "Slowest speed that may transfer files.",
    ),
    class(
        "Download KB per day",
        "FileLimit",
        Kind::Number(0, 4_294_967_295),
        "1000",
        "Kilobytes that may be downloaded per day.",
    ),
    class(
        "Downloads per day",
        "FileCountLimit",
        Kind::Number(0, 4_294_967_295),
        "unlimited",
        "Files that may be downloaded per day.",
    ),
    class(
        "Download ratio",
        "FileRatio",
        Kind::Number(0, 65535),
        "0",
        "Kilobytes downloaded per kilobyte uploaded; 0 turns ratios off.",
    ),
    class(
        "Ratio-free KB",
        "RatioFree|Free",
        Kind::Number(0, 65535),
        "0",
        "Kilobytes downloaded before the ratio applies.",
    ),
    class(
        "Upload reward %",
        "UploadReward|Reward",
        Kind::Number(0, 65535),
        "0",
        "Percentage of upload time given back to the caller.",
    ),
    class(
        "Login file",
        "LoginFile|File",
        TEXT,
        "",
        "A display file shown at logon to this class.",
    ),
    class(
        "Flags",
        "Flags",
        Kind::Flags(ACCESS_FLAGS),
        "",
        "File and time privileges.",
    ),
    class(
        "Mail flags",
        "MailFlags|Mail",
        Kind::Flags(MAIL_FLAGS),
        "",
        "Message privileges.",
    ),
    class(
        "User flags",
        "UserFlags|User",
        TEXT,
        "0",
        "A 32-bit value tested by access expressions, in decimal or hexadecimal (0x...).",
    ),
];

#[cfg(test)]
mod coverage;
