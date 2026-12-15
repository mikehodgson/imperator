use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use max_store::users::User;

#[derive(Clone, Copy)]
pub(crate) enum Activity {
    Menu,
    Messages,
    Files,
    Transfer,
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

#[derive(Default)]
pub(crate) struct ChatHub(Mutex<BTreeMap<u16, Caller>>);

impl ChatHub {
    fn callers(&self) -> MutexGuard<'_, BTreeMap<u16, Caller>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn join(
        &self,
        node: u16,
        user: &User,
        aliases: bool,
        activity: Activity,
    ) -> Presence<'_> {
        self.callers()
            .insert(node, Caller::new(node, user, aliases, activity));
        Presence {
            hub: self,
            node,
            aliases,
        }
    }

    pub(crate) fn visible(&self) -> Vec<Caller> {
        self.callers()
            .values()
            .filter(|caller| !caller.hidden)
            .cloned()
            .collect()
    }
}

pub(crate) struct Presence<'a> {
    hub: &'a ChatHub,
    node: u16,
    aliases: bool,
}

impl Presence<'_> {
    pub(crate) fn update(&self, user: &User, activity: Activity) {
        if let Some(caller) = self.hub.callers().get_mut(&self.node) {
            *caller = Caller::new(self.node, user, self.aliases, activity);
        }
    }
}

impl Drop for Presence<'_> {
    fn drop(&mut self) {
        self.hub.callers().remove(&self.node);
    }
}
