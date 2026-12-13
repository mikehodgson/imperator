//! Offline validation of a complete v3 system directory (`maxctl config check`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use max_paths::{PathError, PathRemap, SysPath};

use crate::{
    AccessDefinitions, ArchiverDefinitions, AreaDefinitions, AreaEntry, ColorDefinitions,
    ConfigItem, Diagnostic, EventFile, LanguageDefinitions, LtfFile, MadFile, MaxCtlSettings,
    MenuCommand, MenuDefinitions, ProtocolDefinitions, ReaderSettings, SectionKind, Severity,
    SourceLocation, SystemConfig, SystemPath, V3Platform,
};

/// Counts of the definitions found by [`ConfigCheck::run`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CheckSummary {
    /// Control files read, counting each distinct file once.
    pub control_files: usize,
    /// Message areas, including those inside divisions.
    pub message_areas: usize,
    /// Message divisions.
    pub message_divisions: usize,
    /// File areas, including those inside divisions.
    pub file_areas: usize,
    /// File divisions.
    pub file_divisions: usize,
    /// Menu sections.
    pub menus: usize,
    /// Options across all menus.
    pub menu_options: usize,
    /// Access classes.
    pub access_classes: usize,
    /// Languages listed in the `Language` section.
    pub languages: usize,
    /// Languages whose `.mad` or `.ltf` file loaded successfully.
    pub languages_loaded: usize,
    /// External protocols.
    pub protocols: usize,
    /// Archivers defined in the reader's archiver file.
    pub archivers: usize,
    /// Events in the task's event file.
    pub events: usize,
}

/// The result of validating a system directory without starting the BBS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigCheck {
    /// Entry control file as given.
    pub entry: PathBuf,
    /// Control and data files read, in first-visit order without repeats.
    pub files: Vec<PathBuf>,
    /// Every diagnostic in discovery order. `Info` entries mark v3 features v4 ignores.
    pub diagnostics: Vec<Diagnostic>,
    /// Definition counts.
    pub summary: CheckSummary,
}

impl ConfigCheck {
    /// Loads `entry` (normally `max.ctl`) and every file it references, collecting diagnostics.
    ///
    /// Each parser runs independently, so one malformed file does not hide problems in others.
    /// `Path Remap` entries are honoured. When `Path System` is a DOS path that no remap covers,
    /// it is mapped to the directory containing `entry`, as a migrated v3 tree expects.
    pub fn run(entry: impl AsRef<Path>) -> Self {
        let entry = entry.as_ref();
        match SystemConfig::load(entry) {
            Ok((config, diagnostics)) => {
                let mut check = Self::from_config(&config, diagnostics);
                if !entry.is_dir() {
                    entry.clone_into(&mut check.entry);
                }
                check
            }
            Err(error) => Self {
                entry: entry.to_owned(),
                files: Vec::new(),
                diagnostics: vec![error],
                summary: CheckSummary::default(),
            },
        }
    }

    /// Checks an already loaded configuration, including its referenced files.
    pub fn from_config(config: &SystemConfig, diagnostics: Vec<Diagnostic>) -> Self {
        let mut check = Self {
            entry: config.entry.clone(),
            files: Vec::new(),
            diagnostics,
            summary: CheckSummary::default(),
        };
        for file in &config.files {
            check.add_file(file.clone());
        }
        check.summary.control_files = check.files.len();
        check.check_config(config);
        check
    }

