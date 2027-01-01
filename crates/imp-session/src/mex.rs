//! The Maximus MEX ABI for a logged-in caller's session globals.

use std::sync::Arc;

use imp_config::{FileArea, FileAreaFlag, MessageArea, MessageBaseFormat, MessageStyleFlag};
use imp_core::charset::{Charset, CharsetError, ControlMode};
use imp_mex::{Intrinsics, Limits, Program, Vm, VmError};
use imp_store::{
    Database,
    users::{self, User, UserId},
};

mod arguments;
pub mod extensions;
pub mod files;
pub mod misc;
pub mod registry;
pub mod scalars;
pub mod services;
pub mod terminal;
mod user;

/// State made available to an invocation of a MEX script.
#[derive(Clone, Debug, Default)]
pub struct SessionGlobals {
    /// The authorized current message area, if any.
    pub message_area: Option<MessageArea>,
    /// The authorized current file area, if any.
    pub file_area: Option<FileArea>,
    /// Position and statistics in the current message area.
    pub messages: MessageState,
    /// Session identity and configuration flags.
    pub instance: Instance,
    /// Current terminal output state.
    pub display: Display,
    /// Pending stacked input.
    pub input: String,
}

/// Message position and bounds presented to the script.
#[derive(Clone, Copy, Debug, Default)]
pub struct MessageState {
    /// Current message number or stable ID; zero if none.
    pub current: u32,
    /// Greatest available message number or stable ID.
    pub high: u32,
    /// Number of messages in the area.
    pub count: u32,
    /// Whether reading moves forward.
    pub forward: bool,
}

/// Non-terminal details about the current caller's session.
#[derive(Clone, Copy, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the Maximus ABI supplies independent flags"
)]
pub struct Instance {
    /// The BBS node number.
    pub node: u16,
    /// Whether this is a local console session.
    pub local: bool,
    /// Whether the BBS uses aliases.
    pub alias_system: bool,
    /// Whether signup asks for the real name.
    pub ask_name: bool,
    /// Whether message positions are stable IDs.
    pub stable_message_ids: bool,
}

/// Terminal cursor and paging information.
#[derive(Clone, Copy, Debug, Default)]
pub struct Display {
    /// One-based terminal row.
    pub row: u16,
    /// One-based terminal column.
    pub column: u16,
    /// Lines emitted since the last paging prompt.
    pub paging_lines: u16,
}

