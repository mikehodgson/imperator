//! A bounded MECCA interpreter. Session I/O and application actions are host hooks.

use std::collections::HashSet;
use std::future::Future;
use std::io;

use imp_core::access::{AccessContext, AccessEvaluator};
use imp_legacy::mecca::{Decoder, Family, Token};
use imp_legacy::text::cp437 as decode;
use imp_term::avatar::{AvatarOp, AvatarTranslator};
use imp_term::rip::strip_chunk;
use imp_term::{RipFilter, TerminalEncoder, VideoMode};

use crate::files::{ArtOptions, Document, Format, render_raw};

const STEPS: usize = 200_000;
const MAX_DEPTH: usize = 16;

/// Caller profile and class-key mappings for a display.
pub struct Profile<'a> {
    /// ACS rules for named classes.
    pub access: &'a AccessEvaluator,
    /// Current user attributes used by substitutions and guards.
    pub caller: &'a AccessContext,
    /// Legacy class key and privilege pairs.
    pub class_keys: &'a [(u8, u16)],
    /// Whether RIP display variants are enabled.
    pub rip: bool,
    /// Number of columns when starting the display.
    pub columns: u16,
    /// Available ANSI art extensions.
    pub art: ArtOptions,
}

/// An action delegated to the calling session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<'a> {
    /// Wait for Enter.
    Pause,
    /// Ask whether the caller wants more output.
    More,
    /// Enable or disable automatic page prompts.
    AutoMore(bool),
    /// Enable or disable testing for abort.
    AbortCheck(bool),
    /// Read one of the supplied CP437 menu keys.
    ReadChoice(&'a [u8]),
    /// Call a MEX script via the session's sandbox.
    Mex(&'a str),
    /// Invoke a named numeric menu operation.
    Menu {
        /// Legacy operation number.
        operation: u16,
        /// CP437 argument bytes.
        argument: &'a [u8],
    },
    /// Forward an application-level opcode and its operands.
    Command {
        /// Command family.
        family: Family,
        /// Operation selector.
        code: u8,
        /// Binary operands.
        fixed: &'a [u8],
        /// Variable-length operand.
        argument: &'a [u8],
    },
}

/// Result of a host action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Response {
    /// Action completed.
    Continue,
    /// Skip the rest of the line.
    SkipLine,
    /// Quit the entire display invocation (including links).
    Abort,
    /// Update the last menu choice.
    Choice(u8),
    /// No implementation; the interpreter reports the opcode once.
    Unsupported,
}

/// I/O and application operations exposed to the interpreter.
pub trait Host: Send {
    /// Write terminal-encoded bytes.
    fn write(&mut self, bytes: &[u8]) -> impl Future<Output = io::Result<()>> + Send;

    /// Load a display by reference. Implementations must confine legacy paths.
    fn load(&mut self, name: &str) -> impl Future<Output = io::Result<Document>> + Send;

