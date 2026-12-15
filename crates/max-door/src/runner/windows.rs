#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{size_of, size_of_val};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::process::{Command, ExitStatus};
use std::ptr::{null, null_mut};

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, ENABLE_PROCESSED_OUTPUT,
    ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, HPCON,
    SetConsoleCP, SetConsoleMode, SetConsoleOutputCP,
};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTUPINFOEXW,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::{CONSOLE_CHILD, Console};

pub(super) fn child_console() -> io::Result<(File, File)> {
    let input = OpenOptions::new().read(true).write(true).open("CONIN$")?;
    let output = OpenOptions::new().read(true).write(true).open("CONOUT$")?;
    // SAFETY: these handles own the attached console devices and stay live for the calls.
    unsafe {
        let mut flags = 0;
        check(GetConsoleMode(output.as_raw_handle(), &raw mut flags))?;
        check(SetConsoleMode(
            input.as_raw_handle(),
            ENABLE_VIRTUAL_TERMINAL_INPUT,
        ))?;
        check(SetConsoleMode(
            output.as_raw_handle(),
            flags | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        ))?;
        check(SetConsoleCP(65001))?;
        check(SetConsoleOutputCP(65001))?;
    }
    Ok((input, output))
}

pub(super) async fn terminal(
    command: Command,
    console: Console<'_>,
) -> io::Result<(Process, NamedPipeServer, NamedPipeServer)> {
    let (write, child_read) = console_pipe(true)?;
    let (read, child_write) = console_pipe(false)?;
    write.connect().await?;
    read.connect().await?;
    let pseudo = Pseudo::new(console.size, &child_read, &child_write)?;
    drop((child_read, child_write));
    let process = match launch(&command, console.windows_host.as_os_str(), &pseudo) {
        Ok((handle, job)) => Process {
            handle,
            job: Some(job),
            _console: pseudo,
        },
        Err(error) => {
            drop((read, write));
            return Err(error);
        }
    };
    Ok((process, read, write))
}

fn console_pipe(input: bool) -> io::Result<(NamedPipeServer, File)> {
    let name = format!(r"\\.\pipe\maximus-door-{:032x}", rand::random::<u128>());
    let server = crate::private_dir::with_acl(|attributes| {
        // SAFETY: `attributes` points to a live, non-inheritable security descriptor.
        unsafe {
            ServerOptions::new()
                .access_inbound(!input)
                .access_outbound(input)
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(&name, attributes.cast())
        }
    })?;
    // ConPTY requires synchronous handles on its ends of the streams. The
    // overlapped server ends belong exclusively to the Tokio session.
    let client = OpenOptions::new().read(input).write(!input).open(name)?;
    Ok((server, client))
}

struct Pseudo(HPCON);

impl Pseudo {
    fn new((cols, rows): (u16, u16), input: &File, output: &File) -> io::Result<Self> {
        let dimension = |v| {
            i16::try_from(v)
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid ConPTY size"))
        };
        let size = COORD {
            X: dimension(cols)?,
            Y: dimension(rows)?,
        };
        let mut handle = 0;
        // SAFETY: both synchronous pipe ends remain open until ConPTY duplicates them.
        let result = unsafe {
            CreatePseudoConsole(
                size,
                input.as_raw_handle(),
                output.as_raw_handle(),
                0,
                &raw mut handle,
            )
        };
        if result < 0 {
            return Err(io::Error::other(format!(
                "CreatePseudoConsole failed: {result:#x}"
            )));
        }
        Ok(Self(handle))
    }
}

impl Drop for Pseudo {
    fn drop(&mut self) {
        // SAFETY: this is the unique owner of the valid pseudoconsole.
        unsafe { ClosePseudoConsole(self.0) };
    }
}

struct Attributes {
    storage: Vec<usize>,
}

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut bytes = 0;
        // SAFETY: a null first call asks Windows for the required size.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &raw mut bytes) };
        let mut storage = vec![0; bytes.div_ceil(size_of::<usize>())];
        // SAFETY: storage is suitably aligned and large enough for the returned list.
        check(unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &raw mut bytes)
        })?;
        Ok(Self { storage })
    }

    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialized in this allocation and hasn't moved.
        unsafe { DeleteProcThreadAttributeList(self.ptr()) };
    }
}

pub(super) struct Process {
    handle: OwnedHandle,
    job: Option<OwnedHandle>,
    _console: Pseudo,
}

