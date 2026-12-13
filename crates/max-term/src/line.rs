//! Line input with editing, echo control, word wrap, and hotkeys.
//!
//! [`LineEditor`] is a pure state machine: each [`Key`] updates the buffer and
//! appends the text needed to keep the caller's screen in step. [`read_line`]
//! drives it from a [`KeyReader`] and writes the echo to a [`Terminal`].

use tokio::io::{AsyncRead, AsyncWrite};

use crate::encoder::{Terminal, TerminalError};
use crate::input::{Key, KeyReader};

const BACKSPACE: char = '\x08';
const BELL: char = '\x07';

/// How typed characters are shown to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Echo {
    /// Show what is typed.
    #[default]
    Normal,
    /// Show this character instead (for passwords).
    Mask(char),
    /// Show nothing, not even the bell.
    Silent,
}

/// Options for one line of input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineOptions {
    /// Maximum number of characters accepted.
    pub max_len: usize,
    /// Echo mode.
    pub echo: Echo,
    /// Carry the last word to the next line instead of refusing input when
    /// the line is full (used by the line editor for messages).
    pub word_wrap: bool,
    /// Return the first printable key immediately (menu hotkeys).
    pub hotkey: bool,
    /// Text already in the buffer when input starts.
    pub initial: String,
    /// Send CR LF when Enter completes the line.
    pub newline: bool,
}

impl LineOptions {
    /// Creates options for a plain line of up to `max_len` characters.
    #[must_use]
    pub fn new(max_len: usize) -> Self {
        Self {
            max_len,
            echo: Echo::Normal,
            word_wrap: false,
            hotkey: false,
            initial: String::new(),
            newline: true,
        }
    }
}

/// The result of handling one key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineOutcome {
    /// Input continues.
    Pending,
    /// Enter was pressed.
    Done(String),
    /// The line filled up in word-wrap mode. `carry` is the partial word that
    /// moves to the next line; it has already been erased from the screen.
    Wrapped {
        /// The completed line, without the carried word.
        line: String,
        /// Text that starts the next line.
        carry: String,
    },
    /// A hotkey was pressed on an empty line.
    Hotkey(char),
}

/// Line-editing state machine.
#[derive(Debug, Clone)]
pub struct LineEditor {
    options: LineOptions,
    buffer: Vec<char>,
    cursor: usize,
}

impl LineEditor {
    /// Creates an editor. Initial text longer than `max_len` is truncated.
    #[must_use]
    pub fn new(options: LineOptions) -> Self {
        let buffer: Vec<char> = options.initial.chars().take(options.max_len).collect();
        let cursor = buffer.len();
        Self {
            options,
            buffer,
            cursor,
        }
    }

    /// Returns the current contents.
    #[must_use]
    pub fn text(&self) -> String {
        self.buffer.iter().collect()
    }

    /// Returns the cursor position in characters.
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// Returns the echo for the initial text.
    #[must_use]
    pub fn initial_echo(&self) -> String {
        self.shown(&self.buffer)
    }

