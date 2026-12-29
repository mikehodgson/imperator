//! BBS account policy for the SSH transport.

use std::net::SocketAddr;
use std::sync::Arc;

use imp_config::SshGuest;
use imp_net::ssh::{AuthFuture, AuthOutcome, Authenticator};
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
    ) -> AuthFuture<'a, AuthOutcome> {
        Box::pin(async move {
            if !valid_login_input(user) || password.len() > 1024 {
                return AuthOutcome::Rejected;
            }

            let Ok(permit) = self.checks.clone().try_acquire_owned() else {
                tracing::warn!(%peer, "SSH password verification capacity reached");
                return AuthOutcome::Unavailable;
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
                Ok(Ok(user)) => {
                    user.map_or(AuthOutcome::Rejected, |user| AuthOutcome::Accepted(user.id))
                }
                Ok(Err(error)) => {
                    tracing::warn!(%peer, %error, "could not verify SSH password");
                    AuthOutcome::Unavailable
                }
                Err(error) => {
                    tracing::error!(%peer, %error, "SSH password verification task failed");
                    AuthOutcome::Unavailable
                }
            }
        })
    }

    fn public_key<'a>(
        &'a self,
        peer: SocketAddr,
        user: &'a str,
        fingerprint: &'a str,
    ) -> AuthFuture<'a, AuthOutcome> {
        Box::pin(async move {
            if !valid_login_input(user) || self.is_guest(user) {
                return AuthOutcome::Rejected;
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
                Ok(account) => account.map_or(AuthOutcome::Rejected, AuthOutcome::Accepted),
                Err(error) => {
                    tracing::warn!(%peer, %error, "could not verify SSH public key");
                    AuthOutcome::Unavailable
                }
            }
        })
    }

    fn guest<'a>(&'a self, _peer: SocketAddr, user: &'a str) -> AuthFuture<'a, bool> {
        Box::pin(async move { self.is_guest(user) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capacity_exhaustion_is_not_a_credential_rejection() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(directory.path().join("max.db")).unwrap();
        let accounts = SshAccounts::new(database, None);
        let permits = accounts.checks.clone().acquire_many_owned(4).await.unwrap();
        let peer = "127.0.0.1:1234".parse().unwrap();

        assert_eq!(
            accounts.password(peer, "unknown", "password").await,
            AuthOutcome::Unavailable
        );
        drop(permits);
        assert_eq!(
            accounts.password(peer, "unknown", "password").await,
            AuthOutcome::Rejected
        );
    }
}
