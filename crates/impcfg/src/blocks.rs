//! Named blocks (access classes, areas, protocols, menus) and the ordered
//! area lists with their divisions.

use std::ops::Range;
use std::path::PathBuf;

use anyhow::{Context as _, Result, bail, ensure};
use imp_config::{ConfigItem, Directive, Section, SectionKind, Token};

use crate::ctl::Control;
use crate::model::{Draft, Patches};
use crate::source::{self, Patch};

/// One row of an area list: an area, or a division's begin or end marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) what: What,
    pub(crate) depth: usize,
    /// The qualified area or division name.
    pub(crate) name: String,
    pub(crate) description: String,
    file: PathBuf,
    /// First and last physical line.
    lines: (usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    /// The n-th area section of the list's kind.
    Area(usize),
    Begin,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Add {
    Area,
    Copy,
    Division,
}

/// The positional values of a division's begin line.
pub(crate) const DIVISION_FIELDS: [&str; 4] = ["Name", "Access", "Display file", "Description"];

fn divisions(kind: SectionKind) -> (&'static str, &'static str) {
    if kind == SectionKind::FileArea {
        ("FileDivisionBegin", "FileDivisionEnd")
    } else {
        ("MsgDivisionBegin", "MsgDivisionEnd")
    }
}

fn joined(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn parent(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(parent, _)| parent)
}

fn qualify(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

fn check_name(kind: SectionKind, name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.contains(['"', ';']) && !name.chars().any(char::is_control),
        "Enter a name without quotes or semicolons"
    );
    match kind {
        SectionKind::Access => ensure!(
            name.starts_with(|ch: char| ch.is_ascii_alphabetic())
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'),
            "Class names start with a letter and use only letters, digits, or underscores"
        ),
        SectionKind::MsgArea | SectionKind::FileArea => ensure!(
            !name.contains('.') && !name.contains(char::is_whitespace),
            "Area and division names cannot contain periods or spaces"
        ),
        SectionKind::Protocol => {}
        _ => ensure!(
            !name.contains(char::is_whitespace),
            "Names cannot contain spaces"
        ),
    }
    Ok(())
}

impl Draft {
    /// The names of every section of a named kind, in file order.
    pub(crate) fn blocks(&self, kind: SectionKind) -> Vec<String> {
        self.sections(kind)
            .map(|section| joined(&section.header.arguments))
            .collect()
    }

    fn block(&self, kind: SectionKind, index: usize) -> Result<&Section> {
        self.sections(kind)
            .nth(index)
            .context("That entry no longer exists")
    }

    /// Adds a block after `from` (or at the end), as a copy of `from` when
    /// `copy` is set; returns the new block's index.
    pub(crate) fn add_block(
        &mut self,
        control: &Control,
        kind: SectionKind,
        name: &str,
        from: Option<usize>,
        copy: bool,
    ) -> Result<usize> {
        let name = name.trim();
        check_name(kind, name)?;
        ensure!(
            !self
                .blocks(kind)
                .iter()
                .any(|block| block.eq_ignore_ascii_case(name)),
            "{name} already exists"
        );
        let count = self.sections(kind).count();
        let anchor = match from {
            Some(index) => Some(self.block(kind, index)?),
            None => self.sections(kind).last(),
        };
        let (file, at) = self.position(
            control,
            kind,
            anchor.map(|section| (&section.end.file, section.end.line)),
        )?;
        let text = self.block_text(control, kind, name, anchor, copy && anchor.is_some())?;
        self.insert_text(control, file, at, text)?;
        Ok(from.map_or(count, |index| index + 1))
    }

    /// The end of a line, or with `None` the end of the kind's home file.
    fn position(
        &self,
        control: &Control,
        kind: SectionKind,
        after: Option<(&PathBuf, usize)>,
    ) -> Result<(PathBuf, usize)> {
        if let Some((file, line)) = after {
            let bytes = self.bytes(control, file)?;
            let end = source::line(bytes, line).context("Cannot locate the entry")?;
            Ok((file.clone(), end.end))
        } else {
            let file = self.home(kind);
            let at = self.bytes(control, &file)?.len();
            Ok((file, at))
        }
    }

    pub(crate) fn delete_block(
        &mut self,
        control: &Control,
        kind: SectionKind,
        index: usize,
    ) -> Result<()> {
        let section = self.block(kind, index)?;
        let mut patches = Patches::new();
        self.remove_lines(
            control,
            &mut patches,
            &section.end.file,
            section.header.keyword.location.line,
            section.end.line,
        )?;
        self.commit(control, &patches)
    }

    pub(crate) fn rename_block(
        &mut self,
        control: &Control,
        kind: SectionKind,
        index: usize,
        name: &str,
    ) -> Result<()> {
        let name = name.trim();
        check_name(kind, name)?;
        let section = self.block(kind, index)?;
        let taken = if matches!(kind, SectionKind::MsgArea | SectionKind::FileArea) {
            let entries = self.entries(kind);
            let own = entries
                .iter()
                .find(|entry| entry.what == What::Area(index))
                .context("That entry no longer exists")?;
            self.taken(kind, &qualify(parent(&own.name), name), Some(own))
        } else {
            self.blocks(kind)
                .iter()
                .enumerate()
                .any(|(other, block)| other != index && block.eq_ignore_ascii_case(name))
        };
        ensure!(!taken, "{name} already exists");
        let mut patches = Patches::new();
        self.replace_tokens(control, &mut patches, &section.header.arguments, name)?;
        self.commit(control, &patches)
    }

    /// The rows of a message or file area list, divisions included.
    pub(crate) fn entries(&self, kind: SectionKind) -> Vec<Entry> {
        let (begin, end) = divisions(kind);
        let mut rows = Vec::new();
        let mut open: Vec<String> = Vec::new();
        let mut ordinal = 0;
        for item in &self.config.items {
            match item {
                ConfigItem::Section(section) if section.kind == kind => {
                    let description = section
                        .directives
                        .iter()
                        .rfind(|directive| {
                            directive.keyword.is_keyword("desc")
                                || directive.keyword.is_keyword("description")
                        })
                        .map_or_default(|directive| joined(&directive.arguments));
                    rows.push(Entry {
                        what: What::Area(ordinal),
                        depth: open.len(),
                        name: qualify(
                            open.last().map_or("", String::as_str),
                            &joined(&section.header.arguments),
                        ),
                        description,
                        file: section.end.file.clone(),
                        lines: (section.header.keyword.location.line, section.end.line),
                    });
                    ordinal += 1;
                }
                ConfigItem::Directive(directive) if directive.keyword.is_keyword(begin) => {
                    let location = &directive.keyword.location;
                    let name = qualify(
                        open.last().map_or("", String::as_str),
                        directive.arguments.first().map_or("", |name| &name.text),
                    );
                    rows.push(Entry {
                        what: What::Begin,
                        depth: open.len(),
                        name: name.clone(),
                        description: joined(directive.arguments.get(3..).unwrap_or_default()),
                        file: location.file.clone(),
                        lines: (location.line, location.line),
                    });
                    open.push(name);
                }
                ConfigItem::Directive(directive) if directive.keyword.is_keyword(end) => {
                    let location = &directive.keyword.location;
                    let name = open.pop().unwrap_or_default();
                    rows.push(Entry {
                        what: What::End,
                        depth: open.len(),
                        name,
                        description: String::new(),
                        file: location.file.clone(),
                        lines: (location.line, location.line),
                    });
                }
                _ => {}
            }
        }
        rows
    }

    fn taken(&self, kind: SectionKind, qualified: &str, except: Option<&Entry>) -> bool {
        self.entries(kind).iter().any(|entry| {
            entry.what != What::End
                && except != Some(entry)
                && entry.name.eq_ignore_ascii_case(qualified)
        })
    }

    fn entry(&self, kind: SectionKind, row: usize) -> Result<Entry> {
        self.entries(kind)
            .into_iter()
            .nth(row)
            .context("That entry no longer exists")
    }

    fn division_line(&self, entry: &Entry) -> Option<&Directive> {
        self.config.items.iter().find_map(|item| match item {
            ConfigItem::Directive(directive)
                if directive.keyword.location.file == entry.file
                    && directive.keyword.location.line == entry.lines.0 =>
            {
                Some(directive)
            }
            _ => None,
        })
    }

    /// The name, access, display file, and description of a division.
    pub(crate) fn division(&self, kind: SectionKind, row: usize) -> Option<[String; 4]> {
        let entry = self.entry(kind, row).ok()?;
        let directive = self
            .division_line(&entry)
            .filter(|_| entry.what == What::Begin)?;
        let arg = |index: usize| {
            directive
                .arguments
                .get(index)
                .map_or_default(|token| token.text.clone())
        };
        Some([
            arg(0),
            arg(1),
            arg(2),
            joined(directive.arguments.get(3..).unwrap_or_default()),
        ])
    }

    pub(crate) fn set_division(
        &mut self,
        control: &Control,
        kind: SectionKind,
        row: usize,
        field: usize,
        value: &str,
    ) -> Result<()> {
        let entry = self.entry(kind, row)?;
        let mut fields = self
            .division(kind, row)
            .context("That division no longer exists")?;
        let value = value.trim();
        ensure!(!value.is_empty(), "A value is required");
        if field == 0 {
            check_name(kind, value)?;
            ensure!(
                !self.taken(kind, &qualify(parent(&entry.name), value), Some(&entry)),
                "{value} already exists"
            );
        }
        value.clone_into(&mut fields[field]);
        let text = fields
            .iter()
            .map(|field| source::argument(field))
            .collect::<Result<Vec<_>>>()?
            .join(" ");
        let directive = self
            .division_line(&entry)
            .context("That division no longer exists")?;
        let mut patches = Patches::new();
        self.replace_tokens(control, &mut patches, &directive.arguments, &text)?;
        self.commit(control, &patches)
    }

    /// Swaps a row with its neighbour; returns the row's new index.
    pub(crate) fn move_entry(
        &mut self,
        control: &Control,
        kind: SectionKind,
        row: usize,
        up: bool,
    ) -> Result<usize> {
        let entries = self.entries(kind);
        let other = if up {
            row.checked_sub(1)
        } else {
            Some(row + 1).filter(|&next| next < entries.len())
        }
        .context("It cannot move further")?;
        let (a, b) = (&entries[row.min(other)], &entries[row.max(other)]);
        ensure!(
            a.file == b.file,
            "Entries in different control files cannot be swapped"
        );
        let bytes = self.bytes(control, &a.file)?;
        let span = |entry: &Entry| -> Result<Range<usize>> {
            let first = source::line(bytes, entry.lines.0);
            let last = source::line(bytes, entry.lines.1);
            Ok(first.context("Cannot locate the entry")?.start
                ..last.context("Cannot locate the entry")?.end)
        };
        let (first, second) = (span(a)?, span(b)?);
        let nl = source::newline(bytes);
        let chunk = |range: &Range<usize>| {
            let mut text = bytes[range.clone()].to_vec();
            if !text.ends_with(b"\n") {
                text.extend_from_slice(nl);
            }
            text
        };
        let mut patches = Patches::new();
        patches.entry(a.file.clone()).or_default().extend([
            Patch {
                span: first.clone(),
                text: chunk(&second),
            },
            Patch {
                span: second.clone(),
                text: chunk(&first),
            },
        ]);
        self.commit(control, &patches)?;
        Ok(other)
    }

    /// Removes an area, or a division's begin and end lines (its areas stay).
    pub(crate) fn delete_entry(
        &mut self,
        control: &Control,
        kind: SectionKind,
        row: usize,
    ) -> Result<()> {
        let entries = self.entries(kind);
        let entry = entries.get(row).context("That entry no longer exists")?;
        let mut patches = Patches::new();
        if let What::Area(_) = entry.what {
            self.remove_lines(
                control,
                &mut patches,
                &entry.file,
                entry.lines.0,
                entry.lines.1,
            )?;
        } else {
            let pair = if entry.what == What::Begin {
                entries[row + 1..]
                    .iter()
                    .find(|other| other.what == What::End && other.depth == entry.depth)
            } else {
                entries[..row]
                    .iter()
                    .rev()
                    .find(|other| other.what == What::Begin && other.depth == entry.depth)
            }
            .context("The division has no matching end")?;
            for line in [entry, pair] {
                self.remove_lines(
                    control,
                    &mut patches,
                    &line.file,
                    line.lines.0,
                    line.lines.0,
                )?;
            }
        }
        self.commit(control, &patches)
    }

    /// Adds an area or division after `row` (inside a division when `row`
    /// is its begin marker); returns the new row.
    pub(crate) fn add_entry(
        &mut self,
        control: &Control,
        kind: SectionKind,
        row: Option<usize>,
        name: &str,
        how: Add,
    ) -> Result<usize> {
        let name = name.trim();
        check_name(kind, name)?;
        let entries = self.entries(kind);
        let entry = row.and_then(|row| entries.get(row));
        let prefix = match entry {
            Some(entry) if entry.what == What::Begin => entry.name.as_str(),
            Some(entry) => parent(&entry.name),
            None => "",
        };
        let qualified = qualify(prefix, name);
        ensure!(
            !self.taken(kind, &qualified, None),
            "{qualified} already exists"
        );
        let area = |entry: &Entry| match entry.what {
            What::Area(index) => self.sections(kind).nth(index),
            _ => None,
        };
        let anchor = entry
            .and_then(area)
            .or_else(|| {
                entries[row.unwrap_or(0).min(entries.len())..]
                    .iter()
                    .find_map(area)
            })
            .or_else(|| self.sections(kind).next());
        let (file, at) = self.position(
            control,
            kind,
            entry.map(|entry| (&entry.file, entry.lines.1)),
        )?;
        let text = if how == Add::Division {
            let (begin, end) = divisions(kind);
            let access = self.access_of(anchor)?;
            let bytes = self.bytes(control, &file)?;
            encode_lines(
                bytes,
                &[
                    format!(
                        "{begin} {name} {} {} {}",
                        source::argument(&access)?,
                        source::argument(&format!("Misc\\{name}"))?,
                        source::argument(name)?
                    ),
                    end.to_owned(),
                ],
            )?
        } else {
            ensure!(
                how != Add::Copy || entry.and_then(area).is_some(),
                "Highlight an area to copy"
            );
            self.block_text(control, kind, name, anchor, how == Add::Copy)?
        };
        self.insert_text(control, file, at, text)?;
        let want = |entry: &Entry| match how {
            Add::Division => entry.what == What::Begin,
            _ => matches!(entry.what, What::Area(_)),
        };
        Ok(self
            .entries(kind)
            .iter()
            .position(|entry| want(entry) && entry.name.eq_ignore_ascii_case(&qualified))
            .unwrap_or(0))
    }

    fn access_of(&self, anchor: Option<&Section>) -> Result<String> {
        anchor
            .and_then(|section| {
                section
                    .directives
                    .iter()
                    .rfind(|directive| directive.keyword.is_keyword("acs"))
            })
            .map(|directive| joined(&directive.arguments))
            .or_else(|| self.blocks(SectionKind::Access).into_iter().next())
            .context("Add an access class first")
    }

    /// A new block: a copy of `anchor`, or a template using its settings.
    fn block_text(
        &self,
        control: &Control,
        kind: SectionKind,
        name: &str,
        anchor: Option<&Section>,
        copy: bool,
    ) -> Result<Vec<u8>> {
        let (file, at) = anchor.map_or_else(
            || (self.home(kind), None),
            |section| (section.end.file.clone(), Some(section)),
        );
        let bytes = self.bytes(control, &file)?;
        if let (true, Some(section)) = (copy, at) {
            return copy_text(bytes, section, name);
        }
        let indent = anchor
            .and_then(|section| section.directives.first())
            .map_or_else(
                || "    ".to_owned(),
                |first| {
                    String::from_utf8_lossy(&source::indent(bytes, first.keyword.location.line))
                        .into_owned()
                },
            );
        let value = |keyword: &str| {
            anchor
                .and_then(|section| {
                    section
                        .directives
                        .iter()
                        .rfind(|directive| directive.keyword.is_keyword(keyword))
                })
                .map(|directive| joined(&directive.arguments))
        };
        let word = name.split_whitespace().next().unwrap_or(name);
        let quoted = source::argument(name)?;
        let (header, body): (&str, Vec<String>) = match kind {
            SectionKind::Access => ("Access", vec!["Level 10".into()]),
            SectionKind::MsgArea => (
                "MsgArea",
                vec![
                    format!("Desc {quoted}"),
                    format!("ACS {}", source::argument(&self.access_of(anchor)?)?),
                    "Style Squish Local Pub".into(),
                    format!(
                        "Path {}",
                        source::argument(&sibling(value("path").as_deref(), "Msg", name))?
                    ),
                ],
            ),
            SectionKind::FileArea => (
                "FileArea",
                vec![
                    format!("Desc {quoted}"),
                    format!("ACS {}", source::argument(&self.access_of(anchor)?)?),
                    format!(
                        "Download {}",
                        source::argument(&value("download").unwrap_or_else(|| ".".into()))?
                    ),
                ],
            ),
            SectionKind::Protocol => (
                "Protocol",
                vec![
                    "Type Batch".into(),
                    format!("LogFile {}", source::argument(&format!("{word}%K.Log"))?),
                    format!("DownloadCmd {} send %P %F", source::argument(word)?),
                    format!("UploadCmd {} receive %P %v", source::argument(word)?),
                ],
            ),
            SectionKind::Menu => ("Menu", vec!["Title %t".into()]),
            _ => bail!("That entry cannot be added here"),
        };
        let mut lines = vec![format!("{header} {name}")];
        lines.extend(body.into_iter().map(|line| format!("{indent}{line}")));
        lines.push(format!("End {header}"));
        encode_lines(bytes, &lines)
    }

    fn insert_text(
        &mut self,
        control: &Control,
        file: PathBuf,
        at: usize,
        mut text: Vec<u8>,
    ) -> Result<()> {
        let bytes = self.bytes(control, &file)?;
        if at > 0 && bytes[at - 1] != b'\n' {
            let mut lead = source::newline(bytes).to_vec();
            lead.append(&mut text);
            text = lead;
        }
        let mut patches = Patches::new();
        patches
            .entry(file)
            .or_default()
            .push(Patch { span: at..at, text });
        self.commit(control, &patches)
    }

    fn remove_lines(
        &self,
        control: &Control,
        patches: &mut Patches,
        file: &std::path::Path,
        first: usize,
        last: usize,
    ) -> Result<()> {
        let bytes = self.bytes(control, file)?;
        let start = source::line(bytes, first).context("Cannot locate the entry")?;
        let end = source::line(bytes, last).context("Cannot locate the entry")?;
        patches.entry(file.to_owned()).or_default().push(Patch {
            span: start.start..end.end,
            text: Vec::new(),
        });
        Ok(())
    }

    /// Replaces the source text of a run of tokens on one line.
    fn replace_tokens(
        &self,
        control: &Control,
        patches: &mut Patches,
        tokens: &[Token],
        text: &str,
    ) -> Result<()> {
        let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
            bail!("Cannot locate the name");
        };
        let file = &first.location.file;
        let bytes = self.bytes(control, file)?;
        let start = source::token(bytes, first).context("Cannot locate the name")?;
        let end = source::token(bytes, last).context("Cannot locate the name")?;
        patches.entry(file.clone()).or_default().push(Patch {
            span: start.start..end.end,
            text: source::encode(bytes, text)?,
        });
        Ok(())
    }
}

