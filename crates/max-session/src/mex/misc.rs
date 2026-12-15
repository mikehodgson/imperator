//! Session services, bounded shared storage, and explicit hardware-only stubs.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use max_mex::{HostCall, Intrinsics, VmError};
use max_store::callers::CallerData;

use super::{arguments::Arguments, encode, user};

/// An operation delegated to the active async session.
#[derive(Clone, Debug)]
pub enum Request {
    /// Connection state.
    Carrier,
    /// Terminal/screen width.
    Width,
    /// Terminal/screen height.
    Height,
    /// Negotiated ANSI support.
    Ansi,
    /// Negotiated RIP support.
    Rip,
    /// Change text columns and rows.
    Size(u16, u16),
    /// Send a confined RIP asset, optionally displaying it.
    RipSend(Vec<u8>, bool),
    /// Query the client's asset cache.
    RipHasFile(Vec<u8>),
    /// Public node state.
    ChatStatus(u16),
    /// Enter normal chat.
    ChatStart,
    /// Caller-log record count.
    CallCount,
    /// Zero-based chronological caller-log record.
    CallRead(u32),
    /// Whole elapsed minutes since this connection began.
    TimeOn,
    /// Remaining minutes, rounded up by adding one; expired is `u32::MAX`.
    TimeLeft,
    /// Adjust by signed seconds: hard returns the Unix deadline; soft returns actual delta.
    AdjustTime(i32, bool),
    /// Append to the normal system log.
    Log(Vec<u8>),
    /// Configured protocol name.
    Protocol(u8),
    /// Configured archive/compressor name.
    Compressor(u8),
    /// Estimate transfer duration in seconds.
    TransferTime(u16, u32),
}

/// Public information about a visible connected caller.
#[derive(Clone, Debug)]
pub struct Node {
    /// Display name.
    pub name: String,
    /// Activity.
    pub status: String,
    /// Whether private chat is available.
    pub available: bool,
}

/// A checked session response.
#[derive(Clone, Debug)]
pub enum Response {
    /// Completed operation.
    Done,
    /// Numeric result, preserving signed dword bits.
    Number(u32),
    /// Legacy text.
    Text(Vec<u8>),
    /// Visible node, or no such visible caller.
    Node(Option<Node>),
    /// Caller-log record, or end of log.
    Caller(Option<Box<CallerData>>),
    /// Cached asset size, or not cached.
    FileSize(Option<u32>),
}

/// Cooperative endpoint for synchronous imports.
pub trait Services {
    /// Performs an operation within the remaining execution budget.
    ///
    /// # Errors
    ///
    /// Returns an error on timeout, disconnect or failed service operation.
    fn request(&mut self, request: Request, remaining: Duration) -> Result<Response, VmError>;
}

type Objects = BTreeMap<(bool, Vec<u8>), Vec<u8>>;

/// Explicitly shared, bounded process-lifetime script objects.
#[derive(Clone, Default)]
pub struct StaticData(Arc<Mutex<Objects>>);

/// Per-invocation miscellaneous intrinsic state.
pub struct MiscIntrinsics<S> {
    /// Active service endpoint.
    pub services: S,
    static_data: StaticData,
    callers_open: bool,
    time_check: u16,
    dcd_check: u16,
}

impl<S: Services> MiscIntrinsics<S> {
    /// Binds an endpoint and explicitly shared object storage.
    pub const fn new(services: S, static_data: StaticData) -> Self {
        Self {
            services,
            static_data,
            callers_open: false,
            time_check: 1,
            dcd_check: 1,
        }
    }

    fn request(&mut self, call: &HostCall<'_, '_>, request: Request) -> Result<Response, VmError> {
        let remaining = call.remaining_time().ok_or(VmError::TimeLimit)?;
        if remaining.is_zero() {
            return Err(VmError::TimeLimit);
        }
        self.services.request(request, remaining)
    }

    fn number(&mut self, call: &HostCall<'_, '_>, request: Request) -> Result<u32, VmError> {
        match self.request(call, request)? {
            Response::Number(number) => Ok(number),
            _ => Err(VmError::Host("unexpected MEX service response".to_owned())),
        }
    }

