use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use imp_store::users::User;
use tokio::sync::{Notify, oneshot};
use tokio::time::Instant;

use crate::operator;

const MAX_QUEUED_LINES: usize = 32;

#[derive(Clone, Copy)]
pub(crate) enum Activity {
    Menu,
    Messages,
    Files,
    Transfer,
    Chat,
}

#[derive(Clone)]
pub(crate) struct Caller {
    pub(crate) node: u16,
    pub(crate) name: String,
    pub(crate) activity: Activity,
    pub(crate) available: bool,
    pub(crate) location: String,
    hidden: bool,
}

impl Caller {
    fn new(node: u16, user: &User, aliases: bool, activity: Activity) -> Self {
        let name = if aliases {
            user.alias.as_ref().unwrap_or(&user.name)
        } else {
            &user.name
        };
        Self {
            node,
            name: name.clone(),
            activity,
            location: user.city.clone(),
            available: !user.flags.chat_unavailable
                && !matches!(activity, Activity::Transfer | Activity::Chat),
            hidden: user.flags.hidden,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Menu,
    Paged { from: u16, announced: bool },
    Waiting(u16),
    Private(u16),
    Channel(u8),
    Sysop,
    Ended,
}

impl Mode {
    fn includes(self, node: &Node) -> bool {
        match self {
            Self::Private(peer) => node.caller.node == peer,
            Self::Channel(_) => node.mode == self,
            _ => false,
        }
    }
}

struct Node {
    caller: Caller,
    mode: Mode,
    signal: Arc<Notify>,
    lines: VecDeque<Arc<Line>>,
    deadline: Instant,
    snoop: Option<Arc<crate::snoop::Tap>>,
    operator: Option<operator::Handle>,
    sysop_page: Option<PendingPage>,
}

impl Node {
    fn enter(&mut self, mode: Mode) {
        self.mode = mode;
        self.lines.clear();
        self.signal.notify_one();
    }

    fn pageable(&self) -> bool {
        self.caller.available && !self.caller.hidden && self.mode == Mode::Menu
    }

    fn status(&self) -> Caller {
        let mut caller = self.caller.clone();
        caller.available &= self.mode == Mode::Menu;
        if matches!(
            self.mode,
            Mode::Waiting(_) | Mode::Private(_) | Mode::Channel(_) | Mode::Sysop
        ) {
            caller.activity = Activity::Chat;
        }
        caller
    }
}

pub(crate) struct Line {
    pub(crate) name: String,
    pub(crate) text: String,
}

#[derive(Default)]
pub(crate) struct ChatHub(Mutex<BTreeMap<u16, Node>>);

impl ChatHub {
    fn nodes(&self) -> MutexGuard<'_, BTreeMap<u16, Node>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn join(
        &self,
        node: u16,
        user: &User,
        aliases: bool,
        activity: Activity,
        deadline: Instant,
    ) -> Presence<'_> {
        let signal = Arc::new(Notify::new());
        self.nodes().insert(
            node,
            Node {
                caller: Caller::new(node, user, aliases, activity),
                mode: Mode::Menu,
                signal: Arc::clone(&signal),
                lines: VecDeque::new(),
                deadline,
                snoop: None,
                operator: None,
                sysop_page: None,
            },
        );
        Presence {
            hub: self,
            node,
            aliases,
            signal,
        }
    }

    pub(crate) fn visible(&self) -> Vec<Caller> {
        self.nodes()
            .values()
            .filter(|node| !node.caller.hidden)
            .map(Node::status)
            .collect()
    }

    pub(crate) fn snoop(&self, id: u16) -> Option<(u64, crate::snoop::Receiver)> {
        let nodes = self.nodes();
        let node = nodes.get(&id)?;
        Some((
            node.operator.as_ref()?.session,
            node.snoop.as_ref()?.subscribe(),
        ))
    }

    pub(crate) fn operator(&self, node: u16, session: u64) -> Option<operator::Handle> {
        self.nodes()
            .get(&node)?
            .operator
            .as_ref()
            .filter(|handle| handle.session == session)
            .cloned()
    }

