use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use max_store::users::User;
use tokio::sync::Notify;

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
            available: !user.flags.chat_unavailable && !matches!(activity, Activity::Transfer),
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
    Ended,
}

struct Node {
    caller: Caller,
    mode: Mode,
    signal: Arc<Notify>,
    lines: VecDeque<Line>,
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
        if matches!(self.mode, Mode::Waiting(_) | Mode::Private(_)) {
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
    ) -> Presence<'_> {
        let signal = Arc::new(Notify::new());
        self.nodes().insert(
            node,
            Node {
                caller: Caller::new(node, user, aliases, activity),
                mode: Mode::Menu,
                signal: Arc::clone(&signal),
                lines: VecDeque::new(),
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
        Mode::Menu | Mode::Ended => return,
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

pub(crate) struct Presence<'a> {
    hub: &'a ChatHub,
    node: u16,
    aliases: bool,
    signal: Arc<Notify>,
}

impl Presence<'_> {
    pub(crate) fn update(&self, user: &User, activity: Activity) {
        let mut nodes = self.hub.nodes();
        if let Some(node) = nodes.get_mut(&self.node) {
            node.caller = Caller::new(self.node, user, self.aliases, activity);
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
    Line(Line),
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
            Mode::Private(_) => node.lines.pop_front().map(Update::Line),
            Mode::Ended => Some(node.lines.pop_front().map_or(Update::Ended, Update::Line)),
            _ => Some(Update::Ended),
        }
    }

    pub(crate) fn send(&self, text: String) -> bool {
        let mut nodes = self.hub.nodes();
        let Some(source) = nodes.get(&self.node) else {
            return false;
        };
        let Mode::Private(to) = source.mode else {
            return false;
        };
        let name = source.caller.name.clone();
        let Some(peer) = nodes
            .get_mut(&to)
            .filter(|node| node.lines.len() < MAX_QUEUED_LINES)
        else {
            return false;
        };
        peer.lines.push_back(Line { name, text });
        peer.signal.notify_one();
        true
    }

    pub(crate) fn participants(&self) -> Vec<Caller> {
        let nodes = self.hub.nodes();
        let Some(source) = nodes.get(&self.node) else {
            return Vec::new();
        };
        let mut callers = vec![source.status()];
        if let Mode::Private(peer) = source.mode
            && let Some(peer) = nodes.get(&peer)
        {
            callers.push(peer.status());
        }
        callers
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