    /// Applies one key, appending screen updates to `echo`.
    pub fn handle(&mut self, key: Key, echo: &mut String) -> LineOutcome {
        match key {
            Key::Char(character) if !character.is_control() => return self.insert(character, echo),
            Key::Enter => {
                if self.options.newline && self.options.echo != Echo::Silent {
                    echo.push_str("\r\n");
                }
                return LineOutcome::Done(self.text());
            }
            Key::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.buffer.remove(self.cursor);
                self.show(echo, &[BACKSPACE]);
                self.redraw_tail(echo, 1);
            }
            Key::Delete if self.cursor < self.buffer.len() => {
                self.buffer.remove(self.cursor);
                self.redraw_tail(echo, 1);
            }
            Key::Left if self.cursor > 0 => {
                self.cursor -= 1;
                self.show(echo, &[BACKSPACE]);
            }
            Key::Right if self.cursor < self.buffer.len() => {
                let shown = self.shown(&self.buffer[self.cursor..=self.cursor]);
                self.cursor += 1;
                self.show(echo, &shown.chars().collect::<Vec<_>>());
            }
            Key::Home => {
                self.show(echo, &vec![BACKSPACE; self.cursor]);
                self.cursor = 0;
            }
            Key::End => {
                let shown = self.shown(&self.buffer[self.cursor..]);
                self.cursor = self.buffer.len();
                self.show(echo, &shown.chars().collect::<Vec<_>>());
            }
            // Ctrl-U, Ctrl-X, and Ctrl-Y erase the whole line.
            Key::Control(0x15 | 0x18 | 0x19) => self.kill_line(echo),
            _ => {}
        }
        LineOutcome::Pending
    }

    fn insert(&mut self, character: char, echo: &mut String) -> LineOutcome {
        if self.options.hotkey && self.buffer.is_empty() {
            self.show(echo, &[character]);
            return LineOutcome::Hotkey(character);
        }
        if self.buffer.len() >= self.options.max_len {
            if self.options.word_wrap && self.cursor == self.buffer.len() {
                return self.wrap(character, echo);
            }
            if self.options.echo != Echo::Silent {
                echo.push(BELL);
            }
            return LineOutcome::Pending;
        }
        self.buffer.insert(self.cursor, character);
        self.cursor += 1;
        let shown = self.shown(&self.buffer[self.cursor - 1..]);
        self.show(echo, &shown.chars().collect::<Vec<_>>());
        let back = self.buffer.len() - self.cursor;
        self.show(echo, &vec![BACKSPACE; back]);
        LineOutcome::Pending
    }

    fn wrap(&mut self, character: char, echo: &mut String) -> LineOutcome {
        if character == ' ' {
            let line = self.text();
            self.reset();
            return LineOutcome::Wrapped {
                line,
                carry: String::new(),
            };
        }
        let split = self
            .buffer
            .iter()
            .rposition(|&c| c == ' ')
            .map_or(self.buffer.len(), |space| space + 1);
        let mut carry: String = self.buffer[split..].iter().collect();
        carry.push(character);
        let erased = self.buffer.len() - split;
        for _ in 0..erased {
            self.show(echo, &[BACKSPACE, ' ', BACKSPACE]);
        }
        let line: String = self.buffer[..split].iter().collect();
        self.reset();
        LineOutcome::Wrapped {
            line: line.trim_end_matches(' ').to_owned(),
            carry,
        }
    }

    fn kill_line(&mut self, echo: &mut String) {
        let tail = self.shown(&self.buffer[self.cursor..]);
        self.show(echo, &tail.chars().collect::<Vec<_>>());
        for _ in 0..self.buffer.len() {
            self.show(echo, &[BACKSPACE, ' ', BACKSPACE]);
        }
        self.reset();
    }

    fn reset(&mut self) {
        self.buffer.clear();
        self.cursor = 0;
    }

    /// Redraws from the cursor to the end, blanks `erased` trailing cells,
    /// and returns the cursor.
    fn redraw_tail(&self, echo: &mut String, erased: usize) {
        let tail = self.shown(&self.buffer[self.cursor..]);
        let mut chars: Vec<char> = tail.chars().collect();
        let back = chars.len() + erased;
        chars.extend(std::iter::repeat_n(' ', erased));
        chars.extend(std::iter::repeat_n(BACKSPACE, back));
        self.show(echo, &chars);
    }

    fn shown(&self, characters: &[char]) -> String {
        match self.options.echo {
            Echo::Normal => characters.iter().collect(),
            Echo::Mask(mask) => std::iter::repeat_n(mask, characters.len()).collect(),
            Echo::Silent => String::new(),
        }
    }

    fn show(&self, echo: &mut String, characters: &[char]) {
        if self.options.echo != Echo::Silent {
            echo.extend(characters);
        }
    }
}

