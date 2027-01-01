//! Terminal requests emitted by MEX imports to the active BBS session.

use std::time::Duration;

use imp_mex::{HostCall, Intrinsics, VmError};

use super::arguments::Arguments;

/// One operation performed by the active session, not by the VM worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Emit CP437/AVATAR bytes through the terminal translator.
    Output(Vec<u8>),
    /// Flush pending output.
    Flush,
    /// Read a line using the Maximus input flags.
    Line {
        /// Existing text for `INPUT_DEFAULT`.
        initial: Vec<u8>,
        /// Input options.
        flags: u16,
        /// Echo or initial character.
        character: u8,
        /// Maximum byte length.
        maximum: u16,
        /// Optional prompt.
        prompt: Vec<u8>,
    },
    /// Read one character, optionally validating against choices.
    Character {
        /// Input options.
        flags: u16,
        /// Prompt or acceptable characters, depending on flags.
        options: Vec<u8>,
    },
    /// Read a selection, displaying optional help and error text.
    Selection {
        /// Acceptable choices.
        choices: Vec<u8>,
        /// Input options.
        flags: u16,
        /// Help display path.
        help: Vec<u8>,
        /// Invalid response text.
        invalid: Vec<u8>,
        /// Prompt.
        prompt: Vec<u8>,
    },
    /// Read one unbuffered character.
    GetCharacter,
    /// Whether a character is already waiting.
    KeyAvailable,
    /// Display a confined BBS file.
    Display {
        /// Display name.
        name: Vec<u8>,
        /// Nonstop paging flag.
        nonstop: u8,
    },
    /// Execute a numeric Maximus menu command using normal session authorization.
    Menu {
        /// The stable Maximus command number.
        command: u16,
        /// Command arguments.
        arguments: Vec<u8>,
    },
    /// Reset the paging line count.
    ResetMore,
    /// Perform normal session paging.
    More {
        /// Nonstop state; 255 requests a forced prompt.
        nonstop: u8,
        /// Prompt colour.
        colour: Vec<u8>,
    },
}

/// A checked response to a session request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    /// Completed operation without a value.
    Done,
    /// A byte count, boolean or character.
    Number(u16),
    /// Input line in legacy bytes.
    Bytes(Vec<u8>),
    /// Paging/display status and updated nonstop flag.
    Paging {
        /// Whether output should continue or the display succeeded.
        proceed: bool,
        /// Updated nonstop state.
        nonstop: u8,
    },
}

/// Deadline-aware session endpoint used from a VM worker.
pub trait Terminal {
    /// Performs an operation or reports a session/transport failure.
    ///
    /// # Errors
    ///
    /// Returns an error on timeout, disconnect or an unsupported request.
    fn request(&mut self, request: Request, remaining: Duration) -> Result<Response, VmError>;
}

/// Implements the Maximus terminal imports for one invocation.
pub struct TerminalIntrinsics<T> {
    /// The active session endpoint.
    pub terminal: T,
    output_mask: u16,
    keyboard: u16,
    snoop: u16,
}

impl<T: Terminal> TerminalIntrinsics<T> {
    /// Binds an endpoint to fresh invocation-local terminal state.
    pub const fn new(terminal: T) -> Self {
        Self {
            terminal,
            output_mask: 0,
            keyboard: 1,
            snoop: 1,
        }
    }

    fn request(&mut self, call: &HostCall<'_, '_>, request: Request) -> Result<Response, VmError> {
        let remaining = call.remaining_time().ok_or(VmError::TimeLimit)?;
        if remaining.is_zero() {
            return Err(VmError::TimeLimit);
        }
        self.terminal.request(request, remaining)
    }

    fn done(&mut self, call: &HostCall<'_, '_>, request: Request) -> Result<(), VmError> {
        match self.request(call, request)? {
            Response::Done => Ok(()),
            _ => Err(VmError::Host("unexpected terminal response".to_owned())),
        }
    }

    pub(super) fn output(
        &mut self,
        call: &HostCall<'_, '_>,
        bytes: Vec<u8>,
    ) -> Result<(), VmError> {
        if self.output_mask & 2 == 0 {
            self.done(call, Request::Output(bytes))?;
        }
        Ok(())
    }

