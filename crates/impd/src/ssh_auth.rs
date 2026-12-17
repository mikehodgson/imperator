//! BBS account policy for the SSH transport.

use std::net::SocketAddr;
use std::sync::Arc;

use imp_config::SshGuest;
use imp_net::ssh::{AuthFuture, Authenticator};
use imp_store::{Database, ssh_keys, users};
use tokio::sync::Semaphore;

use crate::login::valid_login_input;

pub(crate) struct SshAccounts {
    database: Database,
    guest: Option<SshGuest>,
    checks: Arc<Semaphore>,
}

impl SshAccounts {
    pub(crate) fn new(database: Database, guest: Option<SshGuest>) -> Self {
        Self {
            database,
            guest,
            checks: Arc::new(Semaphore::new(4)),
        }
    }

    fn is_guest(&self, user: &str) -> bool {
        let name = match &self.guest {
            Some(SshGuest::NewUser) => "new",
            Some(SshGuest::Account(name)) => name,
            None => return false,
        };
        user.eq_ignore_ascii_case(name)
    }
}

impl Authenticator for SshAccounts {
    fn password<'a>(
        &'a self,
        peer: SocketAddr,
        user: &'a str,
        password: &'a str,
    ) -> AuthFuture<'a, Option<i64>> {
        Box::pin(async move {
            if !valid_login_input(user) || password.len() > 1024 {
                return None;
            }
            let Ok(permit) = self.checks.clone().try_acquire_owned() else {
                tracing::warn!(%peer, "SSH password verification capacity reached");
                return None;
            };
            let db = self.database.clone();
            let name = user.to_owned();
            let secret = password.to_owned();
            match tokio::task::spawn_blocking(move || {
                let _permit = permit;
                users::authenticate(&db, &name, &secret)
            })
            .await
            {
                Ok(Ok(user)) => user.map(|user| user.id),
                Ok(Err(error)) => {
                    tracing::warn!(%peer, %error, "could not verify SSH password");
                    None
                }
                Err(error) => {
                    tracing::error!(%peer, %error, "SSH password verification task failed");
                    None
                }
            }
        })
    }

    fn public_key<'a>(
        &'a self,
        peer: SocketAddr,
        user: &'a str,
        fingerprint: &'a str,
    ) -> AuthFuture<'a, Option<i64>> {
        Box::pin(async move {
            if !valid_login_input(user) || self.is_guest(user) {
                return None;
            }
            let name = user.to_owned();
            let fingerprint = fingerprint.to_owned();
            match self
                .database
                .read_async(move |db| {
                    let Some(user) =
                        users::find_by_login(db, &name)?.filter(|user| !user.is_deleted())
                    else {
                        return Ok(None);
                    };
                    Ok(ssh_keys::contains(db, user.id, &fingerprint)?.then_some(user.id))
                })
                .await
            {
                Ok(account) => account,
                Err(error) => {
                    tracing::warn!(%peer, %error, "could not verify SSH public key");
                    None
                }
            }
        })
    }

    fn guest<'a>(&'a self, _peer: SocketAddr, user: &'a str) -> AuthFuture<'a, bool> {
        Box::pin(async move { self.is_guest(user) })
    }
}