/// Reads one line, echoing to `terminal`.
///
/// # Errors
///
/// Returns an error if the caller disconnects or output fails.
pub async fn read_line<R, W>(
    keys: &mut KeyReader<R>,
    terminal: &mut Terminal<W>,
    options: LineOptions,
) -> Result<LineOutcome, TerminalError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut editor = LineEditor::new(options);
    let initial = editor.initial_echo();
    if !initial.is_empty() {
        terminal.write_text(&initial).await?;
        terminal.flush().await?;
    }
    loop {
        let key = keys.read_key().await?;
        let mut echo = String::new();
        let outcome = editor.handle(key, &mut echo);
        if !echo.is_empty() {
            terminal.write_text(&echo).await?;
            terminal.flush().await?;
        }
        if outcome != LineOutcome::Pending {
            return Ok(outcome);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_keys(options: LineOptions, keys: &[Key]) -> (Vec<LineOutcome>, String, LineEditor) {
        let mut editor = LineEditor::new(options);
        let mut echo = String::new();
        let outcomes = keys
            .iter()
            .map(|&key| editor.handle(key, &mut echo))
            .collect();
        (outcomes, echo, editor)
    }

    fn chars(text: &str) -> Vec<Key> {
        text.chars().map(Key::Char).collect()
    }

    #[test]
    fn typing_and_enter_returns_the_line() {
        let mut keys = chars("hello");
        keys.push(Key::Enter);
        let (outcomes, echo, _) = type_keys(LineOptions::new(10), &keys);
        assert_eq!(outcomes.last(), Some(&LineOutcome::Done("hello".into())));
        assert_eq!(echo, "hello\r\n");
    }

    #[test]
    fn never_exceeds_max_length() {
        let (_, echo, editor) = type_keys(LineOptions::new(3), &chars("abcdef"));
        assert_eq!(editor.text(), "abc");
        assert_eq!(echo, "abc\x07\x07\x07");
        let mut options = LineOptions::new(2);
        options.initial = "toolong".into();
        assert_eq!(LineEditor::new(options).text(), "to");
    }

    #[test]
    fn editing_keys_update_buffer_and_screen() {
        let mut keys = chars("abd");
        keys.extend([Key::Left, Key::Char('c'), Key::End, Key::Backspace]);
        keys.extend([Key::Home, Key::Delete]);
        let (_, echo, editor) = type_keys(LineOptions::new(10), &keys);
        assert_eq!(editor.text(), "bc");
        assert_eq!(echo, "abd\x08cd\x08d\x08 \x08\x08\x08\x08bc \x08\x08\x08");
    }

    #[test]
    fn mask_and_silent_echo() {
        let mut options = LineOptions::new(8);
        options.echo = Echo::Mask('*');
        let mut keys = chars("pw");
        keys.push(Key::Backspace);
        let (_, echo, editor) = type_keys(options, &keys);
        assert_eq!(editor.text(), "p");
        assert_eq!(echo, "**\x08 \x08");

        let mut options = LineOptions::new(1);
        options.echo = Echo::Silent;
        let mut keys = chars("xyz");
        keys.push(Key::Enter);
        let (outcomes, echo, _) = type_keys(options, &keys);
        assert_eq!(echo, "");
        assert_eq!(outcomes.last(), Some(&LineOutcome::Done("x".into())));
    }

    #[test]
    fn word_wrap_carries_the_last_word() {
        let mut options = LineOptions::new(10);
        options.word_wrap = true;
        let (outcomes, echo, _) = type_keys(options, &chars("hello world"));
        assert_eq!(
            outcomes.last(),
            Some(&LineOutcome::Wrapped {
                line: "hello".into(),
                carry: "world".into(),
            })
        );
        assert!(echo.ends_with("worl\x08 \x08\x08 \x08\x08 \x08\x08 \x08"));
    }

    #[test]
    fn hotkey_returns_first_key() {
        let mut options = LineOptions::new(10);
        options.hotkey = true;
        let (outcomes, _, _) = type_keys(options, &chars("q"));
        assert_eq!(outcomes, vec![LineOutcome::Hotkey('q')]);
    }

    #[test]
    fn kill_line_erases_everything() {
        let mut keys = chars("abc");
        keys.extend([Key::Left, Key::Control(0x18)]);
        let (_, echo, editor) = type_keys(LineOptions::new(10), &keys);
        assert_eq!(editor.text(), "");
        assert!(echo.ends_with("c\x08 \x08\x08 \x08\x08 \x08"));
    }

    #[test]
    fn random_input_never_exceeds_limits() {
        let mut state = 0x2545_f491_u32;
        let pool = [
            Key::Char('a'),
            Key::Char(' '),
            Key::Backspace,
            Key::Delete,
            Key::Left,
            Key::Right,
            Key::Home,
            Key::End,
            Key::Control(0x18),
        ];
        for wrap in [false, true] {
            let mut options = LineOptions::new(7);
            options.word_wrap = wrap;
            let mut editor = LineEditor::new(options);
            let mut echo = String::new();
            for _ in 0..5000 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let key = pool[usize::try_from(state).unwrap() % pool.len()];
                let _ = editor.handle(key, &mut echo);
                assert!(editor.text().chars().count() <= 7);
                assert!(editor.cursor() <= editor.text().chars().count());
            }
        }
    }
}
