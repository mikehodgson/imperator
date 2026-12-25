//! Typed settings over the loaded control tree, edited as minimal byte
//! patches that keep every other line, comment, and include untouched.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use imp_config::{
    ConfigCheck, ConfigItem, Directive, Section, SectionKind, Severity, SystemConfig,
};

use crate::ctl::Control;
use crate::references::References;
use crate::source::{self, Patch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// One argument, quoted when it contains spaces.
    Text,
    /// Space-separated arguments written as typed.
    Words,
    Number(i64, i64),
    /// The directive's presence turns the option on.
    Toggle,
    /// `on` or `off`.
    Switch,
    Choice(&'static [&'static str]),
    /// Options written together on one line; `|` separates accepted spellings.
    Flags(&'static [&'static str]),
    /// Options written one per line, such as a protocol's `Type` lines.
    FlagLines(&'static [&'static str]),
    /// The name of an access class.
    Class,
    /// A repeatable directive with one value per line.
    Lines,
    /// Whole lines of a block other than these property keywords, such as a
    /// menu's options; quotes are kept as typed.
    Options(&'static [&'static str]),
}

/// The label shown for a flag option, ignoring alternative spellings.
pub(crate) fn option_label(option: &str) -> &str {
    option.split('|').next().unwrap_or(option)
}

pub(crate) fn option_matches(option: &str, value: &str) -> bool {
    option
        .split('|')
        .any(|spelling| spelling.eq_ignore_ascii_case(value))
}

#[derive(Clone, Copy)]
pub(crate) struct Setting {
    pub(crate) label: &'static str,
    /// Keyword words; `|` separates accepted spellings, the first is written.
    pub(crate) keyword: &'static str,
    pub(crate) kind: Kind,
    pub(crate) default: &'static str,
    pub(crate) help: &'static str,
}

/// Where a setting lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Top-level directives and the System section.
    System,
    /// Every section of one kind, such as Session or Reader.
    Section(SectionKind),
    /// The n-th section of a named kind, such as one access class or area.
    Block(SectionKind, usize),
}