    /// Run a display interaction or an application operation.
    fn action(&mut self, action: Action<'_>) -> impl Future<Output = io::Result<Response>> + Send;

    /// Resolve a data field not intrinsic to the interpreter, as Unicode.
    fn value(&self, _family: Family, _code: u8, _fixed: &[u8]) -> Option<String> {
        None
    }
}

/// Failure during display evaluation.
#[derive(Debug, thiserror::Error)]
pub enum DisplayError {
    /// Malformed compiled display.
    #[error(transparent)]
    Decode(#[from] imp_legacy::LegacyError),
    /// Invalid or unsatisfied class definitions in an access expression.
    #[error(transparent)]
    Access(#[from] imp_core::access::AccessError),
    /// Session or file I/O failed.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// Terminal encoding failed.
    #[error(transparent)]
    Terminal(#[from] imp_term::TerminalError),
    /// A file tried to jump to an invalid offset.
    #[error("invalid MECCA jump at byte {0}")]
    Jump(usize),
    /// Display chains or jumps exceeded the execution limit.
    #[error("MECCA display execution limit exceeded")]
    Limit,
}

struct Frame {
    document: Document,
    pc: usize,
    on_exit: Option<String>,
}

impl Frame {
    fn new(mut document: Document) -> Self {
        if document.format == Format::Compiled {
            let length = crate::sauce::split(&document.bytes).0.len();
            document.bytes.truncate(length);
        }
        Self {
            document,
            pc: 0,
            on_exit: None,
        }
    }

    fn skip_line(&mut self) {
        self.pc += self.document.bytes[self.pc..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(self.document.bytes.len() - self.pc, |offset| offset + 1);
    }

    fn skip_section(&mut self, end: u8) {
        self.pc += self.document.bytes[self.pc..]
            .windows(2)
            .position(|pair| pair == [0x0f, end])
            .map_or(self.document.bytes.len() - self.pc, |offset| offset + 2);
    }
}

/// Evaluate a compiled display. Terminal state is returned so a caller can keep
/// the same attribute across successive displays.
///
/// # Errors
///
/// Returns a decode, access, I/O, terminal, or bounded-execution error.
pub async fn render(
    document: impl Into<Document>,
    encoder: TerminalEncoder,
    profile: &Profile<'_>,
    host: &mut impl Host,
) -> Result<TerminalEncoder, DisplayError> {
    let mut vm = Interpreter {
        terminal: AvatarTranslator::new(encoder),
        profile,
        frames: vec![Frame::new(document.into())],
        reported: HashSet::new(),
        choice: None,
        rip_filter: (!profile.rip).then(RipFilter::new),
    };
    for _ in 0..STEPS {
        if !vm.step(host).await? {
            return Ok(vm.terminal.into_encoder());
        }
    }
    Err(DisplayError::Limit)
}

struct Interpreter<'a> {
    terminal: AvatarTranslator,
    profile: &'a Profile<'a>,
    frames: Vec<Frame>,
    reported: HashSet<(Family, u8)>,
    choice: Option<u8>,
    rip_filter: Option<RipFilter>,
}

impl Interpreter<'_> {
    #[allow(clippy::too_many_lines)]
    async fn step(&mut self, host: &mut impl Host) -> Result<bool, DisplayError> {
        let Some(frame) = self.frames.last_mut() else {
            if let Some(filter) = &mut self.rip_filter {
                let trailing = strip_chunk(filter, b"", true);
                if !trailing.is_empty() {
                    host.write(&self.terminal.translate(&trailing)).await?;
                }
            }
            return Ok(false);
        };
        if frame.document.format != Format::Compiled {
            host.write(&render_raw(
                &mut self.terminal,
                &frame.document,
                self.profile.rip,
                self.profile.columns,
                self.profile.art,
            ))
            .await?;
            self.frames.pop();
            return Ok(true);
        }
        let offset = frame.pc;
        let Some(item) = Decoder::new(&frame.document.bytes[offset..])
            .next()
            .transpose()?
        else {
            let on_exit = frame.on_exit.take();
            self.frames.pop();
            return if let Some(name) = on_exit {
                self.link(host, &name, false).await
            } else {
                Ok(true)
            };
        };
        frame.pc += item.end;
        let mut output = Vec::new();
        let mut unhandled = None;
        let action = match item.token {
            Token::Text(bytes) => {
                output = if let Some(filter) = &mut self.rip_filter {
                    self.terminal.translate(&strip_chunk(filter, bytes, false))
                } else {
                    self.terminal.translate(bytes)
                };
                None
            }
            Token::Repeat { byte, count } => {
                let bytes = [byte; 255];
                let run = &bytes[..usize::from(count)];
                let filtered;
                let run = if let Some(filter) = &mut self.rip_filter {
                    filtered = strip_chunk(filter, run, false);
                    &filtered
                } else {
                    run
                };
                for &byte in run {
                    self.terminal
                        .translate_op(AvatarOp::Byte(byte), &mut output);
                }
                None
            }
            Token::Clear => {
                self.terminal
                    .translate_op(AvatarOp::ClearScreen, &mut output);
                None
            }
            Token::End => {
                frame.pc = frame.document.bytes.len();
                None
            }
            Token::Pause => Some(Action::Pause),
            Token::More => Some(Action::More),
            Token::AutoMore(value) => Some(Action::AutoMore(value)),
            Token::AbortCheck(value) => Some(Action::AbortCheck(value)),
            Token::Unknown { family, code } => {
                unhandled = Some((family, code));
                None
            }
            Token::Command {
                family,
                code,
                fixed,
                ref argument,
            } => {
                let tty = self.terminal.encoder().mode() == VideoMode::Tty;
                match (family, code) {
                    (Family::Avatar, _) => {
                        output = self
                            .terminal
                            .translate(&frame.document.bytes[offset..frame.pc]);
                        None
                    }
                    (Family::Access, _) => {
                        if !permit(self.profile, code, fixed, argument)? {
                            if matches!(code, b'a' | b'L' | b'B' | b'Q' | b'X') {
                                frame.skip_line();
                            } else {
                                frame.pc = frame.document.bytes.len();
                            }
                        }
                        None
                    }
                    (Family::Flow, b'G' | b'H' | b'E' | b'^' | b'I' | b'e') => {
                        match code {
                            b'G' if !self.profile.rip => frame.skip_section(b'I'),
                            b'H' if self.profile.rip => frame.skip_section(b'I'),
                            b'E' if tty => frame.skip_section(b'e'),
                            b'^' if !tty => frame.skip_section(b'e'),
                            _ => {}
                        }
                        None
                    }
                    (Family::Flow, b'V') => {
                        frame.pc = jump(argument, &frame.document.bytes)
                            .ok_or(DisplayError::Jump(offset))?;
                        None
                    }
                    (Family::Flow, b'T') => {
                        frame.pc = 0;
                        None
                    }
                    (Family::Flow, b'Q') => {
                        frame.pc = frame.document.bytes.len();
                        None
                    }
                    (Family::Flow, b'U') => {
                        if self.choice != fixed.first().copied() {
                            frame.skip_line();
                        }
                        None
                    }
                    (Family::Flow, b'R') => {
                        unhandled = Some((family, code));
                        Some(Action::ReadChoice(argument))
                    }
                    (Family::Flow, b'F') => {
                        frame.on_exit = Some(decode(argument));
                        None
                    }
                    (Family::Maximus, b'L') | (Family::Flow, b'S') => {
                        return self
                            .link(host, &decode(argument), family == Family::Flow)
                            .await;
                    }
                    (Family::Maximus, b'n') => {
                        return Ok(
                            host.action(Action::Mex(&decode(argument))).await? != Response::Abort
                        );
                    }
                    (Family::Maximus, b'r') => Some(Action::Menu {
                        operation: u16::from_be_bytes([fixed[0], fixed[1]]),
                        argument,
                    }),
                    (Family::Maximus, b'8') => {
                        if self.profile.columns < 79 {
                            frame.skip_line();
                        }
                        None
                    }
                    (Family::Maximus, b'k') if matches!(fixed[0], b'I' | b'N') => {
                        if !keys_match(self.profile.caller.keys, fixed[0] == b'I', argument) {
                            frame.skip_line();
                        }
                        None
                    }
                    // Shell, cwd, deletion and outside-command opcodes are not
                    // part of the session action interface.
                    (Family::Flow, b'C' | b'D') | (Family::Maximus, b'D' | b'X') => {
                        unhandled = Some((family, code));
                        None
                    }
                    _ => {
                        if let Some(text) = builtin(self.profile, family, code)
                            .or_else(|| host.value(family, code, fixed))
                        {
                            output = self.terminal.encoder().encode_text(&text)?;
                            None
                        } else {
                            unhandled = Some((family, code));
                            Some(Action::Command {
                                family,
                                code,
                                fixed,
                                argument,
                            })
                        }
                    }
                }
            }
        };
        if !output.is_empty() {
            host.write(&output).await?;
        }
        let response = match action {
            Some(action) => host.action(action).await?,
            None if unhandled.is_some() => Response::Unsupported,
            None => Response::Continue,
        };
        match response {
            Response::Abort => return Ok(false),
            Response::SkipLine => frame.skip_line(),
            Response::Choice(value) => self.choice = Some(value),
            Response::Unsupported => {
                if let Some((family, code)) = unhandled
                    && self.reported.insert((family, code))
                {
                    tracing::warn!(?family, code, offset, "unsupported MECCA display opcode");
                }
            }
            Response::Continue => {}
        }
        Ok(true)
    }

    async fn link(
        &mut self,
        host: &mut impl Host,
        name: &str,
        replace: bool,
    ) -> Result<bool, DisplayError> {
        if let Some(script) = name.strip_prefix(':') {
            return Ok(host.action(Action::Mex(script)).await? != Response::Abort);
        }
        if replace {
            self.frames.pop();
        }
        if self.frames.len() == MAX_DEPTH {
            return Err(DisplayError::Limit);
        }
        self.frames.push(Frame::new(host.load(name).await?));
        Ok(true)
    }
}

fn builtin(profile: &Profile<'_>, family: Family, code: u8) -> Option<String> {
    let caller = profile.caller;
    let name = if caller.alias.is_empty() {
        &caller.name
    } else {
        &caller.alias
    };
    Some(match (family, code) {
        (Family::Data, 2) => name.clone(),
        (Family::Data, 6) => name.split_whitespace().next().unwrap_or("").to_owned(),
        (Family::Maximus, 0x12) => caller.name.clone(),
        _ => return None,
    })
}

fn keys_match(keys: u32, required: bool, argument: &[u8]) -> bool {
    argument.iter().all(|key| {
        let bit = match key.to_ascii_uppercase() {
            b'1'..=b'8' => key - b'1',
            upper @ b'A'..=b'X' => upper - b'A' + 8,
            _ => return false,
        };
        (keys & (1 << bit) != 0) == required
    })
}

fn permit(
    profile: &Profile<'_>,
    code: u8,
    fixed: &[u8],
    argument: &[u8],
) -> Result<bool, DisplayError> {
    if matches!(code, b'a' | b'f') {
        return Ok(
            !argument.is_empty() && profile.access.evaluate(&decode(argument), profile.caller)?
        );
    }
    let key = fixed.first().copied().unwrap_or(code).to_ascii_uppercase();
    if key.is_ascii_digit() {
        return Ok(
            matches!(code, b'Q' | b'X') && keys_match(profile.caller.keys, code == b'Q', &[key])
        );
    }
    let Some((_, level)) = profile
        .class_keys
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(&key))
    else {
        return Ok(false);
    };
    let actual = profile.caller.privilege;
    Ok(match code {
        b'B' => actual <= *level,
        b'Q' => actual == *level,
        b'X' => actual != *level,
        _ => actual >= *level,
    })
}

fn jump(argument: &[u8], bytes: &[u8]) -> Option<usize> {
    let offset = std::str::from_utf8(argument).ok()?.parse().ok()?;
    (offset <= bytes.len()).then_some(offset)
}