    pub(crate) fn status(&self) -> BTreeMap<u16, (Caller, u64, Option<u64>)> {
        let now = Instant::now();
        self.nodes()
            .iter()
            .map(|(&id, node)| {
                (
                    id,
                    (
                        node.status(),
                        node.deadline.saturating_duration_since(now).as_secs(),
                        node.sysop_page
                            .as_ref()
                            .filter(|page| now < page.expires)
                            .map(|page| page.id),
                    ),
                )
            })
            .collect()
    }

    pub(crate) fn sysop_page(&self, id: u16, expires: Instant) -> Option<SysopPage<'_>> {
        let mut nodes = self.nodes();
        let node = nodes.get_mut(&id).filter(|node| node.mode == Mode::Menu)?;
        let (send, answer) = oneshot::channel();
        node.sysop_page = Some(PendingPage {
            id: rand::random(),
            expires,
            send,
        });
        node.enter(Mode::Sysop);
        Some(SysopPage {
            hub: self,
            node: id,
            answer,
        })
    }

    pub(crate) fn answer_sysop_page(
        &self,
        node: u16,
        page: u64,
        request: operator::Request,
    ) -> Result<(), String> {
        let mut nodes = self.nodes();
        let sender =
            nodes
                .get_mut(&node)
                .and_then(|node| {
                    if node.sysop_page.as_ref().is_some_and(|pending| {
                        pending.id == page && Instant::now() < pending.expires
                    }) {
                        node.sysop_page.take()
                    } else {
                        None
                    }
                })
                .ok_or_else(|| format!("no matching pending page on node {node}"))?;
        sender
            .send
            .send(request)
            .map_err(|_| format!("the caller on node {node} is no longer waiting"))
    }

    pub(crate) fn page(&self, from: u16, to: u16) -> Option<Chat<'_>> {
        let mut nodes = self.nodes();
        if from == to || !nodes.get(&to).is_some_and(Node::pageable) {
            return None;
        }
        let source = nodes
            .get_mut(&from)
            .filter(|node| !node.caller.hidden && node.mode == Mode::Menu)?;
        let chat = self.dialogue(from, source, Mode::Waiting(to));
        nodes.get_mut(&to)?.enter(Mode::Paged {
            from,
            announced: false,
        });
        Some(chat)
    }

    pub(crate) fn accept(&self, to: u16) -> Option<Chat<'_>> {
        let mut nodes = self.nodes();
        let Mode::Paged { from, .. } = nodes.get(&to)?.mode else {
            return None;
        };
        nodes.get_mut(&from)?.enter(Mode::Private(to));
        Some(self.dialogue(to, nodes.get_mut(&to)?, Mode::Private(from)))
    }

    pub(crate) fn channel(&self, id: u16, channel: u8) -> Option<Chat<'_>> {
        let mut nodes = self.nodes();
        let node = nodes
            .get_mut(&id)
            .filter(|node| !node.caller.hidden && node.mode == Mode::Menu)?;
        Some(self.dialogue(id, node, Mode::Channel(channel)))
    }

    fn dialogue<'a>(&'a self, id: u16, node: &mut Node, mode: Mode) -> Chat<'a> {
        node.enter(mode);
        Chat {
            hub: self,
            node: id,
            signal: Arc::clone(&node.signal),
        }
    }
}

fn release(nodes: &mut BTreeMap<u16, Node>, mode: Mode) {
    let (peer, next) = match mode {
        Mode::Paged { from, .. } | Mode::Private(from) => (from, Mode::Ended),
        Mode::Waiting(to) => (to, Mode::Menu),
        Mode::Menu | Mode::Channel(_) | Mode::Sysop | Mode::Ended => return,
    };
    if let Some(peer) = nodes.get_mut(&peer) {
        if next == Mode::Ended {
            peer.mode = next;
            peer.signal.notify_one();
        } else {
            peer.enter(next);
        }
    }
}

struct PendingPage {
    id: u64,
    expires: Instant,
    send: oneshot::Sender<operator::Request>,
}

pub(crate) struct SysopPage<'a> {
    hub: &'a ChatHub,
    node: u16,
    pub(crate) answer: oneshot::Receiver<operator::Request>,
}

impl Drop for SysopPage<'_> {
    fn drop(&mut self) {
        if let Some(node) = self.hub.nodes().get_mut(&self.node) {
            node.sysop_page = None;
            node.enter(Mode::Menu);
        }
    }
}