/// A MEX invocation failed without applying its session-global changes.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The script or its host failed.
    #[error(transparent)]
    Vm(#[from] VmError),
    /// Reading or committing the caller's user record failed.
    #[error(transparent)]
    Store(#[from] imp_store::Error),
    /// The script worker failed.
    #[error("MEX worker failed: {0}")]
    Worker(#[from] tokio::task::JoinError),
    /// A script wrote a field that could not be represented in Imperator.
    #[error("invalid value for MEX global field {0}")]
    InvalidField(&'static str),
    /// VM text could not be decoded.
    #[error(transparent)]
    Charset(#[from] CharsetError),
}

impl SessionGlobals {
    /// Runs a script with a snapshot of the active user and session state.
    ///
    /// The VM and its synchronous host run off the async executor. On success,
    /// only changed, allowlisted fields are applied, on top of the latest user
    /// row. The supplied host is responsible for any non-global side effects.
    ///
    /// # Errors
    ///
    /// Returns an error on invalid globals or script edits, VM failure, or a
    /// database or worker failure. No session-global writes are applied on error.
    pub async fn run(
        &mut self,
        database: &Database,
        user_id: UserId,
        program: Arc<Program>,
        argv: &[u8],
        host: impl Intrinsics + Send + 'static,
        limits: Limits,
    ) -> Result<i16, Error> {
        self.run_with_host(database, user_id, program, argv, host, limits)
            .await
            .map(|(exit, _)| exit)
    }

    /// Runs a script and returns its host so callers can reconcile service state.
    ///
    /// # Errors
    ///
    /// Returns the same validation, execution and database errors as [`Self::run`].
    pub async fn run_with_host<H: Intrinsics + Send + 'static>(
        &mut self,
        database: &Database,
        user_id: UserId,
        program: Arc<Program>,
        argv: &[u8],
        host: H,
        limits: Limits,
    ) -> Result<(i16, H), Error> {
        self.run_with_host_state(database, user_id, program, argv, host, limits, |_| None)
            .await
    }

    /// Runs with final message bounds supplied by the trusted host, not VM memory.
    ///
    /// The callback returns the selected area's state after service calls. Returning
    /// `None` retains the initial bounds, as [`Self::run_with_host`] does.
    ///
    /// # Errors
    ///
    /// Returns the same validation, execution and database errors as [`Self::run`].
    #[expect(
        clippy::too_many_arguments,
        reason = "the invocation boundary additionally needs a trusted host-state extractor"
    )]
    pub async fn run_with_host_state<H: Intrinsics + Send + 'static>(
        &mut self,
        database: &Database,
        user_id: UserId,
        program: Arc<Program>,
        argv: &[u8],
        mut host: H,
        limits: Limits,
        message_state: fn(&H) -> Option<MessageState>,
    ) -> Result<(i16, H), Error> {
        let before = database
            .read_async(move |conn| users::get_active(conn, user_id))
            .await?;
        let argv = argv.to_vec();
        let state = self.clone();
        let (outcome, host) = tokio::task::spawn_blocking(move || {
            let outcome =
                state.execute(&program, before, &argv, &mut host, limits, message_state)?;
            Ok::<_, Error>((outcome, host))
        })
        .await??;
        if let Some(patch) = outcome.user {
            database
                .write_async(move |tx| {
                    let mut latest = users::get_active(tx, user_id)?;
                    patch.apply(&mut latest);
                    users::update(tx, &latest)
                })
                .await?;
        }
        self.messages = outcome.messages;
        self.input = outcome.input;
        Ok((outcome.exit_code, host))
    }

    fn execute<H: Intrinsics>(
        mut self,
        program: &Program,
        before: User,
        argv: &[u8],
        host: &mut H,
        limits: Limits,
        message_state: fn(&H) -> Option<MessageState>,
    ) -> Result<Outcome, Error> {
        let mut vm = Vm::new(program)?;
        if exists(&vm, "usr") {
            user::install(&mut vm, &before)?;
        }
        self.install(&mut vm)?;
        let exit_code = vm.run(argv, host, limits)?;
        let user = if exists(&vm, "usr") {
            user::changes(&vm, before)?
        } else {
            None
        };
        if let Some(messages) = message_state(host) {
            self.messages = messages;
        }
        if exists(&vm, "msg") {
            let msg = vm.global("msg")?;
            let current = u32::from_le_bytes([msg[0], msg[1], msg[2], msg[3]]);
            if current != self.messages.current && current > self.messages.high {
                return Err(Error::InvalidField("msg.current"));
            }
            self.messages.current = current;
            self.messages.forward = msg[12..14] != [0, 0];
        }
        if exists(&vm, "input")
            && let Some(input) = changed_text(&vm, "input", 0, &self.input, 79, "input")?
        {
            self.input = input;
        }
        Ok(Outcome {
            exit_code,
            user,
            messages: self.messages,
            input: self.input,
        })
    }

    fn install(&self, vm: &mut Vm<'_>) -> Result<(), VmError> {
        if exists(vm, "marea") {
            let mut packed = [0; 42];
            if let Some(area) = &self.message_area {
                word(
                    &mut packed,
                    38,
                    match area.style.format {
                        MessageBaseFormat::Sdm => 1,
                        MessageBaseFormat::Squish => 2,
                    },
                );
                word(&mut packed, 40, message_flags(area));
                vm.set_global("marea", &packed)?;
                set_area(
                    vm,
                    "marea",
                    [
                        Some(&area.name),
                        area.description.as_deref(),
                        area.path.as_deref(),
                        area.tag.as_deref(),
                        area.attach_path.as_deref(),
                        area.barricades.first().map(|b| b.file.as_str()),
                    ],
                )?;
            } else {
                vm.set_global("marea", &packed)?;
            }
        }
        if exists(vm, "farea") {
            let mut packed = [0; 40];
            if let Some(area) = &self.file_area {
                word(&mut packed, 38, file_flags(area));
                vm.set_global("farea", &packed)?;
                set_area(
                    vm,
                    "farea",
                    [
                        Some(&area.name),
                        area.description.as_deref(),
                        area.download.as_deref(),
                        area.upload.as_deref(),
                        area.file_list.as_deref(),
                        area.barricades.first().map(|b| b.file.as_str()),
                    ],
                )?;
            } else {
                vm.set_global("farea", &packed)?;
            }
        }
        if exists(vm, "msg") {
            let mut packed = [0; 14];
            dword(&mut packed, 0, self.messages.current);
            dword(&mut packed, 4, self.messages.high);
            dword(&mut packed, 8, self.messages.count);
            word(&mut packed, 12, u16::from(self.messages.forward));
            vm.set_global("msg", &packed)?;
        }
        if exists(vm, "id") {
            let mut packed = [0; 18];
            word(&mut packed, 0, 1);
            word(&mut packed, 2, self.instance.node);
            word(&mut packed, 4, u16::from(self.instance.local));
            word(&mut packed, 12, u16::from(self.instance.alias_system));
            word(&mut packed, 14, u16::from(self.instance.ask_name));
            word(&mut packed, 16, u16::from(self.instance.stable_message_ids));
            vm.set_global("id", &packed)?;
        }
        if exists(vm, "sys") {
            let mut packed = [0; 6];
            word(&mut packed, 0, self.display.row);
            word(&mut packed, 2, self.display.column);
            word(&mut packed, 4, self.display.paging_lines);
            vm.set_global("sys", &packed)?;
        }
        if exists(vm, "input") {
            vm.set_global("input", &[0; 6])?;
            vm.set_global_string("input", 0, &encode(&self.input))?;
        }
        Ok(())
    }
}