impl Process {
    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let mut status = 0;
        // SAFETY: the process handle remains valid; status points to writable memory.
        unsafe {
            match WaitForSingleObject(self.handle.as_raw_handle(), 0) {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 => {
                    check(GetExitCodeProcess(
                        self.handle.as_raw_handle(),
                        &raw mut status,
                    ))?;
                    Ok(Some(ExitStatus::from_raw(status)))
                }
                _ => Err(io::Error::last_os_error()),
            }
        }
    }

    pub(super) fn terminate(&mut self) -> io::Result<()> {
        if let Some(job) = self.job.take() {
            // SAFETY: `job` is owned here and is only dropped after this call.
            check(unsafe { TerminateJobObject(job.as_raw_handle(), 1) })?;
        }
        Ok(())
    }
}

fn create_job() -> io::Result<OwnedHandle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: null requests an unnamed, non-inheritable job with default attributes.
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the fresh job is transferred to a single owner.
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    // SAFETY: the handle is valid, and `limits` has the requested information layout.
    check(unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            u32::try_from(size_of_val(&limits)).map_err(io::Error::other)?,
        )
    })?;
    Ok(job)
}

fn launch(
    command: &Command,
    host: &OsStr,
    pseudo: &Pseudo,
) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let job = create_job()?;
    let job_handle: HANDLE = job.as_raw_handle();
    let mut attrs = Attributes::new(2)?;
    let name = nul(host)?;
    let mut args = Vec::new();
    for arg in [host, OsStr::new(CONSOLE_CHILD), command.get_program()]
        .into_iter()
        .chain(command.get_args())
    {
        if !args.is_empty() {
            args.push(b' '.into());
        }
        quote(arg, &mut args)?;
    }
    args.push(0);
    let cwd = command
        .get_current_dir()
        .map(|p| nul(p.as_os_str()))
        .transpose()?;
    let env = environment(command)?;
    let mut child = PROCESS_INFORMATION::default();
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = u32::try_from(size_of_val(&startup)).map_err(io::Error::other)?;
    startup.lpAttributeList = attrs.ptr();
    // SAFETY: the named attributes refer to the live console and job. The
    // mutable command line, environment, startup structures and paths remain
    // valid for CreateProcessW; no handles are inherited from the daemon.
    unsafe {
        check(UpdateProcThreadAttribute(
            attrs.ptr(),
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            pseudo.0 as *const c_void,
            size_of::<HPCON>(),
            null_mut(),
            null(),
        ))?;
        check(UpdateProcThreadAttribute(
            attrs.ptr(),
            0,
            PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
            (&raw const job_handle).cast(),
            size_of::<HANDLE>(),
            null_mut(),
            null(),
        ))?;
        check(CreateProcessW(
            name.as_ptr(),
            args.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            env.as_ptr().cast(),
            cwd.as_ref().map_or_else(null, Vec::as_ptr),
            &raw const startup.StartupInfo,
            &raw mut child,
        ))?;
        drop(OwnedHandle::from_raw_handle(child.hThread));
        Ok((OwnedHandle::from_raw_handle(child.hProcess), job))
    }
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn nul(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = value.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "NUL in launch value",
        ));
    }
    wide.push(0);
    Ok(wide)
}

fn quote(value: &OsStr, command_line: &mut Vec<u16>) -> io::Result<()> {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    command_line.push(QUOTE);
    let mut slashes = 0;
    for unit in value.encode_wide() {
        match unit {
            0 => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "NUL in door argument",
                ));
            }
            SLASH => {
                slashes += 1;
            }
            _ => {
                let count = if unit == QUOTE {
                    slashes * 2 + 1
                } else {
                    slashes
                };
                command_line.extend(std::iter::repeat_n(SLASH, count));
                command_line.push(unit);
                slashes = 0;
            }
        }
    }
    command_line.extend(std::iter::repeat_n(SLASH, slashes * 2));
    command_line.push(QUOTE);
    Ok(())
}

fn environment(command: &Command) -> io::Result<Vec<u16>> {
    fn folded(name: &OsStr) -> Vec<u16> {
        name.encode_wide()
            .map(|n| {
                if (u16::from(b'a')..=u16::from(b'z')).contains(&n) {
                    n - 32
                } else {
                    n
                }
            })
            .collect()
    }
    let mut values: BTreeMap<_, _> = std::env::vars_os()
        .map(|(key, value)| (folded(&key), (key, value)))
        .collect();
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => {
                values.insert(folded(name), (name.to_owned(), value.to_owned()));
            }
            None => {
                values.remove(&folded(name));
            }
        }
    }
    let mut block = Vec::new();
    for (key, value) in values.values() {
        let mut pair = nul(key)?;
        pair.pop();
        pair.push(u16::from(b'='));
        block.extend(pair);
        block.extend(nul(value)?);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}
