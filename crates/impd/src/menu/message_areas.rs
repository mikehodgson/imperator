use std::collections::HashMap;

use anyhow::Result;
use imp_config::{
    AreaBarricade, AreaDivision, AreaEntry, FileArea, MenuHotkey, MessageArea, MessageStyleFlag,
};
use imp_core::access::AccessContext;
use imp_paths::SysPath;
use imp_store::{
    Error, messages,
    users::{self, User},
};
use imp_term::Echo;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Menus, Session, access_context,
    change::{ask, rejected, saved},
    encoder,
};

#[derive(Default)]
pub(super) struct Barricades(HashMap<String, Vec<Rule>>);

struct Rule {
    selector: String,
    named: bool,
    grant: String,
}

pub(super) enum Admission<'a> {
    Granted(&'a str),
    Password,
    Denied,
}

impl Barricades {
    pub(super) fn load(
        paths: &SysPath,
        entries: &[AreaEntry<MessageArea>],
        file_entries: &[AreaEntry<FileArea>],
    ) -> Self {
        fn visit_files(entries: &[AreaEntry<FileArea>], load: &mut impl FnMut(&[AreaBarricade])) {
            for entry in entries {
                match entry {
                    AreaEntry::Area(area) => load(&area.barricades),
                    AreaEntry::Division(group) => visit_files(&group.children, load),
                }
            }
        }
        let mut files = HashMap::new();
        let mut load = |gates: &[AreaBarricade]| {
            for gate in gates {
                if files.contains_key(&gate.file) {
                    continue;
                }
                let data = paths
                    .resolve_existing(&gate.file)
                    .map_err(anyhow::Error::from)
                    .and_then(|path| Ok(std::fs::read(path)?));
                match data {
                    Ok(data) => {
                        let text = imp_legacy::text::cp437(&data);
                        let rules = text
                            .lines()
                            .filter_map(|line| {
                                let mut fields = line.split_whitespace();
                                let token = fields.next()?;
                                let (selector, named) = token
                                    .strip_prefix('!')
                                    .map_or((token, false), |s| (s, true));
                                Some(Rule {
                                    selector: selector.to_owned(),
                                    named,
                                    grant: fields.next().unwrap_or_default().to_owned(),
                                })
                            })
                            .collect();
                        files.insert(gate.file.clone(), rules);
                    }
                    Err(error) => {
                        tracing::warn!(path = %gate.file, %error, "cannot load area barricade");
                    }
                }
            }
        };
        visit(entries, &mut |area| load(&area.barricades));
        visit_files(file_entries, &mut load);
        Self(files)
    }

    pub(super) fn check(&self, file: &str, user: &User, password: Option<&str>) -> Admission<'_> {
        let Some(rules) = self.0.get(file) else {
            return Admission::Denied;
        };
        let mut needs_password = false;
        for rule in rules {
            let allowed = if rule.named {
                rule.selector.eq_ignore_ascii_case("ALL")
                    || rule
                        .selector
                        .replace('_', " ")
                        .eq_ignore_ascii_case(&user.name)
                    || user
                        .alias
                        .as_ref()
                        .is_some_and(|alias| rule.selector.eq_ignore_ascii_case(alias))
            } else {
                needs_password = true;
                password.is_some_and(|password| rule.selector.eq_ignore_ascii_case(password))
            };
            if allowed {
                return if rule.grant.eq_ignore_ascii_case("NoAccess") {
                    Admission::Denied
                } else {
                    Admission::Granted(&rule.grant)
                };
            }
        }
        if needs_password && password.is_none() {
            Admission::Password
        } else {
            Admission::Denied
        }
    }
}

pub(super) fn visit(entries: &[AreaEntry<MessageArea>], f: &mut impl FnMut(&MessageArea)) {
    for entry in entries {
        match entry {
            AreaEntry::Area(area) => f(area),
            AreaEntry::Division(division) => visit(&division.children, f),
        }
    }
}

