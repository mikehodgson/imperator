//! Door profiles: one `Door Profile` line per door, with optional
//! `Door Share` and `Door Fossil` lines that name it.

use anyhow::{Context as _, Result, bail, ensure};

use crate::ctl::Control;
use crate::model::{Draft, Edit, Kind, Scope, Setting};
use crate::source;

const fn lines(keyword: &'static str) -> Setting {
    Setting {
        label: "",
        keyword,
        kind: Kind::Lines,
        default: "",
        help: "",
    }
}

pub(crate) static PROFILE: Setting = lines("Door Profile");
pub(crate) static SHARE: Setting = lines("Door Share");
pub(crate) static FOSSIL: Setting = lines("Door Fossil");

pub(crate) const MODES: [&str; 4] = ["stdio", "socket", "telnet", "dosbox"];
pub(crate) const SHARED: [&str; 5] = ["realname", "location", "birthdate", "gender", "ip"];

/// The drop files a door mode can write; the first is the default.
pub(crate) fn drops(mode: &str) -> &'static [&'static str] {
    match mode.to_ascii_lowercase().as_str() {
        "dosbox" => &["door.sys", "dorinfo", "chain.txt"],
        "telnet" => &["none", "door32.sys", "doordrop.ini", "doordrop-utf8"],
        "socket" => &["none", "bbsdev.drp", "doordrop.ini", "doordrop-utf8"],
        _ => &[
            "none",
            "door.sys",
            "dorinfo",
            "chain.txt",
            "bbsdev.drp",
            "doordrop.ini",
            "doordrop-utf8",
        ],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Name,
    Mode,
    Drop,
    Program,
    Directory,
    Port,
    Guest,
    Fossil,
    Args,
    Share,
}

impl Field {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Mode => "Mode",
            Self::Drop => "Drop file",
            Self::Program => "Program",
            Self::Directory => "DOS directory",
            Self::Port => "COM port",
            Self::Guest => "DOS command",
            Self::Fossil => "FOSSIL driver",
            Self::Args => "Arguments",
            Self::Share => "Shared caller data",
        }
    }

    pub(crate) fn help(self) -> &'static str {
        match self {
            Self::Name => {
                "The profile name used by menus (Xtern_Run and similar) and Leaving or \
                 Returning hooks: letters, digits, - and _."
            }
            Self::Mode => {
                "stdio runs the program with the caller on standard input and output; socket \
                 hands it a connected socket; telnet relays a telnet connection; dosbox runs a \
                 DOS door in DOSBox-X on a virtual COM port."
            }
            Self::Drop => {
                "The drop file written for the door. Only the formats this mode supports \
                 are offered."
            }
            Self::Program => {
                "The program to run, relative to the system directory; for dosbox, the \
                 DOSBox-X executable."
            }
            Self::Directory => "The directory mounted as the DOS door's drive.",
            Self::Port => "The DOS COM port, 1 to 4.",
            Self::Guest => "The command run inside DOSBox-X, such as a batch file.",
            Self::Fossil => "A FOSSIL driver loaded before the door. Del removes it.",
            Self::Args => {
                "Arguments passed to the program. Quote one that contains spaces. Del \
                 removes them."
            }
            Self::Share => {
                "Caller details written to the drop file. Anything not chosen is left \
                 blank."
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Door {
    pub(crate) name: String,
    pub(crate) mode: String,
    pub(crate) drop: String,
    pub(crate) program: String,
    /// The `DOSBox` door directory, COM port, and guest command.
    pub(crate) dosbox: [String; 3],
    pub(crate) args: Vec<String>,
    pub(crate) share: Vec<String>,
    pub(crate) fossil: String,
    row: Option<usize>,
    share_rows: Vec<usize>,
    fossil_rows: Vec<usize>,
}

fn words(text: &str) -> Vec<String> {
    source::split(text)
        .unwrap_or_default()
        .into_iter()
        .map(|(word, _)| word)
        .collect()
}

/// The doors defined in a draft, in source order.
pub(crate) fn list(draft: &Draft) -> Vec<Door> {
    let mut doors: Vec<Door> = draft
        .lines(&PROFILE, &Scope::System)
        .iter()
        .enumerate()
        .map(|(row, line)| {
            let words = words(line);
            let word = |index: usize| words.get(index).cloned().unwrap_or_default();
            let dosbox = word(1).eq_ignore_ascii_case("dosbox");
            let skip = if dosbox { 7 } else { 4 };
            Door {
                name: word(0),
                mode: word(1).to_ascii_lowercase(),
                drop: word(2).to_ascii_lowercase(),
                program: word(3),
                dosbox: if dosbox {
                    [word(4), word(5), word(6)]
                } else {
                    Default::default()
                },
                args: words.iter().skip(skip).cloned().collect(),
                row: Some(row),
                ..Door::default()
            }
        })
        .collect();
    let named =
        |doors: &mut Vec<Door>, setting: &Setting, add: fn(&mut Door, usize, Vec<String>)| {
            for (row, line) in draft.lines(setting, &Scope::System).iter().enumerate() {
                let mut words = words(line);
                if words.is_empty() {
                    continue;
                }
                let name = words.remove(0);
                if let Some(door) = doors
                    .iter_mut()
                    .find(|door| door.name.eq_ignore_ascii_case(&name))
                {
                    add(door, row, words);
                }
            }
        };
    named(&mut doors, &SHARE, |door, row, words| {
        door.share_rows.push(row);
        for word in words {
            let word = word.to_ascii_lowercase();
            if !door.share.contains(&word) {
                door.share.push(word);
            }
        }
    });
    named(&mut doors, &FOSSIL, |door, row, words| {
        door.fossil_rows.push(row);
        door.fossil = words.join(" ");
    });
    doors
}

impl Door {
    pub(crate) fn new(name: &str, program: &str) -> Self {
        Self {
            name: name.trim().to_owned(),
            mode: "stdio".into(),
            drop: "none".into(),
            program: program.trim().to_owned(),
            ..Self::default()
        }
    }

    pub(crate) fn dosbox(&self) -> bool {
        self.mode == "dosbox"
    }

    /// The rows of the door's editor window.
    pub(crate) fn fields(&self) -> Vec<Field> {
        let mut fields = vec![Field::Name, Field::Mode, Field::Drop, Field::Program];
        if self.dosbox() {
            fields.extend([Field::Directory, Field::Port, Field::Guest, Field::Fossil]);
        }
        fields.extend([Field::Args, Field::Share]);
        fields
    }

    pub(crate) fn get(&self, field: Field) -> String {
        let quoted = |words: &[String]| {
            words
                .iter()
                .map(|word| source::argument(word).unwrap_or_else(|_| word.clone()))
                .collect::<Vec<_>>()
                .join(" ")
        };
        match field {
            Field::Name => self.name.clone(),
            Field::Mode => self.mode.clone(),
            Field::Drop => self.drop.clone(),
            Field::Program => self.program.clone(),
            Field::Directory => self.dosbox[0].clone(),
            Field::Port => self.dosbox[1].clone(),
            Field::Guest => self.dosbox[2].clone(),
            Field::Fossil => self.fossil.clone(),
            Field::Args => quoted(&self.args),
            Field::Share => self.share.join(" "),
        }
    }

    /// Changes one field; an empty value clears optional fields.
    pub(crate) fn set(&mut self, field: Field, value: &str) -> Result<()> {
        let value = value.trim();
        let required = || {
            ensure!(!value.is_empty(), "A value is required");
            Ok(value.to_owned())
        };
        match field {
            Field::Name => self.name = required()?,
            Field::Mode => {
                let mode = value.to_ascii_lowercase();
                ensure!(MODES.contains(&mode.as_str()), "Choose a door mode");
                if mode == "dosbox" && !self.dosbox() {
                    self.dosbox = [".".into(), "1".into(), "door.bat".into()];
                } else if mode != "dosbox" {
                    self.dosbox = Default::default();
                    self.fossil.clear();
                }
                self.mode = mode;
                if !drops(&self.mode).contains(&self.drop.as_str()) {
                    self.drop = drops(&self.mode)[0].into();
                }
            }
            Field::Drop => {
                let drop = value.to_ascii_lowercase();
                ensure!(
                    drops(&self.mode).contains(&drop.as_str()),
                    "A {} door cannot use {value}",
                    self.mode
                );
                self.drop = drop;
            }
            Field::Program => self.program = required()?,
            Field::Directory => self.dosbox[0] = required()?,
            Field::Port => {
                ensure!(
                    matches!(value, "1" | "2" | "3" | "4"),
                    "Enter a COM port from 1 to 4"
                );
                value.clone_into(&mut self.dosbox[1]);
            }
            Field::Guest => self.dosbox[2] = required()?,
            Field::Fossil => value.clone_into(&mut self.fossil),
            Field::Args => {
                self.args = source::split(value)?
                    .into_iter()
                    .map(|(word, _)| word)
                    .collect();
            }
            Field::Share => {
                self.share = value
                    .split_whitespace()
                    .map(str::to_ascii_lowercase)
                    .collect();
                if let Some(unknown) = self
                    .share
                    .iter()
                    .find(|field| !SHARED.contains(&field.as_str()))
                {
                    bail!("Unknown caller detail {unknown}");
                }
            }
        }
        Ok(())
    }

    fn profile(&self) -> Result<String> {
        let mut words = vec![
            self.name.clone(),
            self.mode.clone(),
            self.drop.clone(),
            self.program.clone(),
        ];
        if self.dosbox() {
            words.extend(self.dosbox.iter().cloned());
        }
        words.extend(self.args.iter().cloned());
        Ok(words
            .iter()
            .map(|word| source::argument(word))
            .collect::<Result<Vec<_>>>()?
            .join(" "))
    }

    /// Writes this door, replacing `old` (the same door before editing), and
    /// renames or rewrites its Share and Fossil lines to match.
    pub(crate) fn save(
        &self,
        draft: &mut Draft,
        control: &Control,
        old: Option<&Self>,
    ) -> Result<()> {
        let profile = self.profile()?;
        let mut edits = Vec::new();
        match old.and_then(|old| old.row) {
            Some(row) => edits.push(Edit::Set(&PROFILE, row, profile)),
            None => edits.push(Edit::Add(&PROFILE, profile)),
        }
        let renamed = old.is_some_and(|old| old.name != self.name);
        let name = source::argument(&self.name)?;
        if renamed || old.is_none_or(|old| old.share != self.share) {
            if let Some(old) = old {
                edits.extend(old.share_rows.iter().map(|&row| Edit::Remove(&SHARE, row)));
            }
            if !self.share.is_empty() {
                edits.push(Edit::Add(
                    &SHARE,
                    format!("{name} {}", self.share.join(" ")),
                ));
            }
        }
        if renamed || old.is_none_or(|old| old.fossil != self.fossil) {
            if let Some(old) = old {
                edits.extend(
                    old.fossil_rows
                        .iter()
                        .map(|&row| Edit::Remove(&FOSSIL, row)),
                );
            }
            if self.dosbox() && !self.fossil.is_empty() {
                let fossil = source::argument(&self.fossil)?;
                edits.push(Edit::Add(&FOSSIL, format!("{name} {fossil}")));
            }
        }
        draft.edit(control, &Scope::System, &edits)
    }

    pub(crate) fn delete(&self, draft: &mut Draft, control: &Control) -> Result<()> {
        let row = self.row.context("That door no longer exists")?;
        let mut edits = vec![Edit::Remove(&PROFILE, row)];
        edits.extend(self.share_rows.iter().map(|&row| Edit::Remove(&SHARE, row)));
        edits.extend(
            self.fossil_rows
                .iter()
                .map(|&row| Edit::Remove(&FOSSIL, row)),
        );
        draft.edit(control, &Scope::System, &edits)
    }
}