impl Setting {
    fn words(&self) -> Vec<Vec<&'static str>> {
        self.keyword
            .split(' ')
            .map(|word| word.split('|').collect())
            .collect()
    }

    fn written(&self) -> String {
        self.words()
            .iter()
            .map(|alternatives| alternatives[0])
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn matches(&self, directive: &Directive) -> bool {
        if let Kind::Options(properties) = self.kind {
            return !properties
                .iter()
                .any(|property| directive.keyword.text.eq_ignore_ascii_case(property));
        }
        let words = self.words();
        let tokens: Vec<_> = std::iter::once(&directive.keyword)
            .chain(&directive.arguments)
            .collect();
        words.len() <= tokens.len()
            && words.iter().zip(&tokens).all(|(alternatives, token)| {
                alternatives
                    .iter()
                    .any(|word| token.text.eq_ignore_ascii_case(word))
            })
    }

    /// How many tokens of a matching line are keyword words.
    fn prefix(&self) -> usize {
        if matches!(self.kind, Kind::Options(_)) {
            0
        } else {
            self.words().len()
        }
    }

    /// The line for a formatted value.
    pub(crate) fn line(&self, text: &str) -> String {
        let written = self.written();
        if text.is_empty() {
            written
        } else if written.is_empty() {
            text.to_owned()
        } else {
            format!("{written} {text}")
        }
    }

    fn value_of(&self, directive: &Directive) -> String {
        let quoted = matches!(self.kind, Kind::Words | Kind::Lines | Kind::Options(_));
        std::iter::once(&directive.keyword)
            .chain(&directive.arguments)
            .skip(self.prefix())
            .map(|token| {
                if quoted && token.quoted {
                    format!("\"{}\"", token.text)
                } else {
                    token.text.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Formats a typed value as control-file arguments.
    pub(crate) fn format(&self, value: &str) -> Result<String> {
        match self.kind {
            Kind::Toggle => Ok(String::new()),
            Kind::Words | Kind::Lines => source::words(value),
            Kind::Options(_) => source::quoted_words(value),
            Kind::Flags(_) | Kind::FlagLines(_) => {
                let words = value
                    .split_whitespace()
                    .map(source::argument)
                    .collect::<Result<Vec<_>>>()?;
                ensure!(!words.is_empty(), "A value is required");
                Ok(words.join(" "))
            }
            Kind::Number(min, max) => {
                let number: i64 = value
                    .trim()
                    .parse()
                    .ok()
                    .filter(|number| (min..=max).contains(number))
                    .with_context(|| format!("Enter a number from {min} to {max}"))?;
                Ok(number.to_string())
            }
            Kind::Text | Kind::Switch | Kind::Choice(_) | Kind::Class => {
                ensure!(!value.trim().is_empty(), "A value is required");
                source::argument(value.trim())
            }
        }
    }
}

/// The staged state of every edited file and the configuration it produces.
pub(crate) struct Draft {
    staged: BTreeMap<PathBuf, Vec<u8>>,
    pub(crate) config: SystemConfig,
    pub(crate) check: ConfigCheck,
    baseline: References,
}

pub(crate) type Patches = BTreeMap<PathBuf, Vec<Patch>>;

/// One change to a list of lines; see [`Draft::edit`].
pub(crate) enum Edit<'a> {
    Add(&'a Setting, String),
    Set(&'a Setting, usize, String),
    Remove(&'a Setting, usize),
}

impl Draft {
    pub(crate) fn open(control: &Control) -> Result<Self> {
        let (config, diagnostics) = control
            .load_candidates(&BTreeMap::new())
            .map_err(|_| anyhow::anyhow!("Configuration could not be loaded"))?;
        let baseline = References::inspect(&config);
        let mut check = ConfigCheck::from_config(&config, diagnostics);
        References::inspect(&config).report(&baseline, &mut check);
        Ok(Self {
            staged: BTreeMap::new(),
            config,
            check,
            baseline,
        })
    }

    pub(crate) fn staged(&self) -> &BTreeMap<PathBuf, Vec<u8>> {
        &self.staged
    }

    pub(crate) fn dirty(&self) -> bool {
        !self.staged.is_empty()
    }

    pub(crate) fn bytes<'a>(&'a self, control: &'a Control, path: &Path) -> Result<&'a [u8]> {
        self.staged
            .get(path)
            .map(Vec::as_slice)
            .or_else(|| control.bytes(path))
            .context("not a loaded control file")
    }

    pub(crate) fn sections(&self, kind: SectionKind) -> impl Iterator<Item = &Section> {
        self.config.items.iter().filter_map(move |item| match item {
            ConfigItem::Section(section) if section.kind == kind => Some(section),
            _ => None,
        })
    }

    fn targets(&self, scope: &Scope) -> Vec<&Section> {
        match *scope {
            Scope::System => self.sections(SectionKind::System).collect(),
            Scope::Section(kind) => self.sections(kind).collect(),
            Scope::Block(kind, index) => self.sections(kind).nth(index).into_iter().collect(),
        }
    }

    fn scope(&self, scope: &Scope) -> Vec<&Directive> {
        let targets = self.targets(scope);
        let mut found = Vec::new();
        for item in &self.config.items {
            match item {
                ConfigItem::Directive(directive) if *scope == Scope::System => {
                    found.push(directive);
                }
                ConfigItem::Section(section)
                    if targets.iter().any(|target| std::ptr::eq(*target, section)) =>
                {
                    found.extend(&section.directives);
                }
                _ => {}
            }
        }
        found
    }

    /// The effective value, or `None` when the default applies.
    pub(crate) fn value(&self, setting: &Setting, scope: &Scope) -> Option<String> {
        let mut matching = self
            .scope(scope)
            .into_iter()
            .filter(|directive| setting.matches(directive));
        match setting.kind {
            Kind::Toggle => matching.next().map(|_| "Yes".to_owned()),
            Kind::Flags(_) | Kind::FlagLines(_) => {
                let flags: Vec<_> = matching
                    .map(|directive| setting.value_of(directive))
                    .collect();
                (!flags.is_empty()).then(|| flags.join(" "))
            }
            _ => matching
                .next_back()
                .map(|directive| setting.value_of(directive)),
        }
    }

    pub(crate) fn lines(&self, setting: &Setting, scope: &Scope) -> Vec<String> {
        self.scope(scope)
            .into_iter()
            .filter(|directive| setting.matches(directive))
            .map(|directive| setting.value_of(directive))
            .collect()
    }

    /// Sets a value, or with `None` removes it so the default applies.
    pub(crate) fn set(
        &mut self,
        control: &Control,
        setting: &Setting,
        scope: &Scope,
        value: Option<&str>,
    ) -> Result<()> {
        let matching: Vec<_> = self
            .scope(scope)
            .into_iter()
            .filter(|directive| setting.matches(directive))
            .collect();
        let mut patches = Patches::new();
        let keep = match (value, setting.kind) {
            (_, Kind::FlagLines(_)) | (None, _) => None,
            (Some(_), Kind::Toggle) if !matching.is_empty() => return Ok(()),
            (Some(_), _) => matching.last(),
        };
        for directive in &matching {
            if keep.is_none_or(|kept| !std::ptr::eq(*kept, *directive))
                && (keep.is_none() || matches!(setting.kind, Kind::Flags(_)))
            {
                self.remove_line(control, &mut patches, directive)?;
            }
        }
        if let Some(value) = value {
            let text = setting.format(value)?;
            match keep {
                Some(directive) => {
                    self.replace(control, &mut patches, setting, directive, &text)?;
                }
                None if matches!(setting.kind, Kind::FlagLines(_)) => {
                    let lines: Vec<_> = text.split(' ').map(str::to_owned).collect();
                    self.insert(control, &mut patches, setting, scope, &lines)?;
                }
                None => self.insert(control, &mut patches, setting, scope, &[text])?,
            }
        }
        self.commit(control, &patches)
    }

    /// Adds (`index` is `None`), replaces, or removes one line of a list.
    pub(crate) fn set_line(
        &mut self,
        control: &Control,
        setting: &Setting,
        scope: &Scope,
        index: Option<usize>,
        value: Option<&str>,
    ) -> Result<()> {
        let mut patches = Patches::new();
        let directive = index.and_then(|index| {
            self.scope(scope)
                .into_iter()
                .filter(|directive| setting.matches(directive))
                .nth(index)
        });
        match (directive, value) {
            (Some(directive), Some(value)) => {
                let text = setting.format(value)?;
                self.replace(control, &mut patches, setting, directive, &text)?;
            }
            (Some(directive), None) => self.remove_line(control, &mut patches, directive)?,
            (None, Some(value)) if index.is_none() => {
                let text = setting.format(value)?;
                self.insert(control, &mut patches, setting, scope, &[text])?;
            }
            _ => bail!("That entry no longer exists"),
        }
        self.commit_with(control, &patches, strict(setting))
    }

    /// Applies several list edits as one change. Rows refer to the lines
    /// before the change; added lines go at the end of the scope in order.
    pub(crate) fn edit(
        &mut self,
        control: &Control,
        scope: &Scope,
        edits: &[Edit<'_>],
    ) -> Result<()> {
        let mut patches = Patches::new();
        let mut added = Vec::new();
        for edit in edits {
            let (setting, row) = match edit {
                Edit::Add(setting, value) => {
                    added.push(setting.line(&setting.format(value)?));
                    continue;
                }
                Edit::Set(setting, row, _) | Edit::Remove(setting, row) => (setting, *row),
            };
            let directive = self
                .scope(scope)
                .into_iter()
                .filter(|directive| setting.matches(directive))
                .nth(row)
                .context("That entry no longer exists")?;
            if let Edit::Set(_, _, value) = edit {
                let text = setting.format(value)?;
                self.replace(control, &mut patches, setting, directive, &text)?;
            } else {
                self.remove_line(control, &mut patches, directive)?;
            }
        }
        if !added.is_empty() {
            self.insert_lines(control, &mut patches, scope, &added)?;
        }
        let strict = edits.iter().any(|edit| match edit {
            Edit::Add(setting, _) | Edit::Set(setting, ..) | Edit::Remove(setting, _) => {
                strict(setting)
            }
        });
        self.commit_with(control, &patches, strict)
    }

    /// Swaps a list line with the one before (`up`) or after it.
    pub(crate) fn move_line(
        &mut self,
        control: &Control,
        setting: &Setting,
        scope: &Scope,
        row: usize,
        up: bool,
    ) -> Result<usize> {
        let lines = self.lines(setting, scope);
        let other = if up {
            row.checked_sub(1)
        } else {
            Some(row + 1)
        }
        .filter(|&other| other < lines.len() && row < lines.len())
        .context("That entry cannot move further")?;
        self.edit(
            control,
            scope,
            &[
                Edit::Set(setting, row, lines[other].clone()),
                Edit::Set(setting, other, lines[row].clone()),
            ],
        )?;
        Ok(other)
    }

    pub(crate) fn remove_line(
        &self,
        control: &Control,
        patches: &mut Patches,
        directive: &Directive,
    ) -> Result<()> {
        let location = &directive.keyword.location;
        let bytes = self.bytes(control, &location.file)?;
        let span = source::line(bytes, location.line).context("Cannot locate the setting")?;
        patches
            .entry(location.file.clone())
            .or_default()
            .push(Patch {
                span,
                text: Vec::new(),
            });
        Ok(())
    }

    fn replace(
        &self,
        control: &Control,
        patches: &mut Patches,
        setting: &Setting,
        directive: &Directive,
        text: &str,
    ) -> Result<()> {
        let file = &directive.keyword.location.file;
        let bytes = self.bytes(control, file)?;
        let tokens: Vec<_> = std::iter::once(&directive.keyword)
            .chain(&directive.arguments)
            .collect();
        let end =
            source::token(bytes, tokens[tokens.len() - 1]).context("Cannot locate the setting")?;
        let mut replacement = Vec::new();
        let start = match setting.prefix() {
            0 => {
                source::token(bytes, tokens[0])
                    .context("Cannot locate the setting")?
                    .start
            }
            words => {
                if !text.is_empty() {
                    replacement.push(b' ');
                }
                source::token(bytes, tokens[words - 1])
                    .context("Cannot locate the setting")?
                    .end
            }
        };
        replacement.extend(source::encode(bytes, text)?);
        patches.entry(file.clone()).or_default().push(Patch {
            span: start..end.end,
            text: replacement,
        });
        Ok(())
    }

    fn insert(
        &self,
        control: &Control,
        patches: &mut Patches,
        setting: &Setting,
        scope: &Scope,
        texts: &[String],
    ) -> Result<()> {
        let lines: Vec<_> = texts.iter().map(|text| setting.line(text)).collect();
        self.insert_lines(control, patches, scope, &lines)
    }

    /// Adds whole lines at the end of a scope, creating its section if needed.
    fn insert_lines(
        &self,
        control: &Control,
        patches: &mut Patches,
        scope: &Scope,
        lines: &[String],
    ) -> Result<()> {
        let (file, at, block) = if let Some(section) = self.targets(scope).pop() {
            let bytes = self.bytes(control, &section.end.file)?;
            let indent = section.directives.last().map_or_else(
                || {
                    let mut indent = source::indent(bytes, section.header.keyword.location.line);
                    indent.extend_from_slice(b"    ");
                    indent
                },
                |last| source::indent(bytes, last.keyword.location.line),
            );
            let at = source::line(bytes, section.end.line)
                .context("Cannot locate the section end")?
                .start;
            let mut block = Vec::new();
            for line in lines {
                block.extend_from_slice(&indent);
                block.extend(source::encode(bytes, line)?);
                block.extend_from_slice(source::newline(bytes));
            }
            (section.end.file.clone(), at, block)
        } else {
            let (name, file) = match scope {
                Scope::System => ("System", self.config.entry.clone()),
                Scope::Section(kind) => (section_name(*kind)?, self.home(*kind)),
                Scope::Block(..) => bail!("That entry no longer exists"),
            };
            let bytes = self.bytes(control, &file)?;
            let mut text = vec![format!("{name} Section")];
            text.extend(lines.iter().map(|line| format!("    {line}")));
            text.push(format!("End {name} Section"));
            let block = append(bytes, &text)?;
            (file, bytes.len(), block)
        };
        patches.entry(file).or_default().push(Patch {
            span: at..at,
            text: block,
        });
        Ok(())
    }

    /// The loaded file that conventionally holds sections of a kind, such as
    /// `protocol.ctl`, or the entry file.
    pub(crate) fn home(&self, kind: SectionKind) -> PathBuf {
        let name = match kind {
            SectionKind::Access => "access.ctl",
            SectionKind::MsgArea => "msgarea.ctl",
            SectionKind::FileArea => "filearea.ctl",
            SectionKind::Protocol => "protocol.ctl",
            SectionKind::Reader => "reader.ctl",
            SectionKind::Menu => "menus.ctl",
            SectionKind::Language => "language.ctl",
            SectionKind::Colors => "colors.ctl",
            _ => "",
        };
        self.config
            .files
            .iter()
            .find(|file| {
                file.file_name()
                    .is_some_and(|file| file.eq_ignore_ascii_case(name))
            })
            .unwrap_or(&self.config.entry)
            .clone()
    }

    /// Applies patches, then keeps them only if the configuration still
    /// loads and has no new errors.
    pub(crate) fn commit(&mut self, control: &Control, patches: &Patches) -> Result<()> {
        self.commit_with(control, patches, false)
    }

    /// Like [`Self::commit`]; `strict` also refuses new warnings, for lines
    /// such as menu options that the parser drops with only a warning.
    fn commit_with(&mut self, control: &Control, patches: &Patches, strict: bool) -> Result<()> {
        let mut staged = self.staged.clone();
        for (file, patches) in patches {
            let bytes = self.bytes(control, file)?;
            let updated = source::apply(bytes, patches);
            if control.bytes(file) == Some(updated.as_slice()) {
                staged.remove(file);
            } else {
                staged.insert(file.clone(), updated);
            }
        }
        let (config, diagnostics) = control
            .load_candidates(&staged)
            .map_err(|_| anyhow::anyhow!("That change would leave the configuration unreadable"))?;
        let mut check = ConfigCheck::from_config(&config, diagnostics);
        References::inspect(&config).report(&self.baseline, &mut check);
        let known: BTreeSet<_> = errors(&self.check)
            .map(|error| (&error.location.file, &error.message))
            .collect();
        if errors(&check).count() > errors(&self.check).count() {
            let message = errors(&check)
                .find(|error| !known.contains(&(&error.location.file, &error.message)))
                .or_else(|| errors(&check).next())
                .map(|error| {
                    format!(
                        "{} ({}:{})",
                        error.message,
                        crate::ctl::display_name(&error.location.file),
                        error.location.line
                    )
                });
            bail!(
                "Not changed: {}",
                message.unwrap_or_else(|| "the configuration would not be valid".into())
            );
        }
        if strict && warnings(&check).count() > warnings(&self.check).count() {
            let known: BTreeSet<_> = warnings(&self.check)
                .map(|warning| &warning.message)
                .collect();
            let message = warnings(&check)
                .find(|warning| !known.contains(&warning.message))
                .map_or("the line would be ignored", |warning| &warning.message);
            bail!("Not changed: {message}");
        }
        self.staged = staged;
        self.config = config;
        self.check = check;
        Ok(())
    }
}

fn errors(check: &ConfigCheck) -> impl Iterator<Item = &imp_config::Diagnostic> {
    check
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
}

fn warnings(check: &ConfigCheck) -> impl Iterator<Item = &imp_config::Diagnostic> {
    check
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Warning)
}

fn strict(setting: &Setting) -> bool {
    matches!(setting.kind, Kind::Options(_))
}

fn section_name(kind: SectionKind) -> Result<&'static str> {
    Ok(match kind {
        SectionKind::System => "System",
        SectionKind::Session => "Session",
        SectionKind::Matrix => "Matrix",
        SectionKind::Reader => "Reader",
        SectionKind::Equipment => "Equipment",
        SectionKind::Language => "Language",
        SectionKind::Colors => "Colors",
        _ => bail!("That entry no longer exists"),
    })
}

/// Encodes whole lines for appending at the end of a file, starting a new
/// line first when the file does not end with one.
pub(crate) fn append(bytes: &[u8], lines: &[String]) -> Result<Vec<u8>> {
    let nl = source::newline(bytes);
    let mut block = Vec::new();
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        block.extend_from_slice(nl);
    }
    for line in lines {
        block.extend(source::encode(bytes, line)?);
        block.extend_from_slice(nl);
    }
    Ok(block)
}