impl Menus {
    fn allows_area(&self, expression: &str, context: &AccessContext) -> bool {
        self.access
            .evaluate(expression, context)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "invalid message-area ACS");
                false
            })
    }

    fn available<'a>(&'a self, user: &User) -> Vec<&'a AreaEntry<MessageArea>> {
        fn collect<'a>(
            system: &Menus,
            entries: &'a [AreaEntry<MessageArea>],
            context: &AccessContext,
            out: &mut Vec<&'a AreaEntry<MessageArea>>,
        ) {
            for entry in entries {
                let expression = match entry {
                    AreaEntry::Area(area) => area.access.as_deref().unwrap_or_default(),
                    AreaEntry::Division(division) => &division.access,
                };
                if system.allows_area(expression, context) {
                    out.push(entry);
                    if let AreaEntry::Division(division) = entry {
                        collect(system, &division.children, context, out);
                    }
                }
            }
        }
        let mut entries = Vec::new();
        collect(self, &self.areas, &access_context(user), &mut entries);
        entries
    }

    pub(super) fn grant(&self, context: &mut AccessContext, specification: &str) -> bool {
        if specification.is_empty() {
            return true;
        }
        let (class, keys) = specification.split_once('/').unwrap_or((specification, ""));
        let Ok(level) = self.access.resolve_level(class) else {
            tracing::warn!(class, "unknown barricade class");
            return false;
        };
        let mut mask = 0;
        for key in keys.bytes() {
            mask |= match key.to_ascii_uppercase() {
                b'1'..=b'8' => 1 << (key - b'1'),
                upper @ b'A'..=b'X' => 1 << (upper - b'A' + 8),
                _ => {
                    tracing::warn!("invalid barricade key");
                    return false;
                }
            };
        }
        context.privilege = level;
        context.keys |= mask;
        true
    }
}

impl Session<'_> {
    pub(super) fn menu_access(&self, user: &User) -> AccessContext {
        let mut context = access_context(user);
        if let Some(level) = self.operator_level {
            context.privilege = level;
        }
        if let Some((name, grant)) = &self.admitted_area
            && let Some(area) = super::find_area(&self.system.areas, name)
            && area.name.eq_ignore_ascii_case(&user.msg_area)
            && area.barricades.first().is_some_and(|gate| {
                self.current
                    .names
                    .iter()
                    .any(|menu| menu.eq_ignore_ascii_case(&gate.menu))
            })
        {
            self.system.grant(&mut context, grant);
        }
        if matches!(self.section, super::Section::File)
            && let Some(area) = self.current_file_area(user)
            && let Some(gate) = area.barricades.first()
            && {
                self.effective_menu(user)
                    .names
                    .iter()
                    .any(|menu| menu.eq_ignore_ascii_case(&gate.menu))
            }
        {
            let grant = self
                .admitted_file_area
                .as_ref()
                .filter(|(name, _)| name.eq_ignore_ascii_case(&area.name))
                .map(|(_, grant)| grant.as_str())
                .or_else(
                    || match self.system.barricades.check(&gate.file, user, None) {
                        Admission::Granted(grant) => Some(grant),
                        Admission::Password | Admission::Denied => None,
                    },
                );
            if let Some(grant) = grant {
                self.system.grant(&mut context, grant);
            }
        }
        context
    }

    pub(super) fn accessible_area(&self, user: &User) -> Option<&MessageArea> {
        let mut areas = self.admissible_areas(user).into_iter();
        if user.msg_area.is_empty() {
            areas.find(|area| !hidden(area) && area.barricades.is_empty())
        } else {
            areas.find(|area| area.name.eq_ignore_ascii_case(&user.msg_area))
        }
    }

    pub(super) fn admissible_areas(&self, user: &User) -> Vec<&MessageArea> {
        self.system
            .available(user)
            .into_iter()
            .filter_map(as_area)
            .filter(|area| self.can_visit(area, user))
            .collect()
    }

    pub(super) fn can_visit(&self, area: &MessageArea, user: &User) -> bool {
        let Some(gate) = area.barricades.first() else {
            return true;
        };
        self.admitted_area
            .as_ref()
            .is_some_and(|(name, _)| *name == area.name)
            || matches!(self.system.barricades.check(&gate.file, user, None), Admission::Granted(grant)
                if self.system.grant(&mut access_context(user), grant))
    }

    pub(super) async fn select_message_area<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        key: Option<MenuHotkey>,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let available = self.system.available(user);
        let mut division = "";
        let mut input = match key {
            Some(MenuHotkey::Char(']')) => "+",
            Some(MenuHotkey::Char('[')) => "-",
            _ => "",
        }
        .to_owned();
        loop {
            if input.is_empty() {
                list(io, &available, division).await?;
                input = ask(
                    &login.displays,
                    io,
                    "Area name or number, [+]/[-], .. for parent, Enter to exit",
                )
                .await?;
                if input.is_empty() {
                    return Ok(());
                }
            }
            match input.as_str() {
                ".." => {
                    division = division.rsplit_once('.').map_or("", |(parent, _)| parent);
                }
                "+" | "-" | "]" | "[" | ">" | "<" => {
                    let mut areas: Vec<_> = available.iter().copied().filter_map(as_area).collect();
                    if matches!(input.as_str(), "-" | "[" | "<") {
                        areas.reverse();
                    }
                    let area = areas
                        .iter()
                        .position(|area| area.name.eq_ignore_ascii_case(&user.msg_area))
                        .map_or(areas.as_slice(), |index| &areas[index + 1..])
                        .iter()
                        .copied()
                        .find(|area| !hidden(area) && self.can_visit(area, user));
                    return self.enter_message_area(login, io, user, area, false).await;
                }
                _ => {
                    let relative = format!("{division}.{input}");
                    let entry = available
                        .iter()
                        .find(|entry| name(entry).eq_ignore_ascii_case(&relative))
                        .or_else(|| {
                            available
                                .iter()
                                .find(|entry| name(entry).eq_ignore_ascii_case(&input))
                        });
                    if let Some(AreaEntry::Division(group)) = entry {
                        division = &group.qualified_name;
                        if !group.display_file.is_empty() {
                            super::show_file(login, io, user, &group.display_file).await?;
                        }
                    } else {
                        return self
                            .enter_message_area(
                                login,
                                io,
                                user,
                                entry.and_then(|entry| as_area(entry)),
                                true,
                            )
                            .await;
                    }
                }
            }
            input.clear();
        }
    }

    async fn enter_message_area<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        area: Option<&MessageArea>,
        prompt: bool,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(area) = area else {
            return rejected(&login.displays, io, "message area is unavailable").await;
        };
        let grant = if let Some(gate) = area.barricades.first() {
            let mut admission = self.system.barricades.check(&gate.file, user, None);
            if prompt && matches!(admission, Admission::Password) {
                let password = area_password(login, io).await?;
                admission = self
                    .system
                    .barricades
                    .check(&gate.file, user, Some(password.trim()));
            }
            let Admission::Granted(grant) = admission else {
                return rejected(&login.displays, io, "message area access denied").await;
            };
            if !self.system.grant(&mut access_context(user), grant) {
                return rejected(&login.displays, io, "message area access denied").await;
            }
            Some((area.name.clone(), grant.to_owned()))
        } else {
            None
        };
        let previous = user.msg_area.clone();
        let tag = area.name.clone();
        let id = user.id;
        let stored = tag.clone();
        login
            .database
            .write_async(move |db| {
                let mut caller = users::get(db, id)?
                    .filter(|caller| !caller.is_deleted())
                    .ok_or(Error::NotFound("active BBS account"))?;
                caller.msg_area.clone_from(&stored);
                messages::ensure_area(db, &stored)?;
                users::update(db, &caller)
            })
            .await?;
        user.msg_area = tag;
        self.admitted_area = grant;
        if previous != user.msg_area {
            self.reader.clear_selection();
            self.message_area_changed(&previous, &user.msg_area);
        }
        saved(&login.displays, io).await
    }

    fn message_area_changed(&self, previous: &str, current: &str) {
        tracing::debug!(
            node = self.node,
            previous,
            current,
            "message area changed (areachg)"
        );
    }
}

