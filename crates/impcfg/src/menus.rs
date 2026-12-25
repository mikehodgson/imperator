//! The menu tree and the settings each menu edits.

use crate::model::{Kind, Setting};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Where {
    System,
    Session,
}

pub(crate) enum Item {
    Menu(&'static Menu),
    Setting(Where, Setting),
    Classes,
    Links,
    Check,
}

pub(crate) struct Menu {
    pub(crate) title: &'static str,
    pub(crate) items: &'static [(&'static str, Item)],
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
    Item::Setting(Where::System, setting(keyword, kind, default, help))
}

const fn session(
    keyword: &'static str,
    kind: Kind,
    default: &'static str,
    help: &'static str,
) -> Item {
    Item::Setting(Where::Session, setting(keyword, kind, default, help))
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
        ("Access Classes", Item::Classes),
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
                "<DOS-prefix> <native-prefix>, for example C:\\Max\\ /opt/max. Maps v3 paths to \
                 this host; the longest prefix wins.",
            ),
        ),
        (
            "Password file",
            system(
                "File|Uses Password",
                TEXT,
                "",
                "v3 user file used for migration.",
            ),
        ),
        (
            "Access file",
            system("File|Uses Access", TEXT, "", "v3 compiled access file."),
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
                "Trusts the RLogin user field. Enable only behind a trusted gateway.",
            ),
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
    ],
};

static NETWORKS: Menu = Menu {
    title: "Mail Networks",
    items: &[("FTN link passwords", Item::Links)],
};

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

pub(crate) static CLASS: &[Setting] = &[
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
        "One letter used in v3-style access expressions.",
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