    /// Dispatches a miscellaneous import, returning false for other groups.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid arguments, VM bounds or session failures.
    pub fn dispatch(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
        if name.contains("_static_") {
            return self.storage(name, call);
        }
        if self.hardware(name, call)? {
            return Ok(true);
        }
        if self.callers(name, call)? {
            return Ok(true);
        }
        let request = match name {
            "carrier" => Request::Carrier,
            "term_width" | "screen_width" => Request::Width,
            "term_length" | "screen_length" => Request::Height,
            "ansi_detect" => Request::Ansi,
            "rip_detect" => Request::Rip,
            "set_textsize" => Request::Size(call.word()?, call.word()?),
            "rip_send" => Request::RipSend(call.bytes()?, call.word()? != 0),
            "chatstart" => Request::ChatStart,
            "timeon" => Request::TimeOn,
            "timeleft" => Request::TimeLeft,
            "timeadjust" | "timeadjustsoft" => {
                Request::AdjustTime(call.dword()?.cast_signed(), name == "timeadjustsoft")
            }
            "log" => Request::Log(call.bytes()?),
            "protocol_num_to_name" => Request::Protocol(call.byte()?),
            "compressor_num_to_name" => Request::Compressor(call.byte()?),
            "xfertime" => Request::TransferTime(call.word()?, call.dword()?),
            "chat_querystatus" => {
                self.chat_status(call)?;
                return Ok(true);
            }
            "rip_hasfile" => {
                let path = call.bytes()?;
                let target = call.reference()?;
                let Response::FileSize(size) = self.request(call, Request::RipHasFile(path))?
                else {
                    return Err(VmError::Arguments);
                };
                call.write(target, 0, &size.unwrap_or(0).to_le_bytes())?;
                call.return_word(u16::from(size.is_some()));
                return Ok(true);
            }
            "sleep" => {
                let duration = Duration::from_millis(u64::from(call.word()?) * 10);
                if duration >= call.remaining_time().ok_or(VmError::TimeLimit)? {
                    return Err(VmError::TimeLimit);
                }
                std::thread::sleep(duration);
                return Ok(true);
            }
            _ => return Ok(false),
        };
        match self.request(call, request)? {
            Response::Done => {}
            Response::Number(number) => {
                if matches!(
                    name,
                    "timeon" | "timeleft" | "timeadjust" | "timeadjustsoft" | "xfertime"
                ) {
                    call.return_dword(number);
                } else {
                    call.return_word(u16::try_from(number).map_err(|_| VmError::Arguments)?);
                }
            }
            Response::Text(text) => call.return_string(&text)?,
            _ => return Err(VmError::Host("unexpected MEX service response".to_owned())),
        }
        Ok(true)
    }

    fn chat_status(&mut self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let target = call.reference()?;
        let bytes = call.read(target, 0, 2)?;
        let node = u16::from_le_bytes([bytes[0], bytes[1]]);
        let Response::Node(state) = self.request(call, Request::ChatStatus(node))? else {
            return Err(VmError::Arguments);
        };
        call.return_word(u16::from(state.is_some()));
        if let Some(state) = state {
            call.write(target, 2, &u16::from(state.available).to_le_bytes())?;
            call.write_string(target, 4, &encode(&state.name))?;
            call.write_string(target, 10, &encode(&state.status))?;
        }
        Ok(())
    }

    fn hardware(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
        match name {
            "shell" => {
                let _ = (call.word()?, call.bytes()?);
                call.return_word(u16::MAX);
            }
            "mdm_command" => {
                let _ = call.bytes()?;
                call.return_word(u16::MAX);
            }
            "mdm_flow" => {
                let _ = call.word()?;
            }
            "time_check" | "dcd_check" => {
                let target = if name == "time_check" {
                    &mut self.time_check
                } else {
                    &mut self.dcd_check
                };
                let previous = *target;
                *target = u16::from(call.word()? != 0);
                call.return_word(previous);
            }
            _ => return Ok(false),
        }
        tracing::warn!(
            intrinsic = name,
            "MEX legacy hardware/door operation is unsupported; security limits remain enforced"
        );
        Ok(true)
    }

