//! Caller-facing menu presentation and input.

use max_config::{
    AreaTypes, DisplayLevels, MenuDefinition, MenuHotkey, MenuOption, OptionModifier,
};
use max_core::access::{AccessContext, AccessEvaluator};
use max_term::{Attribute, Key, TerminalEncoder, VideoMode};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
enum Help {
    Novice,
    Regular,
    Expert,
}

impl From<u8> for Help {
    fn from(value: u8) -> Self {
        match value {
            2 => Self::Expert,
            4 => Self::Regular,
            _ => Self::Novice,
        }
    }
}

#[derive(Default)]
struct Stacked(VecDeque<Key>);

impl Stacked {
    fn append_line(&mut self, line: &str) {
        if line.is_empty() {
            self.0.push_back(Key::Enter);
        } else {
            self.0
                .extend(line.chars().filter(|ch| !ch.is_whitespace()).map(Key::Char));
        }
    }

    fn next(&mut self) -> Option<Key> {
        self.0.pop_front()
    }
}

struct Caller<'a> {
    access: &'a AccessEvaluator,
    context: &'a AccessContext,
    area: AreaTypes,
    local: bool,
    rip: bool,
}

impl Caller<'_> {
    fn allows(&self, option: &MenuOption) -> bool {
        let flags = option.modifiers;
        if !option.area_types.contains(self.area)
            || flags.contains(if self.local {
                OptionModifier::UserRemote
            } else {
                OptionModifier::UserLocal
            })
            || flags.contains(if self.rip {
                OptionModifier::NoRip
            } else {
                OptionModifier::Rip
            })
        {
            return false;
        }
        match self.access.evaluate(&option.access, self.context) {
            Ok(allowed) => allowed,
            Err(error) => {
                tracing::warn!(%error, command = %option.keyword, "invalid menu option access");
                false
            }
        }
    }
}

fn applies(levels: &DisplayLevels, help: Help, rip: bool) -> bool {
    (rip && levels.rip)
        || match help {
            Help::Novice => levels.novice,
            Help::Regular => levels.regular,
            Help::Expert => levels.expert,
        }
}

fn hotkey(key: Key) -> Option<MenuHotkey> {
    let scan = match key {
        Key::Char(ch) => return Some(MenuHotkey::Char(ch.to_ascii_uppercase())),
        Key::Enter => return Some(MenuHotkey::Char('|')),
        Key::Home => 71,
        Key::Up => 72,
        Key::PageUp => 73,
        Key::Left => 75,
        Key::Right => 77,
        Key::End => 79,
        Key::Down => 80,
        Key::PageDown => 81,
        Key::Insert => 82,
        Key::Delete => 83,
        Key::Function(n @ 1..=10) => 58 + n,
        Key::Function(n @ 11..=12) => 122 + n,
        _ => return None,
    };
    Some(MenuHotkey::Scan(scan))
}

fn matches_key(option: &MenuOption, key: Key) -> bool {
    match (option.hotkey(), hotkey(key)) {
        (Some(MenuHotkey::Char(a)), Some(MenuHotkey::Char(b))) => a.eq_ignore_ascii_case(&b),
        (Some(MenuHotkey::Scan(a)), Some(MenuHotkey::Scan(b))) => a == b,
        _ => false,
    }
}

fn generated(
    menu: &MenuDefinition,
    title: &str,
    caller: &Caller<'_>,
    help: Help,
    columns: u16,
    mut encoder: TerminalEncoder,
) -> Result<Vec<u8>, max_term::TerminalError> {
    let mut output = encoder.set_attribute(Attribute::from_dos(11));
    output.extend(encoder.encode_text(title)?);
    output.push(b':');
    if !matches!(help, Help::Novice) {
        output.push(b' ');
    }
    output.extend(encoder.set_attribute(Attribute::default()));
    if matches!(help, Help::Expert) {
        return Ok(output);
    }
    let options = menu.options.iter().filter(|option| {
        !option.modifiers.contains(OptionModifier::NoDisplay)
            && matches!(option.hotkey(), Some(MenuHotkey::Char(_)))
            && caller.allows(option)
    });
    if matches!(help, Help::Regular) {
        let keys = options
            .filter_map(|option| option.description.chars().next())
            .collect::<Vec<_>>();
        output.extend(
            encoder.encode_text(
                &keys
                    .iter()
                    .map(char::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
            )?,
        );
        output.extend(b" > ");
        return Ok(output);
    }
    output.extend(b"\r\n");
    let width = menu.option_width.min(columns.max(1));
    let per_row = usize::from((columns.saturating_add(1) / width).max(1));
    let tty = encoder.mode() == VideoMode::Tty;
    let mut count = 0;
    for (index, option) in options.enumerate() {
        let mut chars = option.description.chars();
        if let Some(key) = chars.next() {
            output.extend(encoder.set_attribute(Attribute::from_dos(15)));
            output.extend(encoder.encode_text(&key.to_string())?);
        }
        output.extend(encoder.set_attribute(Attribute::default()));
        let suffix = if tty && width > 1 { ")" } else { "" };
        output.extend(suffix.as_bytes());
        let remaining = usize::from(width).saturating_sub(2 + suffix.len());
        let label: String = chars.take(remaining).collect();
        output.extend(encoder.encode_text(&label)?);
        count = index + 1;
        if count % per_row == 0 {
            output.extend(b"\r\n");
        } else {
            output.extend(std::iter::repeat_n(
                b' ',
                remaining - label.chars().count() + 1,
            ));
        }
    }
    if count % per_row != 0 {
        output.extend(b"\r\n");
    }
    Ok(output)
}

#[cfg(test)]
mod tests;