struct Outcome {
    exit_code: i16,
    user: Option<user::Patch>,
    messages: MessageState,
    input: String,
}

fn exists(vm: &Vm<'_>, name: &str) -> bool {
    vm.global(name).is_ok()
}

fn word(target: &mut [u8], offset: usize, value: u16) {
    target[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn dword(target: &mut [u8], offset: usize, value: u32) {
    target[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn encode(text: &str) -> Vec<u8> {
    if let Ok(bytes) = Charset::Cp437.encode(text, ControlMode::Text) {
        return bytes;
    }
    text.chars()
        .map(|ch| {
            Charset::Cp437
                .encode(ch.encode_utf8(&mut [0; 4]), ControlMode::Text)
                .map_or(b'?', |bytes| bytes[0])
        })
        .collect()
}

fn changed_text(
    vm: &Vm<'_>,
    name: &str,
    offset: usize,
    original: &str,
    max_len: usize,
    field: &'static str,
) -> Result<Option<String>, Error> {
    let bytes = vm.global_string(name, offset)?;
    if bytes == encode(original) {
        return Ok(None);
    }
    if bytes.len() > max_len || bytes.iter().any(u8::is_ascii_control) {
        return Err(Error::InvalidField(field));
    }
    Ok(Some(Charset::Cp437.decode(bytes, ControlMode::Text)?))
}

fn set_area(vm: &mut Vm<'_>, name: &str, fields: [Option<&str>; 6]) -> Result<(), VmError> {
    for (index, field) in fields.into_iter().enumerate() {
        if let Some(field) = field {
            vm.set_global_string(name, 6 * index, &encode(field))?;
        }
    }
    Ok(())
}

fn message_flags(area: &MessageArea) -> u16 {
    use MessageStyleFlag as Style;
    area.style.flags.iter().fold(0, |flags, flag| {
        flags
            | match flag {
                Style::Private => 0x0001,
                Style::Public => 0x0002,
                Style::HighBit => 0x0004,
                Style::Netmail => 0x0008,
                Style::EchoMail => 0x0010,
                Style::Conference => 0x0020,
                Style::Anonymous => 0x0040,
                Style::NoNameKludge => 0x0080,
                Style::RealName => 0x0100,
                Style::Alias => 0x0200,
                Style::Audit => 0x0400,
                Style::ReadOnly => 0x0800,
                Style::Hidden => 0x1000,
                Style::Attach => 0x2000,
                Style::NoMailCheck | Style::Local => 0,
            }
    })
}

fn file_flags(area: &FileArea) -> u16 {
    use FileAreaFlag as Flag;
    area.kind.flags.iter().fold(0, |flags, flag| {
        flags
            | match flag {
                Flag::Slow => 0x0001,
                Flag::Staged => 0x0002,
                Flag::NoNew => 0x0004,
                Flag::Hidden => 0x0008,
                Flag::DateAuto => 0x0010,
                Flag::DateManual => 0x0020,
                Flag::DateList => 0x0040,
                Flag::FreeTime => 0x0100,
                Flag::FreeBytes => 0x0200,
                Flag::NoIndex => 0x0400,
            }
    })
}
