use std::collections::BTreeMap;
use std::path::PathBuf;

use imp_config::{
    AccessDefinitions, ConfigCheck, ConfigItem, Diagnostic, Directive, MaxCtlSettings, MenuCommand,
    MenuDefinitions, SectionKind, SessionKeyword, Severity, SourceLocation, SystemConfig, doors,
    system_resolver,
};
use imp_core::access::AccessEvaluator;
use imp_paths::SysPath;

#[derive(Default)]
pub(crate) struct References(Vec<Problem>);

struct Problem {
    location: SourceLocation,
    message: &'static str,
    value: String,
}

const ACCESS: &str = "Invalid access expression or undefined access class";
const MENU: &str = "Undefined menu reference";
const DOOR: &str = "Undefined door profile";
const ACTION: &str = "Undefined or incompatible event action";
const DISPLAY: &str = "Display file could not be resolved";
const PATH: &str = "Path cannot be resolved inside the configured system";
const FILE: &str = "Referenced file or directory could not be resolved";

impl References {
    pub(crate) fn inspect(config: &SystemConfig) -> Self {
        let mut references = Self::default();
        let settings = MaxCtlSettings::parse(config).ok();
        let path = system_resolver(config, settings.as_ref()).ok();
        let classes = AccessDefinitions::parse(config).ok();
        let access = classes.as_ref().map(AccessDefinitions::evaluator);
        if let (Some(settings), Some(classes)) = (&settings, &classes) {
            references.logon_level(settings, classes);
        }
        let menus = MenuDefinitions::parse(config).ok();
        references.menus(
            path.as_ref(),
            access.as_ref(),
            menus.as_ref(),
            settings.as_ref(),
        );
        let has_menu = |name: &str| {
            name.contains('%')
                || menus
                    .as_ref()
                    .is_none_or(|menus| menus.find(name).is_some())
        };
        references.session(path.as_ref(), settings.as_ref(), menus.as_ref());
        for item in &config.items {
            let (kind, directives) = match item {
                ConfigItem::Directive(directive) => (None, std::slice::from_ref(directive)),
                ConfigItem::Section(section) => (Some(section.kind), section.directives.as_slice()),
            };
            for directive in directives {
                let word = directive.keyword.text.to_ascii_lowercase();
                let arg = directive.arguments.first();
                let location = &directive.keyword.location;
                let value = |skip| joined(directive.arguments.get(skip..).unwrap_or_default());
                match (kind, word.as_str()) {
                    (None, "msgdivisionbegin" | "filedivisionbegin") => {
                        references.access(access.as_ref(), directive.arguments.get(1));
                    }
                    (None | Some(SectionKind::System), _) => {
                        references.system_path(path.as_ref(), directive, &word);
                    }
                    (Some(SectionKind::MsgArea | SectionKind::FileArea), "acs" | "override") => {
                        let override_line = word == "override";
                        let index = if override_line { 2 } else { 0 };
                        references.access(access.as_ref(), directive.arguments.get(index));
                        if override_line && let Some(target) = arg {
                            references.require(
                                has_menu(&target.text),
                                &target.location,
                                MENU,
                                &target.text,
                            );
                        }
                    }
                    (Some(SectionKind::MsgArea | SectionKind::FileArea), "menuname") => {
                        if let Some(target) = directive.arguments.get(1) {
                            references.require(
                                has_menu(&target.text),
                                &target.location,
                                MENU,
                                &target.text,
                            );
                        }
                    }
                    (Some(SectionKind::FileArea), "download" | "upload") => {
                        references.path(path.as_ref(), location, &value(0), PathKind::Directory);
                    }
                    (Some(SectionKind::MsgArea), "path" | "attach")
                    | (Some(SectionKind::FileArea), "filesbbs" | "filelist")
                    | (Some(SectionKind::Reader), "work" | "archivers")
                    | (Some(SectionKind::Protocol), "controlfile" | "logfile") => {
                        references.path(path.as_ref(), location, &value(0), PathKind::Output);
                    }
                    (Some(SectionKind::MsgArea | SectionKind::FileArea), "barricade") => {
                        if let Some(target) = arg {
                            references.require(
                                has_menu(&target.text),
                                &target.location,
                                MENU,
                                &target.text,
                            );
                        }
                        references.path(path.as_ref(), location, &value(1), PathKind::File);
                    }
                    (Some(SectionKind::Access), "loginfile") => {
                        references.display(path.as_ref(), location, &value(0));
                    }
                    _ => {}
                }
            }
        }
        references
    }