    fn callers(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
        match name {
            "call_open" => {
                if self.callers_open {
                    call.return_word(0);
                } else {
                    self.number(call, Request::CallCount)?;
                    self.callers_open = true;
                    call.return_word(1);
                }
            }
            "call_close" => {
                self.callers_open = false;
                call.return_word(1);
            }
            "call_numrecs" => {
                let count = if self.callers_open {
                    self.number(call, Request::CallCount)?
                } else {
                    0
                };
                call.return_dword(count);
            }
            "call_read" => {
                let index = call.dword()?;
                let target = call.reference()?;
                if !self.callers_open {
                    call.return_word(0);
                    return Ok(true);
                }
                let Response::Caller(record) = self.request(call, Request::CallRead(index))? else {
                    return Err(VmError::Arguments);
                };
                call.return_word(u16::from(record.is_some()));
                if let Some(record) = record {
                    write_caller(call, target, &record)?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn storage(&self, name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
        let Some((action, kind)) = name.split_once("_static_") else {
            return Ok(false);
        };
        if !matches!(action, "create" | "get" | "set" | "destroy")
            || !matches!(kind, "data" | "string")
        {
            return Ok(false);
        }
        let string = kind == "string";
        let key = (string, call.bytes()?);
        let mut objects = self
            .static_data
            .0
            .lock()
            .map_err(|_| VmError::Host("poisoned MEX static storage".to_owned()))?;
        let total: usize = objects.values().map(Vec::len).sum();
        let status: i16 = match action {
            "create" => {
                let size = if string {
                    0
                } else {
                    usize::try_from(call.dword()?).map_err(|_| VmError::Arguments)?
                };
                if key.1.is_empty() || key.1.len() > 255 || (!string && size == 0) {
                    -2
                } else if objects.contains_key(&key) {
                    -3
                } else if objects.len() >= 256 || size > 1_048_576usize.saturating_sub(total) {
                    -1
                } else {
                    objects.insert(key, vec![0; size]);
                    0
                }
            }
            "destroy" => {
                if objects.remove(&key).is_some() {
                    0
                } else {
                    -1
                }
            }
            "get" => {
                let target = call.reference()?;
                if let Some(value) = objects.get(&key) {
                    if string {
                        call.write_string(target, 0, value)?;
                    } else {
                        call.write(target, 0, value)?;
                    }
                    0
                } else {
                    -1
                }
            }
            "set" => {
                let text = if string { Some(call.bytes()?) } else { None };
                let reference = if string {
                    None
                } else {
                    Some(call.reference()?)
                };
                if let Some(value) = objects.get_mut(&key) {
                    let replacement = match (text, reference) {
                        (Some(text), _) => text,
                        (_, Some(reference)) => call.read(reference, 0, value.len())?.to_vec(),
                        _ => return Err(VmError::Arguments),
                    };
                    if replacement.len() > 1_048_576usize.saturating_sub(total - value.len()) {
                        -1
                    } else {
                        *value = replacement;
                        0
                    }
                } else {
                    -1
                }
            }
            _ => return Err(VmError::Arguments),
        };
        if status != 0 {
            tracing::warn!(
                intrinsic = name,
                status,
                "MEX static object operation failed"
            );
        }
        call.return_word(status.cast_unsigned());
        Ok(true)
    }
}

fn write_caller(
    call: &mut HostCall<'_, '_>,
    target: max_mex::Reference,
    record: &CallerData,
) -> Result<(), VmError> {
    for (offset, text) in [
        (0, record.name.clone()),
        (6, record.city.clone()),
        (30, user::keys(record.logon_xkeys)),
        (38, user::keys(record.logoff_xkeys)),
    ] {
        call.write_string(target, offset, &encode(&text))?;
    }
    call.write(target, 12, &user::stamp(Some(record.login_at)))?;
    call.write(target, 18, &user::stamp(record.logoff_at))?;
    for (offset, value) in [
        (24, u32::from(record.node)),
        (26, u32::from(record.flags.bits())),
        (28, u32::from(record.logon_priv)),
        (36, u32::from(record.logoff_priv)),
        (44, record.files_up),
        (46, record.files_down),
        (48, record.kb_up),
        (50, record.kb_down),
        (52, record.calls),
        (54, record.msgs_read),
        (56, record.msgs_posted),
        (58, record.paged),
    ] {
        call.write(
            target,
            offset,
            &u16::try_from(value).unwrap_or(u16::MAX).to_le_bytes(),
        )?;
    }
    call.write(
        target,
        60,
        &i16::try_from(record.minutes_added)
            .unwrap_or(if record.minutes_added < 0 {
                i16::MIN
            } else {
                i16::MAX
            })
            .to_le_bytes(),
    )?;
    Ok(())
}

impl<S: Services> Intrinsics for MiscIntrinsics<S> {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        if self.dispatch(name, call)? {
            Ok(())
        } else {
            Err(VmError::Import(name.to_owned()))
        }
    }
}
