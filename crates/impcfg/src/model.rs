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
    Flags(&'static [&'static str]),
    /// The name of an access class.
    Class,
    /// A repeatable directive with one value per line.
    Lines,
}

pub(crate) struct Setting {
    pub(crate) label: &'static str,
    /// Keyword words; `|` separates accepted spellings, the first is written.
    pub(crate) keyword: &'static str,
    pub(crate) kind: Kind,
    pub(crate) default: &'static str,
    pub(crate) help: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    System,
    Session,
    Class(String),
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

    fn value_of(&self, directive: &Directive) -> String {
        directive.arguments[self.words().len() - 1..]
            .iter()
            .map(|token| token.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Formats a typed value as control-file arguments.
    pub(crate) fn format(&self, value: &str) -> Result<String> {
        match self.kind {
            Kind::Toggle => Ok(String::new()),
            Kind::Words | Kind::Flags(_) | Kind::Lines => {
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

type Patches = BTreeMap<PathBuf, Vec<Patch>>;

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

    fn bytes<'a>(&'a self, control: &'a Control, path: &Path) -> Result<&'a [u8]> {
        self.staged
            .get(path)
            .map(Vec::as_slice)
            .or_else(|| control.bytes(path))
            .context("not a loaded control file")
    }

    fn scope(&self, scope: &Scope) -> Vec<&Directive> {
        let mut found = Vec::new();
        for item in &self.config.items {
            match (item, scope) {
                (ConfigItem::Directive(directive), Scope::System) => found.push(directive),
                (ConfigItem::Section(section), _) if in_scope(section, scope) => {
                    found.extend(&section.directives);
                }
                _ => {}
            }
        }
        found
    }

    fn container(&self, scope: &Scope) -> Option<&Section> {
        self.config.items.iter().rev().find_map(|item| match item {
            ConfigItem::Section(section) if in_scope(section, scope) => Some(section),
            _ => None,
        })
    }

    /// The effective value, or `None` when the default applies.
    pub(crate) fn value(&self, setting: &Setting, scope: &Scope) -> Option<String> {
        let mut matching = self
            .scope(scope)
            .into_iter()
            .filter(|directive| setting.matches(directive));
        match setting.kind {
            Kind::Toggle => matching.next().map(|_| "Yes".to_owned()),
            Kind::Flags(_) => {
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
        let keep = match value {
            Some(_) if setting.kind != Kind::Toggle || matching.is_empty() => matching.last(),
            Some(_) => return Ok(()),
            None => None,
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
                None => self.insert(control, &mut patches, setting, scope, &text)?,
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
                self.insert(control, &mut patches, setting, scope, &text)?;
            }
            _ => bail!("That entry no longer exists"),
        }
        self.commit(control, &patches)
    }

    pub(crate) fn classes(&self) -> Vec<String> {
        self.config
            .items
            .iter()
            .filter_map(|item| match item {
                ConfigItem::Section(section) if section.kind == SectionKind::Access => section
                    .header
                    .arguments
                    .first()
                    .map(|name| name.text.clone()),
                _ => None,
            })
            .collect()
    }

    fn class(&self, name: &str) -> Option<&Section> {
        self.config.items.iter().find_map(|item| match item {
            ConfigItem::Section(section) if in_scope(section, &Scope::Class(name.to_owned())) => {
                Some(section)
            }
            _ => None,
        })
    }

    /// Adds a class with v3 defaults, or a copy of `from` placed after it.
    pub(crate) fn add_class(
        &mut self,
        control: &Control,
        name: &str,
        from: Option<&str>,
    ) -> Result<()> {
        ensure!(
            name.chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic())
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'),
            "Class names start with a letter and use only letters, digits, or underscores"
        );
        ensure!(
            !self
                .classes()
                .iter()
                .any(|class| class.eq_ignore_ascii_case(name)),
            "A class named {name} already exists"
        );
        let mut patches = Patches::new();
        let anchor = match from {
            Some(from) => Some(self.class(from).context("That class no longer exists")?),
            None => self.config.items.iter().rev().find_map(|item| match item {
                ConfigItem::Section(section) if section.kind == SectionKind::Access => {
                    Some(section)
                }
                _ => None,
            }),
        };
        let file = anchor.map_or_else(
            || self.config.entry.clone(),
            |section| section.end.file.clone(),
        );
        let bytes = self.bytes(control, &file)?;
        let nl = source::newline(bytes);
        let at = match anchor {
            Some(section) => source::line(bytes, section.end.line).map(|line| line.end),
            None => Some(bytes.len()),
        }
        .context("Cannot locate the access class block")?;
        let mut text = Vec::new();
        if at > 0 && bytes[at - 1] != b'\n' {
            text.extend_from_slice(nl);
        }
        if let (Some(section), Some(_)) = (anchor, from) {
            let header = &section.header;
            let start = source::line(bytes, header.keyword.location.line)
                .context("Cannot locate the class")?
                .start;
            let old = header.arguments.first().context("Class has no name")?;
            let old = source::token(bytes, old).context("Cannot locate the class name")?;
            text.extend_from_slice(&bytes[start..old.start]);
            text.extend(source::encode(bytes, name)?);
            text.extend_from_slice(&bytes[old.end..at]);
            if !text.ends_with(b"\n") {
                text.extend_from_slice(nl);
            }
        } else {
            for line in [
                format!("Access {name}"),
                "    Level 10".into(),
                "End Access".into(),
            ] {
                text.extend(source::encode(bytes, &line)?);
                text.extend_from_slice(nl);
            }
        }
        patches
            .entry(file)
            .or_default()
            .push(Patch { span: at..at, text });
        self.commit(control, &patches)
    }

    pub(crate) fn delete_class(&mut self, control: &Control, name: &str) -> Result<()> {
        let section = self.class(name).context("That class no longer exists")?;
        let file = section.end.file.clone();
        let bytes = self.bytes(control, &file)?;
        let start = source::line(bytes, section.header.keyword.location.line);
        let end = source::line(bytes, section.end.line);
        let (Some(start), Some(end)) = (start, end) else {
            bail!("Cannot locate the access class block");
        };
        let mut patches = Patches::new();
        patches.entry(file).or_default().push(Patch {
            span: start.start..end.end,
            text: Vec::new(),
        });
        self.commit(control, &patches)
    }

    fn remove_line(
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
        let prefix = tokens[setting.words().len() - 1];
        let start = source::token(bytes, prefix).context("Cannot locate the setting")?;
        let end =
            source::token(bytes, tokens[tokens.len() - 1]).context("Cannot locate the setting")?;
        let mut replacement = Vec::new();
        if !text.is_empty() {
            replacement.push(b' ');
            replacement.extend(source::encode(bytes, text)?);
        }
        patches.entry(file.clone()).or_default().push(Patch {
            span: start.end..end.end,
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
        text: &str,
    ) -> Result<()> {
        let mut line = setting.written();
        if !text.is_empty() {
            line = format!("{line} {text}");
        }
        let (file, at, block) = if let Some(section) = self.container(scope) {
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
            let mut block = indent;
            block.extend(source::encode(bytes, &line)?);
            block.extend_from_slice(source::newline(bytes));
            (section.end.file.clone(), at, block)
        } else {
            let name = match scope {
                Scope::System => "System",
                Scope::Session => "Session",
                Scope::Class(_) => bail!("That class no longer exists"),
            };
            let file = self.config.entry.clone();
            let bytes = self.bytes(control, &file)?;
            let nl = source::newline(bytes);
            let mut block = Vec::new();
            if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                block.extend_from_slice(nl);
            }
            for text in [
                format!("{name} Section"),
                format!("    {line}"),
                format!("End {name} Section"),
            ] {
                block.extend(source::encode(bytes, &text)?);
                block.extend_from_slice(nl);
            }
            (file, bytes.len(), block)
        };
        patches.entry(file).or_default().push(Patch {
            span: at..at,
            text: block,
        });
        Ok(())
    }

    /// Applies patches, then keeps them only if the configuration still
    /// loads and has no new errors.
    fn commit(&mut self, control: &Control, patches: &Patches) -> Result<()> {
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

fn in_scope(section: &Section, scope: &Scope) -> bool {
    match scope {
        Scope::System => section.kind == SectionKind::System,
        Scope::Session => section.kind == SectionKind::Session,
        Scope::Class(name) => {
            section.kind == SectionKind::Access
                && section
                    .header
                    .arguments
                    .first()
                    .is_some_and(|token| token.text.eq_ignore_ascii_case(name))
        }
    }
}
