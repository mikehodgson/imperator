use std::{
    ffi::OsString,
    future::Future,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use impd::{Daemon, SHUTDOWN_MESSAGE};
use tracing_subscriber::fmt::MakeWriter;
use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

const NAME: &str = "Imperator";
const WAIT_HINT: Duration = Duration::from_secs(30);
static OPTIONS: OnceLock<(PathBuf, Duration)> = OnceLock::new();

#[derive(Debug, Clone, Copy, clap::Subcommand)]
pub(super) enum Command {
    /// Register Imperator with the Service Control Manager (requires elevation).
    Install,
    /// Stop and unregister Imperator without touching system data.
    Uninstall,
    #[command(hide = true)]
    Run,
}

pub(super) fn run(command: Command, system: &Path, grace: Duration) -> Result<()> {
    match command {
        Command::Install => install(system, grace),
        Command::Uninstall => uninstall(),
        Command::Run => {
            OPTIONS
                .set((system.to_owned(), grace))
                .map_err(|_| anyhow::anyhow!("service already configured"))?;
            service_dispatcher::start(NAME, ffi_service_main)
                .context("connect to the Windows Service Control Manager")
        }
    }
}

fn install(system: &Path, grace: Duration) -> Result<()> {
    let system = std::path::absolute(system)?;
    ensure!(
        system.is_dir() || system.is_file(),
        "system not found: {}",
        system.display()
    );
    let manager =
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CREATE_SERVICE)
            .context("open the Windows Service Control Manager (run as administrator)")?;
    let service = manager
        .create_service(
            &ServiceInfo {
                name: NAME.into(),
                display_name: "Imperator BBS".into(),
                service_type: ServiceType::OWN_PROCESS,
                start_type: ServiceStartType::AutoStart,
                error_control: ServiceErrorControl::Normal,
                executable_path: std::env::current_exe()?,
                launch_arguments: vec![
                    "service".into(),
                    "run".into(),
                    "--system".into(),
                    system.into_os_string(),
                    "--grace".into(),
                    grace.as_secs().to_string().into(),
                ],
                dependencies: vec![],
                account_name: Some(r"NT AUTHORITY\LocalService".into()),
                account_password: None,
            },
            ServiceAccess::DELETE,
        )
        .context("register Imperator service")?;
    if let Err(error) = eventlog::register(NAME) {
        service
            .delete()
            .context("event source registration failed and the new service could not be removed")?;
        return Err(error).context("register Imperator Application event source");
    }
    println!(
        "Registered {NAME}; grant LocalService access to the system directory before starting it."
    );
    Ok(())
}

