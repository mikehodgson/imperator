use std::{net::SocketAddr, time::Duration};

use anyhow::{Context, Result};
use imp_config::{SystemConfig, V4Settings};
use imp_core::syslog::Priority;
use imp_ftn::binkp::Mailer;
use imp_paths::SysPath;
use imp_store::Database;
use tokio::{
    net::TcpListener,
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::sleep,
};

const MAX_SESSIONS: usize = 8;

#[derive(Debug)]
pub(super) struct Listener {
    address: SocketAddr,
    task: JoinHandle<()>,
    stop: Option<oneshot::Sender<()>>,
}

impl Listener {
    pub(super) fn configure(
        (socket, mailer, address): (TcpListener, Mailer, SocketAddr),
        login: &crate::login::Login,
        name: Option<&str>,
    ) -> (TcpListener, Mailer, SocketAddr) {
        let name = Some(name.unwrap_or("Imperator").to_owned());
        (
            socket,
            mailer.with_system_log(login.system_log(), name),
            address,
        )
    }

    pub(super) async fn bind(
        address: SocketAddr,
        paths: SysPath,
        control: &SystemConfig,
        settings: &V4Settings,
        db: Database,
    ) -> Result<(TcpListener, Mailer, SocketAddr)> {
        let (control, settings) = (control.clone(), settings.clone());
        let mailer =
            tokio::task::spawn_blocking(move || Mailer::load(paths, &control, &settings, Some(db)))
                .await?
                .context("load binkp mailer")?;
        let socket = imp_net::listen::bind(address)
            .with_context(|| format!("cannot listen for binkp on {address}"))?;
        let address = socket.local_addr()?;
        Ok((socket, mailer, address))
    }

    pub(super) fn start(
        (socket, mailer, address): (TcpListener, Mailer, SocketAddr),
        proxy_allow: Vec<imp_net::IpNet>,
        journal: crate::journal::Journal,
    ) -> Self {
        tracing::info!(transport = "binkp", %address, "listening");
        let (stop, mut stopping) = oneshot::channel();
        let task = tokio::spawn(async move {
            let mut calls = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = &mut stopping => break,
                    Some(result) = calls.join_next() => {
                        if let Err(error) = result {
                            tracing::error!(%error, "binkp session task failed");
                        }
                    }
                    result = socket.accept(), if calls.len() < MAX_SESSIONS => match result {
                        Ok((mut stream, remote)) => {
                            let remote = imp_net::listen::canonical(remote);
                            let mailer = mailer.clone();
                            let proxy_allow = proxy_allow.clone();
                            let failures = journal.clone();
                            calls.spawn(async move {
                                let proxy = match imp_net::proxy::receive(&mut stream, remote, &proxy_allow).await {
                                    Ok(proxy) => proxy,
                                    Err(error) => {
                                        tracing::warn!(%remote, %error, "binkp PROXY header failed");
                                        failures.log(
                                            Priority::Critical,
                                            format!("BinkP PROXY header failed ip={}: {error}", remote.ip()),
                                        );
                                        return;
                                    }
                                };
                                let remote = proxy.as_ref().and_then(|info| info.source).unwrap_or(remote);
                                tracing::info!(%remote, "binkp connection");
                                if let Err(error) = mailer.accept_from(stream, remote).await {
                                    tracing::warn!(%remote, %error, "binkp session failed");
                                }
                            });
                            if calls.len() == MAX_SESSIONS {
                                tracing::warn!(
                                    sessions = MAX_SESSIONS,
                                    "binkp session limit reached; new callers wait until one ends"
                                );
                                journal.log(
                                    Priority::Important,
                                    format!("BinkP session limit of {MAX_SESSIONS} reached"),
                                );
                            }
                        }
                        Err(error) => {
                            tracing::error!(%error, "binkp listener accept failed");
                            sleep(Duration::from_millis(250)).await;
                        }
                    },
                }
            }
            drop(socket);
            calls.shutdown().await;
        });
        Self {
            address,
            task,
            stop: Some(stop),
        }
    }

    pub(super) fn address(&self) -> SocketAddr {
        self.address
    }

    pub(super) async fn stop(mut self) {
        drop(self.stop.take());
        if let Err(error) = (&mut self.task).await
            && !error.is_cancelled()
        {
            tracing::error!(%error, "binkp listener task failed");
        }
    }
}