pub(crate) struct Presence<'a> {
    hub: &'a ChatHub,
    node: u16,
    aliases: bool,
    signal: Arc<Notify>,
}

impl Presence<'_> {
    pub(crate) const fn node(&self) -> u16 {
        self.node
    }
    pub(crate) fn enable_console(&self, tap: Arc<crate::snoop::Tap>, operator: operator::Handle) {
        if let Some(node) = self.hub.nodes().get_mut(&self.node) {
            node.snoop = Some(tap);
            node.operator = Some(operator);
        }
    }

    pub(crate) fn update(&self, user: &User, activity: Activity, deadline: Instant) {
        let mut nodes = self.hub.nodes();
        if let Some(node) = nodes.get_mut(&self.node) {
            node.caller = Caller::new(self.node, user, self.aliases, activity);
            node.deadline = deadline;
            if (!node.caller.available || node.caller.hidden)
                && matches!(node.mode, Mode::Paged { .. })
            {
                let previous = node.mode;
                node.enter(Mode::Menu);
                release(&mut nodes, previous);
            }
        }
    }

    pub(crate) async fn page_notice(&self) -> Caller {
        loop {
            if let Some(caller) = self.take_page() {
                return caller;
            }
            self.signal.notified().await;
        }
    }

    fn take_page(&self) -> Option<Caller> {
        let mut nodes = self.hub.nodes();
        let node = nodes.get_mut(&self.node)?;
        let Mode::Paged {
            from,
            announced: false,
        } = node.mode
        else {
            return None;
        };
        node.mode = Mode::Paged {
            from,
            announced: true,
        };
        nodes.get(&from).map(Node::status)
    }
}

impl Drop for Presence<'_> {
    fn drop(&mut self) {
        let mut nodes = self.hub.nodes();
        if let Some(node) = nodes.remove(&self.node) {
            release(&mut nodes, node.mode);
        }
    }
}

pub(crate) enum Update {
    Joined,
    Line(Arc<Line>),
    Ended,
}

pub(crate) struct Chat<'a> {
    hub: &'a ChatHub,
    node: u16,
    signal: Arc<Notify>,
}

impl Chat<'_> {
    pub(crate) async fn next(&self, joined: bool) -> Update {
        loop {
            if let Some(update) = self.poll(joined) {
                return update;
            }
            self.signal.notified().await;
        }
    }

    fn poll(&self, joined: bool) -> Option<Update> {
        let mut nodes = self.hub.nodes();
        let Some(node) = nodes.get_mut(&self.node) else {
            return Some(Update::Ended);
        };
        match node.mode {
            Mode::Waiting(_) => None,
            Mode::Private(_) if !joined => Some(Update::Joined),
            Mode::Private(_) | Mode::Channel(_) => node.lines.pop_front().map(Update::Line),
            Mode::Ended => Some(node.lines.pop_front().map_or(Update::Ended, Update::Line)),
            _ => Some(Update::Ended),
        }
    }

    pub(crate) fn send(&self, text: String) -> bool {
        let mut nodes = self.hub.nodes();
        let Some(source) = nodes.get(&self.node) else {
            return false;
        };
        let mode = source.mode;
        if !matches!(mode, Mode::Private(_) | Mode::Channel(_)) {
            return false;
        }
        let line = Arc::new(Line {
            name: source.caller.name.clone(),
            text,
        });
        let mut delivered = true;
        for peer in nodes
            .values_mut()
            .filter(|node| node.caller.node != self.node && mode.includes(node))
        {
            if peer.lines.len() == MAX_QUEUED_LINES {
                delivered = false;
            } else {
                peer.lines.push_back(Arc::clone(&line));
                peer.signal.notify_one();
            }
        }
        delivered
    }

    pub(crate) fn participants(&self) -> Vec<Caller> {
        let nodes = self.hub.nodes();
        let Some(source) = nodes.get(&self.node) else {
            return Vec::new();
        };
        nodes
            .values()
            .filter(|node| node.caller.node == self.node || source.mode.includes(node))
            .map(Node::status)
            .collect()
    }
}

impl Drop for Chat<'_> {
    fn drop(&mut self) {
        let mut nodes = self.hub.nodes();
        if let Some(node) = nodes.get_mut(&self.node) {
            let previous = node.mode;
            node.enter(Mode::Menu);
            release(&mut nodes, previous);
        }
    }
}