    fn logon_level(&mut self, settings: &MaxCtlSettings, classes: &AccessDefinitions) {
        let level = settings.session.iter().rev().find(|setting| {
            setting.keyword == SessionKeyword::Logon
                && setting
                    .arguments
                    .first()
                    .is_some_and(|token| token.is_keyword("level"))
        });
        if let Some(name) = level.and_then(|setting| setting.arguments.get(1)) {
            let known = name.text.parse::<u16>().is_ok()
                || classes.classes.iter().any(|class| {
                    class.name.eq_ignore_ascii_case(&name.text)
                        || class
                            .alias
                            .as_deref()
                            .is_some_and(|alias| alias.eq_ignore_ascii_case(&name.text))
                });
            self.require(known, &name.location, ACCESS, &name.text);
        }
    }

    fn session(
        &mut self,
        paths: Option<&SysPath>,
        settings: Option<&MaxCtlSettings>,
        menus: Option<&MenuDefinitions>,
    ) {
        let Some(settings) = settings else { return };
        if let Some(menus) = menus
            && let Some(first) = menus.menus.first()
        {
            let configured = settings.session.iter().rev().find(|setting| {
                setting.keyword == SessionKeyword::First
                    && setting
                        .arguments
                        .first()
                        .is_some_and(|token| token.is_keyword("menu"))
            });
            let (location, name) = configured
                .and_then(|setting| setting.arguments.get(1))
                .map_or((&first.location, "MAIN"), |token| {
                    (&token.location, token.text.as_str())
                });
            self.require(menus.find(name).is_some(), location, MENU, name);
        }
        for item in &settings.session {
            if let Some((_, name)) = doors::hook(item) {
                self.require(
                    name.strip_prefix('@')
                        .is_some_and(|name| has_door(Some(settings), name)),
                    &item.location,
                    DOOR,
                    name,
                );
            } else if matches!(item.keyword, SessionKeyword::DisplayFile(_)) {
                self.display(paths, &item.location, &joined(&item.arguments));
            }
        }
    }

    fn menus(
        &mut self,
        paths: Option<&SysPath>,
        access: Option<&AccessEvaluator>,
        menus: Option<&MenuDefinitions>,
        settings: Option<&MaxCtlSettings>,
    ) {
        let Some(menus) = menus else { return };
        for menu in &menus.menus {
            for display in [&menu.header_file, &menu.menu_file].into_iter().flatten() {
                self.display(paths, &display.location, &display.path);
            }
            for option in &menu.options {
                let mut expression = |value: &str| {
                    if let Some(access) = access {
                        self.require(
                            access.validate(value).is_ok(),
                            &option.location,
                            ACCESS,
                            value,
                        );
                    }
                };
                expression(&option.access);
                let Some(arg) = option.argument.as_deref() else {
                    continue;
                };
                match option.command {
                    MenuCommand::LinkMenu | MenuCommand::DisplayMenu => self.require(
                        arg.contains('%') || menus.find(arg).is_some(),
                        &option.location,
                        MENU,
                        arg,
                    ),
                    MenuCommand::If => expression(arg),
                    MenuCommand::XternRun | MenuCommand::XternChain | MenuCommand::XternDos => {
                        if let Some(name) = arg.strip_prefix('@') {
                            self.require(has_door(settings, name), &option.location, DOOR, name);
                        }
                    }
                    MenuCommand::XternErlvl => {
                        let level = arg.parse::<u16>().ok();
                        let exists = settings.is_none_or(|settings| {
                            settings.v4.event_actions.iter().any(|action| {
                                !action.exclusive
                                    && matches!(
                                        action.kind,
                                        imp_config::EventActionKind::Command { .. }
                                    )
                                    && (level == Some(action.errorlevel)
                                        || action.name.eq_ignore_ascii_case(arg))
                            })
                        });
                        self.require(exists, &option.location, ACTION, arg);
                    }
                    MenuCommand::DisplayFile => self.display(paths, &option.location, arg),
                    _ => {}
                }
            }
        }
    }
    fn system_path(&mut self, paths: Option<&SysPath>, directive: &Directive, word: &str) {
        let args = &directive.arguments;
        let first = args.first().map(|arg| arg.text.to_ascii_lowercase());
        let (index, kind) = match (word, first.as_deref()) {
            ("path", Some("remap")) => (2, PathKind::Output),
            ("path", _)
            | ("log", Some("file"))
            | ("ssh", Some("hostkey"))
            | ("uses" | "file", Some("password" | "access" | "callers")) => (1, PathKind::Output),
            #[cfg(unix)]
            ("admin", Some("socket")) => (1, PathKind::Output),
            ("door", Some("profile")) => (4, PathKind::File),
            ("door", Some("fossil")) => (2, PathKind::File),
            ("event", Some("action"))
                if args.get(4).is_some_and(|arg| arg.is_keyword("command")) =>
            {
                (5, PathKind::File)
            }
            ("event", Some("action"))
                if args.get(4).is_some_and(|arg| arg.is_keyword("maxtoss")) =>
            {
                (6, PathKind::File)
            }
            _ => return,
        };
        if let Some(arg) = args.get(index) {
            let value = if matches!(word, "door" | "event") {
                arg.text.clone()
            } else {
                joined(&args[index..])
            };
            self.path(paths, &arg.location, &value, kind);
        }
        if word == "door"
            && args.get(2).is_some_and(|arg| arg.is_keyword("dosbox"))
            && let Some(dir) = args.get(5)
        {
            self.path(paths, &dir.location, &dir.text, PathKind::Directory);
        }
    }