pub(super) async fn area_password<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        imp_display::language::StringId::SettingPrompt,
        &[imp_display::language::Param::Text(
            "Area password (Enter cancels)",
        )],
        b"%s: ",
    )
    .await?;
    io.line(Echo::Mask('.')).await
}

fn as_area(entry: &AreaEntry<MessageArea>) -> Option<&MessageArea> {
    if let AreaEntry::Area(area) = entry {
        Some(area)
    } else {
        None
    }
}

fn name(entry: &AreaEntry<MessageArea>) -> &str {
    match entry {
        AreaEntry::Area(area) => &area.name,
        AreaEntry::Division(AreaDivision { qualified_name, .. }) => qualified_name,
    }
}

pub(super) fn hidden(area: &MessageArea) -> bool {
    area.style.flags.contains(&MessageStyleFlag::Hidden)
}

async fn list<R, W>(
    io: &mut LoginIo<R, W>,
    available: &[&AreaEntry<MessageArea>],
    division: &str,
) -> Result<()>
where
    W: AsyncWrite + Unpin + Send,
    R: AsyncRead + Unpin + Send,
{
    for entry in available {
        let tag = name(entry);
        let (parent, local) = tag.rsplit_once('.').unwrap_or(("", tag));
        if !parent.eq_ignore_ascii_case(division) {
            continue;
        }
        let label = match entry {
            AreaEntry::Area(area) if !hidden(area) => {
                area.description.as_deref().unwrap_or_default()
            }
            AreaEntry::Division(group) => &group.description,
            AreaEntry::Area(_) => continue,
        };
        io.write(&encoder(io).encode_text(&format!("{local}  {label}\r\n"))?)
            .await?;
    }
    Ok(())
}