    /// Returns the number of diagnostics with `severity`.
    pub fn count(&self, severity: Severity) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == severity)
            .count()
    }

    /// Returns whether any diagnostic is an error.
    pub fn has_errors(&self) -> bool {
        self.count(Severity::Error) > 0
    }

    /// Groups diagnostics by file, ordered by first file visit, then by line and column.
    pub fn by_file(&self) -> Vec<(&Path, Vec<&Diagnostic>)> {
        let mut order: Vec<&Path> = self.files.iter().map(PathBuf::as_path).collect();
        for diagnostic in &self.diagnostics {
            let file = diagnostic.location.file.as_path();
            if !order.contains(&file) {
                order.push(file);
            }
        }
        let mut groups: BTreeMap<usize, Vec<&Diagnostic>> = BTreeMap::new();
        for diagnostic in &self.diagnostics {
            let file = diagnostic.location.file.as_path();
            let index = order.iter().position(|item| *item == file).unwrap_or(0);
            groups.entry(index).or_default().push(diagnostic);
        }
        groups
            .into_iter()
            .map(|(index, mut diagnostics)| {
                diagnostics.sort_by_key(|item| (item.location.line, item.location.column));
                (order[index], diagnostics)
            })
            .collect()
    }

    fn add_file(&mut self, file: PathBuf) {
        if !self.files.contains(&file) {
            self.files.push(file);
        }
    }

    fn take<T>(
        &mut self,
        result: Result<T, Diagnostic>,
        diagnostics: impl FnOnce(&mut T) -> &mut Vec<Diagnostic>,
    ) -> Option<T> {
        match result {
            Ok(mut value) => {
                self.diagnostics.append(diagnostics(&mut value));
                Some(value)
            }
            Err(error) => {
                self.diagnostics.push(error);
                None
            }
        }
    }

    fn check_config(&mut self, config: &SystemConfig) {
        let settings = self.take(MaxCtlSettings::parse(config), |value| {
            &mut value.diagnostics
        });
        let resolver = match system_resolver(config, settings.as_ref()) {
            Ok(resolver) => resolver,
            Err(error) => {
                self.diagnostics.push(Diagnostic {
                    location: start(&config.entry),
                    severity: Severity::Error,
                    message: format!("cannot open system directory: {error}"),
                });
                return;
            }
        };

        if let Some(access) = self.take(AccessDefinitions::parse(config), |value| {
            &mut value.diagnostics
        }) {
            self.summary.access_classes = access.classes.len();
        }
        if let Some(areas) = self.take(AreaDefinitions::parse(config), |value| {
            &mut value.diagnostics
        }) {
            (self.summary.message_areas, self.summary.message_divisions) =
                count_entries(&areas.message);
            (self.summary.file_areas, self.summary.file_divisions) = count_entries(&areas.file);
        }
        if let Some(menus) = self.take(MenuDefinitions::parse(config), |value| {
            &mut value.diagnostics
        }) {
            self.check_menus(&menus);
        }
        self.take(ColorDefinitions::parse(config), |value| {
            &mut value.diagnostics
        });
        if let Some(protocols) = self.take(ProtocolDefinitions::parse(config), |value| {
            &mut value.diagnostics
        }) {
            self.summary.protocols = protocols.protocols.len();
        }
        if let Some(languages) = self.take(LanguageDefinitions::parse(config), |value| {
            &mut value.diagnostics
        }) {
            let language_path = settings
                .as_ref()
                .and_then(|settings| system_path(settings, SystemPath::Language))
                .unwrap_or_default();
            self.check_languages(&languages, &language_path, &resolver);
        }
        if let Some(reader) = self.take(ReaderSettings::parse(config), |value| {
            &mut value.diagnostics
        }) && let Some(archivers) = reader.archivers
        {
            let location = find_directive(config, SectionKind::Reader, "archivers")
                .unwrap_or_else(|| start(&config.entry));
            self.check_archivers(&archivers, location, &resolver);
        }
        let task = settings.as_ref().map_or(0, |settings| settings.system.task);
        self.check_events(config, task, &resolver);
    }

    fn check_menus(&mut self, menus: &MenuDefinitions) {
        self.summary.menus = menus.menus.len();
        for menu in &menus.menus {
            self.summary.menu_options += menu.options.len();
            for option in &menu.options {
                match option.command {
                    MenuCommand::XternErlvl
                    | MenuCommand::XternChain
                    | MenuCommand::XternConcur => {
                        self.diagnostics.push(Diagnostic {
                            location: option.location.clone(),
                            severity: Severity::Info,
                            message: format!(
                                "unsupported in v4: `{}` options are not offered",
                                option.keyword
                            ),
                        });
                    }
                    MenuCommand::DisplayMenu | MenuCommand::LinkMenu => {
                        let target = option.argument.as_deref().unwrap_or_default();
                        if !target.contains('%') && menus.find(target).is_none() {
                            self.diagnostics.push(Diagnostic {
                                location: option.location.clone(),
                                severity: Severity::Warning,
                                message: format!(
                                    "`{}` names undefined menu `{target}`",
                                    option.keyword
                                ),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn check_languages(
        &mut self,
        languages: &LanguageDefinitions,
        language_path: &str,
        resolver: &SysPath,
    ) {
        self.summary.languages = languages.languages.len();
        if languages.languages.is_empty() {
            return;
        }
        for language in &languages.languages {
            let base = join_v3(language_path, &language.name);
            let result = match resolver.resolve_with_extensions(&base, &[".mad", ".ltf"]) {
                Ok(Some(path)) => self.load_language(&base, &path, resolver, &language.location),
                Ok(None) => Err(Diagnostic {
                    location: language.location.clone(),
                    severity: Severity::Error,
                    message: format!("language file `{base}.mad` or `{base}.ltf` not found"),
                }),
                Err(error) => Err(Diagnostic {
                    location: language.location.clone(),
                    severity: Severity::Error,
                    message: format!("cannot resolve language `{}`: {error}", language.name),
                }),
            };
            match result {
                Ok(()) => self.summary.languages_loaded += 1,
                Err(error) => self.diagnostics.push(error),
            }
        }
    }

    fn load_language(
        &mut self,
        base: &str,
        path: &Path,
        resolver: &SysPath,
        location: &SourceLocation,
    ) -> Result<(), Diagnostic> {
        let is_mad = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mad"));
        if is_mad {
            let mad = MadFile::load(&format!("{base}.mad"), resolver, V3Platform::Nt)?;
            for file in mad.files {
                self.add_file(file);
            }
        } else {
            LtfFile::load(path).map_err(|error| Diagnostic {
                location: location.clone(),
                severity: Severity::Error,
                message: format!("cannot load `{}`: {error}", path.display()),
            })?;
            self.add_file(path.to_owned());
        }
        Ok(())
    }

    fn check_archivers(&mut self, archivers: &str, location: SourceLocation, resolver: &SysPath) {
        let path = match resolver.resolve_existing(archivers) {
            Ok(path) => path,
            Err(error) => {
                self.diagnostics.push(Diagnostic {
                    location,
                    severity: Severity::Warning,
                    message: format!("archiver file unavailable, QWK packing is disabled: {error}"),
                });
                return;
            }
        };
        self.add_file(path.clone());
        if let Some(definitions) = self
            .take(ArchiverDefinitions::load(&path, V3Platform::Nt), |value| {
                &mut value.diagnostics
            })
        {
            self.summary.archivers = definitions.archivers.len();
        }
    }

    fn check_events(&mut self, config: &SystemConfig, task: u8, resolver: &SysPath) {
        let name = EventFile::file_name(task);
        match resolver.resolve_existing(&name) {
            Ok(path) => match EventFile::load(&path) {
                Ok(mut events) => {
                    self.add_file(path);
                    self.summary.events = events.events.len();
                    self.diagnostics.append(&mut events.diagnostics);
                }
                Err(error) => self.diagnostics.push(Diagnostic {
                    location: start(&path),
                    severity: Severity::Error,
                    message: format!("cannot read event file: {error}"),
                }),
            },
            Err(PathError::NotFound(_)) => self.diagnostics.push(Diagnostic {
                location: start(&config.entry),
                severity: Severity::Info,
                message: format!("no event file `{name}`; no events are scheduled"),
            }),
            Err(error) => self.diagnostics.push(Diagnostic {
                location: start(&config.entry),
                severity: Severity::Error,
                message: format!("cannot resolve event file `{name}`: {error}"),
            }),
        }
    }
}

/// Builds the resolver for a loaded system: its root, `Path Remap` entries, and `Path System`.
///
/// # Errors
///
/// Returns an error if the system root cannot be used as a path root.
pub fn system_resolver(
    config: &SystemConfig,
    settings: Option<&MaxCtlSettings>,
) -> Result<SysPath, PathError> {
    let root = config.entry.parent().unwrap_or(&config.entry);
    let mut resolver = SysPath::new(root)?;
    let Some(settings) = settings else {
        return Ok(resolver);
    };
    for remap in &settings.v4.path_remaps {
        resolver.add_remap(remap.clone());
    }
    if let Some(system) = system_path(settings, SystemPath::System)
        && !system.is_empty()
        && resolver.resolve(&system).is_err()
    {
        resolver.add_remap(PathRemap::new(&system, root));
    }
    Ok(resolver)
}

fn system_path(settings: &MaxCtlSettings, kind: SystemPath) -> Option<String> {
    settings
        .system
        .paths
        .iter()
        .rev()
        .find(|(path, _)| *path == kind)
        .map(|(_, value)| value.clone())
}

fn join_v3(directory: &str, name: &str) -> String {
    if directory.is_empty() || directory.ends_with(['\\', '/', ':']) {
        format!("{directory}{name}")
    } else {
        format!("{directory}\\{name}")
    }
}

fn count_entries<T>(entries: &[AreaEntry<T>]) -> (usize, usize) {
    entries
        .iter()
        .fold((0, 0), |(areas, divisions), entry| match entry {
            AreaEntry::Area(_) => (areas + 1, divisions),
            AreaEntry::Division(division) => {
                let (child_areas, child_divisions) = count_entries(&division.children);
                (areas + child_areas, divisions + child_divisions + 1)
            }
        })
}

fn find_directive(
    config: &SystemConfig,
    kind: SectionKind,
    keyword: &str,
) -> Option<SourceLocation> {
    config.items.iter().find_map(|item| match item {
        ConfigItem::Section(section) if section.kind == kind => section
            .directives
            .iter()
            .find(|directive| directive.keyword.is_keyword(keyword))
            .map(|directive| directive.keyword.location.clone()),
        _ => None,
    })
}

fn start(file: &Path) -> SourceLocation {
    SourceLocation {
        file: file.to_owned(),
        line: 1,
        column: 1,
    }
}