    fn display(&mut self, paths: Option<&SysPath>, location: &SourceLocation, value: &str) {
        // Dynamic display substitutions are resolved in the caller's session.
        if !value.is_empty()
            && !value.contains('%')
            && let Some(paths) = paths
        {
            let found = paths
                .resolve_with_extensions(
                    value,
                    &["", ".bbs", ".ans", ".avt", ".txt", ".rip", ".gbs", ".rbs"],
                )
                .is_ok_and(|path| path.is_some_and(|path| path.is_file()));
            self.require(found, location, DISPLAY, value);
        }
    }

    fn path(
        &mut self,
        paths: Option<&SysPath>,
        location: &SourceLocation,
        value: &str,
        kind: PathKind,
    ) {
        if let Some(paths) = paths {
            let found = match kind {
                PathKind::File => paths
                    .resolve_existing(value)
                    .is_ok_and(|path| path.is_file()),
                PathKind::Directory => paths
                    .resolve_existing(value)
                    .is_ok_and(|path| path.is_dir()),
                PathKind::Output => paths.resolve(value).is_ok(),
            };
            let message = if matches!(kind, PathKind::Output) {
                PATH
            } else {
                FILE
            };
            self.require(found, location, message, value);
        }
    }

    fn access(&mut self, access: Option<&AccessEvaluator>, expr: Option<&imp_config::Token>) {
        if let (Some(access), Some(expr)) = (access, expr) {
            self.require(
                access.validate(&expr.text).is_ok(),
                &expr.location,
                ACCESS,
                &expr.text,
            );
        }
    }

    fn require(&mut self, ok: bool, location: &SourceLocation, message: &'static str, value: &str) {
        if !ok {
            self.0.push(Problem {
                location: location.clone(),
                message,
                value: value.to_owned(),
            });
        }
    }

    pub(crate) fn report(self, baseline: &Self, check: &mut ConfigCheck) {
        let mut existing = BTreeMap::<(&PathBuf, &str, &str), usize>::new();
        for problem in &baseline.0 {
            *existing
                .entry((&problem.location.file, problem.message, &problem.value))
                .or_default() += 1;
        }
        for problem in &self.0 {
            let prior = existing
                .entry((&problem.location.file, problem.message, &problem.value))
                .or_default();
            let severity = if *prior == 0 {
                Severity::Error
            } else {
                *prior -= 1;
                Severity::Warning
            };
            check.diagnostics.push(Diagnostic {
                location: problem.location.clone(),
                severity,
                message: problem.message.into(),
            });
        }
    }

    pub(crate) fn is_safe_message(message: &str) -> bool {
        [ACCESS, MENU, DOOR, ACTION, DISPLAY, PATH, FILE].contains(&message)
    }
}

#[derive(Clone, Copy)]
enum PathKind {
    Output,
    File,
    Directory,
}

fn has_door(settings: Option<&MaxCtlSettings>, name: &str) -> bool {
    settings.is_none_or(|settings| {
        settings
            .v4
            .doors
            .iter()
            .any(|door| door.name.eq_ignore_ascii_case(name))
    })
}

fn joined(tokens: &[imp_config::Token]) -> String {
    tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}