fn encode_lines(bytes: &[u8], lines: &[String]) -> Result<Vec<u8>> {
    let mut text = Vec::new();
    for line in lines {
        text.extend(source::encode(bytes, line)?);
        text.extend_from_slice(source::newline(bytes));
    }
    Ok(text)
}

/// `base` with its last path component replaced by `name`.
fn sibling(base: Option<&str>, fallback: &str, name: &str) -> String {
    let base = base.unwrap_or(fallback);
    match base.rfind(['\\', '/']) {
        Some(at) => format!("{}{name}", &base[..=at]),
        None if base == fallback => format!("{fallback}\\{name}"),
        None => name.to_owned(),
    }
}

/// A copy of a section under a new name. A message area copy gets its own
/// message-base path and no EchoMail tag, since neither may be shared.
fn copy_text(bytes: &[u8], section: &Section, name: &str) -> Result<Vec<u8>> {
    let header = &section.header;
    let line = |number| source::line(bytes, number).context("Cannot locate the block");
    let first = line(header.keyword.location.line)?;
    let (Some(old_first), Some(old_last)) = (header.arguments.first(), header.arguments.last())
    else {
        bail!("The block has no name");
    };
    let from = source::token(bytes, old_first).context("Cannot locate the name")?;
    let to = source::token(bytes, old_last).context("Cannot locate the name")?;
    let mut text = bytes[first.start..from.start].to_vec();
    text.extend(source::encode(bytes, name)?);
    text.extend_from_slice(&bytes[to.end..first.end]);
    let message = section.kind == SectionKind::MsgArea;
    for number in header.keyword.location.line + 1..=section.end.line {
        let range = line(number)?;
        let directive = section
            .directives
            .iter()
            .find(|directive| directive.keyword.location.line == number);
        match directive {
            Some(directive) if message && directive.keyword.is_keyword("tag") => {}
            Some(directive) if message && directive.keyword.is_keyword("path") => {
                let path = sibling(Some(&joined(&directive.arguments)), "Msg", name);
                text.extend(source::indent(bytes, number));
                text.extend(source::encode(
                    bytes,
                    &format!("{} {}", directive.keyword.text, source::argument(&path)?),
                )?);
                text.extend_from_slice(source::newline(bytes));
            }
            _ => text.extend_from_slice(&bytes[range]),
        }
    }
    if !text.ends_with(b"\n") {
        text.extend_from_slice(source::newline(bytes));
    }
    Ok(text)
}
