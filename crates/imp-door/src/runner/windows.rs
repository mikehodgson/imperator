#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{size_of, size_of_val};
use std::net::TcpStream;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle};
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
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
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
    let process = match launch(
        &command,
        Some((console.windows_host.as_os_str(), &pseudo)),
        &mut None,
    ) {
        Ok((handle, job)) => Process {
            handle,
            job: Some(job),
            _console: Some(pseudo),
        },
        Err(error) => {
            drop((read, write));
            return Err(error);
        }
    };
    Ok((process, read, write))
}

pub(super) fn socket_handle(socket: &TcpStream) -> io::Result<usize> {
    usize::try_from(socket.as_raw_socket()).map_err(io::Error::other)
}

pub(super) fn headless(command: Command) -> io::Result<Process> {
    let launched = launch(&command, None, &mut None);
    drop(command);
    let (handle, job) = launched?;
    Ok(Process {
        handle,
        job: Some(job),
        _console: None,
    })
}

pub(super) fn socket(command: Command, socket: TcpStream) -> io::Result<(Process, TcpStream)> {
    let mut socket = Some(socket);
    let launched = launch(&command, None, &mut socket);
    drop(command);
    let (handle, job) = launched?;
    let socket = socket.ok_or_else(|| io::Error::other("missing inherited door socket"))?;
    Ok((
        Process {
            handle,
            job: Some(job),
            _console: None,
        },
        socket,
    ))
}

fn console_pipe(input: bool) -> io::Result<(NamedPipeServer, File)> {
    let name = format!(r"\\.\pipe\imperator-door-{:032x}", rand::random::<u128>());
    let server = imp_paths::private::with_acl(|attributes| {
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
    _console: Option<Pseudo>,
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
    console: Option<(&OsStr, &Pseudo)>,
    socket: &mut Option<TcpStream>,
) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let job = create_job()?;
    let job_handle: HANDLE = job.as_raw_handle();
    let mut attrs = Attributes::new(1 + u32::from(console.is_some() || socket.is_some()))?;
    let name = nul(console.map_or(command.get_program(), |(host, _)| host))?;
    let mut args = Vec::new();
    if let Some((host, _)) = console {
        quote(host, &mut args)?;
        args.push(b' '.into());
        quote(OsStr::new(CONSOLE_CHILD), &mut args)?;
    }
    for arg in std::iter::once(command.get_program()).chain(command.get_args()) {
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
    let mut flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT;
    let socket_value: HANDLE = socket
        .as_ref()
        .map(socket_handle)
        .transpose()?
        .map_or_else(null_mut, std::ptr::with_exposed_provenance_mut);
    let _launch = imp_core::process::spawn_guard()?;
    // SAFETY: the attributes refer to the live job and either console or socket.
    // All buffers and the socket handle list remain valid through CreateProcessW.
    unsafe {
        if let Some((_, pseudo)) = console {
            check(UpdateProcThreadAttribute(
                attrs.ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                pseudo.0 as *const c_void,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ))?;
        } else {
            flags |= CREATE_NO_WINDOW;
            if socket.is_some() {
                check(UpdateProcThreadAttribute(
                    attrs.ptr(),
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    (&raw const socket_value).cast(),
                    size_of::<HANDLE>(),
                    null_mut(),
                    null(),
                ))?;
            }
        }
        check(UpdateProcThreadAttribute(
            attrs.ptr(),
            0,
            PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
            (&raw const job_handle).cast(),
            size_of::<HANDLE>(),
            null_mut(),
            null(),
        ))?;
        let inherit = socket.as_ref().map(socket2::SockRef::from);
        if let Some(socket) = &inherit {
            socket.set_no_inherit(false)?;
        }
        let created = check(CreateProcessW(
            name.as_ptr(),
            args.as_mut_ptr(),
            null(),
            null(),
            i32::from(inherit.is_some()),
            flags,
            env.as_ptr().cast(),
            cwd.as_ref().map_or_else(null, Vec::as_ptr),
            &raw const startup.StartupInfo,
            &raw mut child,
        ));
        let restored = inherit.map_or(Ok(()), |socket| socket.set_no_inherit(true));
        if restored.is_err() {
            drop(socket.take());
        }
        created?;
        drop(OwnedHandle::from_raw_handle(child.hThread));
        let process = OwnedHandle::from_raw_handle(child.hProcess);
        restored?;
        Ok((process, job))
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