    /// Dispatches a terminal import, returning false for names in other groups.
    ///
    /// # Errors
    ///
    /// Returns an error on invalid arguments or failed session operations.
    pub fn dispatch(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
        if self.state(name, call)? {
            return Ok(true);
        }
        let output = match name {
            "__printCHAR" | "__printUNSIGNED_CHAR" => Some(vec![call.byte()?]),
            "__printINT" => Some(call.word()?.cast_signed().to_string().into_bytes()),
            "__printUNSIGNED_INT" => Some(call.word()?.to_string().into_bytes()),
            "__printLONG" => Some(call.dword()?.cast_signed().to_string().into_bytes()),
            "__printUNSIGNED_LONG" => Some(call.dword()?.to_string().into_bytes()),
            "__printSTRING" => Some(call.bytes()?),
            _ => None,
        };
        if let Some(output) = output {
            self.output(call, output)?;
            return Ok(true);
        }
        match name {
            "vidsync" => {
                self.done(call, Request::Flush)?;
                call.return_word(0);
            }
            "input_str" => self.input_line(call)?,
            "input_ch" | "input_list" | "getch" | "kbhit" => {
                let request = match name {
                    "input_ch" => Request::Character {
                        flags: call.word()?,
                        options: call.bytes()?,
                    },
                    "input_list" => Request::Selection {
                        choices: call.bytes()?,
                        flags: call.word()?,
                        help: call.bytes()?,
                        invalid: call.bytes()?,
                        prompt: call.bytes()?,
                    },
                    "getch" => Request::GetCharacter,
                    _ => Request::KeyAvailable,
                };
                let Response::Number(number) = self.request(call, request)? else {
                    return Err(VmError::Arguments);
                };
                if matches!(name, "getch" | "kbhit") {
                    call.return_byte(u8::try_from(number).map_err(|_| VmError::Arguments)?);
                } else {
                    call.return_word(number);
                }
            }
            "display_file" | "do_more" | "reset_more" => {
                let file = if name == "display_file" {
                    call.bytes()?
                } else {
                    Vec::new()
                };
                let target = call.reference()?;
                let nonstop = call.read(target, 0, 1)?[0];
                if name == "reset_more" {
                    self.done(call, Request::ResetMore)?;
                    call.write(target, 0, &[0])?;
                } else {
                    let request = if name == "display_file" {
                        Request::Display {
                            name: file,
                            nonstop,
                        }
                    } else {
                        Request::More {
                            nonstop,
                            colour: call.bytes()?,
                        }
                    };
                    let Response::Paging { proceed, nonstop } = self.request(call, request)? else {
                        return Err(VmError::Arguments);
                    };
                    call.write(target, 0, &[nonstop])?;
                    call.return_word(u16::from(proceed));
                }
            }
            "menu_cmd" => {
                let request = Request::Menu {
                    command: call.word()?,
                    arguments: call.bytes()?,
                };
                self.done(call, request)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn state(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
        let target = match name {
            "set_output" => &mut self.output_mask,
            "keyboard" => &mut self.keyboard,
            "snoop" => &mut self.snoop,
            "iskeyboard" => {
                call.return_word(self.keyboard);
                return Ok(true);
            }
            "issnoop" => {
                call.return_word(self.snoop);
                return Ok(true);
            }
            "localkey" => {
                call.return_byte(0);
                return Ok(true);
            }
            _ => return Ok(false),
        };
        let old = *target;
        let value = call.word()?;
        *target = match name {
            "set_output" => value & 3,
            "snoop" => u16::from(value != 0),
            _ => value,
        };
        call.return_word(old);
        Ok(true)
    }

    fn input_line(&mut self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let target = call.reference()?;
        let flags = call.word()?;
        let character = call.byte()?;
        let maximum = match call.word()? {
            0 => 256,
            value => value,
        };
        let prompt = call.bytes()?;
        let initial = if flags & 0x1000 != 0 {
            call.read_string(target, 0)?.to_vec()
        } else {
            Vec::new()
        };
        let Response::Bytes(bytes) = self.request(
            call,
            Request::Line {
                initial,
                flags,
                character,
                maximum,
                prompt,
            },
        )?
        else {
            return Err(VmError::Arguments);
        };
        if bytes.len() > usize::from(maximum) {
            return Err(VmError::Host("terminal exceeded input maximum".to_owned()));
        }
        call.write_string(target, 0, &bytes)?;
        call.return_word(u16::try_from(bytes.len()).map_err(|_| VmError::Arguments)?);
        Ok(())
    }
}

impl<T: Terminal> Intrinsics for TerminalIntrinsics<T> {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        if self.dispatch(name, call)? {
            Ok(())
        } else {
            Err(VmError::Import(name.to_owned()))
        }
    }
}
