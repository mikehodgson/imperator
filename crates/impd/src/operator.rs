use std::time::Duration;

use imp_admin::NodeAction;
use imp_store::{
    Database,
    security::{self, AuditEntry},
    users::{self, UserId},
};
use tokio::sync::{mpsc, oneshot};

#[derive(Clone)]
pub(crate) struct Handle {
    pub(crate) session: u64,
    sender: mpsc::Sender<Request>,
}

pub(crate) struct Request {
    pub(crate) action: Action,
    pub(crate) response: oneshot::Sender<Result<(), String>>,
}

impl Request {
    pub(crate) async fn authorize(self, db: &Database, node: u16, user: UserId) -> Option<Self> {
        if self.response.is_closed() {
            return None;
        }
        if let Err(error) = audit(db, node, user, &self.action).await {
            tracing::error!(%error, "could not audit operator action");
            let _ = self
                .response
                .send(Err(format!("operator action was not recorded: {error}")));
            return None;
        }
        Some(self)
    }
}

pub(crate) enum Action {
    Control(NodeAction),
    Chat(Peer),
}

pub(crate) struct Peer {
    pub(crate) send: mpsc::Sender<String>,
    pub(crate) receive: mpsc::Receiver<String>,
}

impl Peer {
    pub(crate) fn pair() -> (Self, Self) {
        let (to_caller, from_admin) = mpsc::channel(16);
        let (to_admin, from_caller) = mpsc::channel(16);
        (
            Self {
                send: to_admin,
                receive: from_admin,
            },
            Self {
                send: to_caller,
                receive: from_caller,
            },
        )
    }
}

impl Handle {
    pub(crate) fn new() -> (Self, mpsc::Receiver<Request>) {
        let (sender, receiver) = mpsc::channel(8);
        (
            Self {
                session: rand::random(),
                sender,
            },
            receiver,
        )
    }

    pub(crate) async fn request(&self, action: Action) -> Result<(), String> {
        if matches!(action, Action::Control(NodeAction::Time { minutes }) if minutes == 0 || minutes.unsigned_abs() > 1440)
        {
            return Err(
                "time adjustment must be from -1440 through 1440 minutes and non-zero".into(),
            );
        }
        submit(action, |request| {
            self.sender.try_send(request).map_err(|error| {
                match error {
                    mpsc::error::TrySendError::Full(_) => "caller is busy",
                    mpsc::error::TrySendError::Closed(_) => "call has ended",
                }
                .to_owned()
            })
        })
        .await
    }
}

pub(crate) async fn submit(
    action: Action,
    deliver: impl FnOnce(Request) -> Result<(), String>,
) -> Result<(), String> {
    let (response, wait) = oneshot::channel();
    deliver(Request { action, response })?;
    tokio::time::timeout(Duration::from_secs(8), wait)
        .await
        .map_err(|_| "caller did not reach a safe prompt".to_owned())?
        .map_err(|_| "call has ended".to_owned())?
}

async fn audit(db: &Database, node: u16, user: UserId, action: &Action) -> imp_store::Result<i64> {
    let (action, detail, lockout) = match action {
        Action::Control(NodeAction::Kick) => ("node.kick", String::new(), false),
        Action::Control(NodeAction::Lockout) => ("node.lockout", String::new(), true),
        Action::Control(NodeAction::Time { minutes }) => {
            ("node.time", format!("minutes={minutes:+}"), false)
        }
        Action::Control(NodeAction::Privilege { level }) => (
            "node.privilege",
            level.map_or_else(
                || "restore account level".into(),
                |level| format!("level={level}"),
            ),
            false,
        ),
        Action::Chat(_) => ("node.chat", String::new(), false),
    };
    let entry = AuditEntry {
        at: jiff::ZonedDateTime::now().datetime(),
        actor: "local admin".into(),
        action: action.to_owned(),
        target: format!("node {node}, user {user}"),
        detail,
    };
    db.write_async(move |tx| {
        if lockout {
            users::soft_delete(tx, user, entry.at)?;
        }
        security::audit(tx, &entry)
    })
    .await
}