fn uninstall() -> Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .context("open the Windows Service Control Manager")?;
    let service = manager
        .open_service(
            NAME,
            ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::DELETE,
        )
        .context("open Imperator service (run as administrator)")?;
    let deadline = Instant::now() + Duration::from_mins(5);
    loop {
        match service.query_status()?.current_state {
            ServiceState::Stopped => break,
            ServiceState::StartPending | ServiceState::StopPending => {}
            _ => {
                service.stop()?;
            }
        }
        ensure!(
            Instant::now() < deadline,
            "timed out waiting for Imperator to stop"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    service.delete().context("unregister Imperator service")?;
    println!("Unregistered {NAME}; system files were not removed.");
    Ok(())
}

define_windows_service!(ffi_service_main, service_main);

fn service_main(_arguments: Vec<OsString>) {
    if let Err(error) = service_entry() {
        eprintln!("Imperator service: {error:#}");
    }
}

fn service_entry() -> Result<()> {
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let status = service_control_handler::register(NAME, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            stop.send_replace(true);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let result = (|| {
        let (system, grace) = OPTIONS.get().context("missing service launch options")?;
        init_logging()?;
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?
            .block_on(serve(system, *grace, status, receiver))
    })();
    if let Err(error) = &result {
        tracing::error!(
            error = format_args!("{error:#}"),
            "Imperator service failed"
        );
    }
    set_status(
        status,
        ServiceState::Stopped,
        0,
        if result.is_ok() {
            ServiceExitCode::Win32(0)
        } else {
            ServiceExitCode::ServiceSpecific(1)
        },
    )?;
    result
}

async fn serve(
    system: &Path,
    grace: Duration,
    status: ServiceStatusHandle,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    let mut daemon = pending(
        status,
        ServiceState::StartPending,
        Daemon::start_windows_service(system),
    )
    .await??;
    set_status(status, ServiceState::Running, 0, ServiceExitCode::Win32(0))?;
    tracing::info!("Imperator service ready");
    let (message, grace) = tokio::select! {
        stopped = stop.wait_for(|requested| *requested) => {
            stopped.context("service control channel closed")?;
            (SHUTDOWN_MESSAGE.to_owned(), grace)
        }
        request = daemon.wait_for_admin_shutdown() => {
            let request = request.context("admin shutdown channel closed")?;
            (request.message, request.grace)
        }
    };
    tracing::info!("Imperator service stopping");
    let closed = pending(
        status,
        ServiceState::StopPending,
        daemon.shutdown(&message, grace),
    )
    .await?;
    tracing::info!(closed, "Imperator service stopped");
    Ok(())
}

async fn pending<T>(
    status: ServiceStatusHandle,
    state: ServiceState,
    task: impl Future<Output = T>,
) -> Result<T> {
    let mut checkpoint = 1u32;
    set_status(status, state, checkpoint, ServiceExitCode::Win32(0))?;
    tokio::pin!(task);
    loop {
        tokio::select! {
            result = &mut task => return Ok(result),
            () = tokio::time::sleep(Duration::from_secs(2)) => {
                checkpoint = checkpoint.saturating_add(1);
                set_status(status, state, checkpoint, ServiceExitCode::Win32(0))?;
            }
        }
    }
}

fn set_status(
    handle: ServiceStatusHandle,
    state: ServiceState,
    checkpoint: u32,
    exit_code: ServiceExitCode,
) -> Result<()> {
    handle
        .set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code,
            checkpoint,
            wait_hint: if checkpoint == 0 {
                Duration::ZERO
            } else {
                WAIT_HINT
            },
            process_id: None,
        })
        .with_context(|| format!("report {state:?} to the Service Control Manager"))
}

fn init_logging() -> Result<()> {
    use tracing_subscriber::{Layer as _, layer::SubscriberExt as _, util::SubscriberInitExt as _};

    let events = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(EventWriter(eventlog::EventLog::new(
            NAME,
            log::Level::Trace,
        )?))
        .with_filter(imp_core::telemetry::env_filter("info")?);
    tracing_subscriber::registry()
        .with(events)
        .with(imp_core::telemetry::file_layer())
        .try_init()
        .map_err(|error| anyhow::anyhow!("install service log subscriber: {error}"))
}

struct EventWriter(eventlog::EventLog);

impl<'a> MakeWriter<'a> for EventWriter {
    type Writer = EventRecord<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        EventRecord {
            log: &self.0,
            level: log::Level::Info,
            bytes: Vec::new(),
        }
    }

    fn make_writer_for(&'a self, metadata: &tracing::Metadata<'_>) -> Self::Writer {
        let level = match *metadata.level() {
            tracing::Level::ERROR => log::Level::Error,
            tracing::Level::WARN => log::Level::Warn,
            tracing::Level::INFO => log::Level::Info,
            tracing::Level::DEBUG => log::Level::Debug,
            tracing::Level::TRACE => log::Level::Trace,
        };
        EventRecord {
            log: &self.0,
            level,
            bytes: Vec::new(),
        }
    }
}

struct EventRecord<'a> {
    log: &'a eventlog::EventLog,
    level: log::Level,
    bytes: Vec<u8>,
}

impl Write for EventRecord<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for EventRecord<'_> {
    fn drop(&mut self) {
        if !self.bytes.is_empty() {
            let text = String::from_utf8_lossy(&self.bytes);
            log::Log::log(
                self.log,
                &log::Record::builder()
                    .level(self.level)
                    .args(format_args!("{}", text.trim_end()))
                    .build(),
            );
        }
    }
}
