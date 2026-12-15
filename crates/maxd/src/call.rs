//! Authenticated call limits and elapsed-time accounting.

use std::collections::HashSet;
use std::io;
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicU16, AtomicU32, Ordering},
};
use std::time::Duration;

use anyhow::{Context, Result};
use jiff::{ZonedDateTime, civil::DateTime};
use max_config::{AccessDefinitions, Event, EventFile};
use max_net::ConnectionInfo;
use max_paths::SysPath;
use max_store::callers::{self, CallerData, CallerFlags, Session};
use max_store::users::{self, Stats, User, UserId};
use max_store::{Database, Error};
use tokio::time::Instant;

const EXPIRY_DATE: u8 = 0x01;
const EXPIRY_MINUTES: u8 = 0x02;
const EXPIRY_DEMOTE: u8 = 0x04;
const EXPIRY_HANGUP: u8 = 0x08;

pub(crate) struct CallLimits {
    access: AccessDefinitions,
    events: Vec<Event>,
    active: Mutex<HashSet<UserId>>,
}

impl CallLimits {
    pub(crate) fn load(access: AccessDefinitions, paths: &SysPath, task: u8) -> Result<Self> {
        let name = EventFile::file_name(task);
        let path = paths
            .resolve(&name)
            .with_context(|| format!("invalid {name} path"))?;
        let events = match EventFile::load(&path) {
            Ok(file) => {
                for diagnostic in &file.diagnostics {
                    crate::log_diagnostic(diagnostic);
                }
                file.events
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error).with_context(|| format!("cannot read {name}")),
        };
        Ok(Self {
            access,
            events,
            active: Mutex::default(),
        })
    }

    pub(crate) async fn begin(&self, db: &Database, id: UserId) -> Result<Option<Call<'_>>> {
        let lease = self.reserve(id);
        let Some(lease) = lease else {
            return Ok(None);
        };
        let now = ZonedDateTime::now();
        let today = now.date();
        let Some(user) = db
            .write_async(move |db| {
                let Some(mut user) = users::get(db, id)? else {
                    return Ok(None);
                };
                if user.is_deleted() {
                    return Ok(None);
                }
                if user.last_call_at.is_none_or(|last| last.date() != today) {
                    user.stats.calls_today = 0;
                    user.stats.minutes_today = 0;
                    user.stats.minutes_added_today = 0;
                    user.stats.kb_downloaded_today = 0;
                    user.stats.files_downloaded_today = 0;
                    users::update(db, &user)?;
                }
                Ok(Some(user))
            })
            .await?
        else {
            return Ok(None);
        };
        let starting_stats = user.stats.clone();
        Ok(Some(Call {
            event: next_exit(&self.events, &now)?,
            subscription: subscription_deadline(&user, &now)?,
            user,
            starting_stats,
            activity: Arc::default(),
            login_at: now.datetime(),
            started: Instant::now(),
            record: None,
            expired: false,
            operator_minutes: 0,
            lease,
        }))
    }

    pub(crate) fn yell_window(&self, now: &ZonedDateTime) -> Option<&Event> {
        let weekday = now.date().weekday().to_sunday_zero_offset().unsigned_abs();
        let minute =
            u32::from(now.hour().unsigned_abs()) * 60 + u32::from(now.minute().unsigned_abs());
        self.events
            .iter()
            .find(|event| event.is_yell() && event.is_active(weekday, minute))
    }

    fn reserve(&self, id: UserId) -> Option<CallLease<'_>> {
        // A second node cannot spend the same minutes or call allowance before logoff saves it.
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id)
            .then(|| CallLease { limits: self, id })
    }

    fn class_budget(&self, user: &User, now: DateTime) -> Result<Duration> {
        let class = self
            .access
            .classes
            .iter()
            .filter(|class| class.level <= user.priv_level)
            .max_by_key(|class| class.level);
        let (per_call, daily, calls) = match class {
            Some(class) => (
                class.call_time_minutes,
                class.daily_time_minutes,
                class.calls_per_day,
            ),
            None if self.access.classes.is_empty() => (45, 60, None),
            None => anyhow::bail!(
                "no access class for user {} (level {})",
                user.id,
                user.priv_level
            ),
        };
        let today = user
            .last_call_at
            .is_some_and(|last| last.date() == now.date());
        let (calls_used, minutes_used, credited) = if today {
            (
                user.stats.calls_today,
                user.stats.minutes_today,
                user.stats.minutes_added_today,
            )
        } else {
            (0, 0, 0)
        };
        if calls.is_some_and(|limit| calls_used >= u32::from(limit)) {
            return Ok(Duration::ZERO);
        }
        let remaining = u32::from(daily)
            .saturating_add(credited)
            .saturating_sub(minutes_used);
        Ok(minutes(u32::from(per_call).min(remaining)))
    }
}

struct CallLease<'a> {
    limits: &'a CallLimits,
    id: UserId,
}

impl Drop for CallLease<'_> {
    fn drop(&mut self) {
        self.limits
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boundary {
    Time,
    Event,
    Subscription,
}

pub(crate) struct Call<'a> {
    pub(crate) user: User,
    starting_stats: Stats,
    activity: Arc<CallActivity>,
    pub(crate) login_at: DateTime,
    pub(crate) started: Instant,
    expired: bool,
    operator_minutes: i16,
    record: Option<CallerData>,
    event: Option<Duration>,
    subscription: Option<Duration>,
    lease: CallLease<'a>,
}

#[derive(Default)]
pub(crate) struct CallActivity {
    flags: AtomicU16,
    pages: AtomicU32,
}

impl CallActivity {
    pub(crate) fn flag(&self, flag: CallerFlags) {
        self.flags.fetch_or(flag.bits(), Ordering::Relaxed);
    }

    pub(crate) fn page(&self) {
        self.pages.fetch_add(1, Ordering::Relaxed);
    }
}

impl Call<'_> {
    pub(crate) async fn admit(
        &mut self,
        db: &Database,
        connection: &ConnectionInfo,
        node: u16,
        aliases: bool,
    ) -> Result<()> {
        let name = if aliases {
            self.user.alias.as_deref().unwrap_or(&self.user.name)
        } else {
            &self.user.name
        };
        let mut data = CallerData::new(name, node, self.login_at);
        data.user_id = Some(self.user.id);
        data.city.clone_from(&self.user.city);
        data.logon_priv = self.user.priv_level;
        data.logon_xkeys = self.user.keys;
        data.remote_addr = (connection.transport != max_net::Transport::Local)
            .then(|| connection.peer.to_string());
        data.transport = Some(crate::transport_name(connection.transport).to_ascii_lowercase());
        let session = Session {
            node,
            user_id: data.user_id,
            name: data.name.clone(),
            started_at: data.login_at,
            remote_addr: data.remote_addr.clone(),
            transport: data.transport.clone(),
            activity: "Online".into(),
        };
        db.write_async(move |tx| callers::begin_session(tx, &session))
            .await?;
        self.record = Some(data);
        Ok(())
    }

    pub(crate) fn boundary(&self) -> Result<(Instant, Boundary)> {
        let allowance = self.lease.limits.class_budget(&self.user, self.login_at)?;
        let adjustment = Duration::from_mins(u64::from(self.operator_minutes.unsigned_abs()));
        let allowance = if self.operator_minutes < 0 {
            allowance.saturating_sub(adjustment)
        } else {
            allowance.saturating_add(adjustment)
        };
        let mut limit = (allowance, Boundary::Time);
        if let Some(event) = self.event.filter(|event| *event <= limit.0) {
            limit = (event, Boundary::Event);
        }
        if let Some(expiry) = self.subscription.filter(|expiry| *expiry <= limit.0) {
            limit = (expiry, Boundary::Subscription);
        }
        Ok((self.started + limit.0, limit.1))
    }

    pub(crate) fn adjust_time(&mut self, minutes: i16) {
        self.operator_minutes = self
            .operator_minutes
            .saturating_add(minutes)
            .clamp(-1440, 1440);
    }

    pub(crate) fn already_expired(&self) -> bool {
        self.subscription == Some(Duration::ZERO)
    }

    pub(crate) fn activity(&self) -> Arc<CallActivity> {
        Arc::clone(&self.activity)
    }

    pub(crate) async fn expire(&mut self, db: &Database) -> Result<bool> {
        let id = self.user.id;
        let previous = self.user.expiry.clone();
        let now = ZonedDateTime::now().datetime();
        let updated = db
            .write_async(move |tx| {
                let Some(mut user) = users::get(tx, id)? else {
                    return Ok(None);
                };
                if user.is_deleted() || user.expiry != previous {
                    return Ok(None);
                }
                let flags = user.expiry.flags;
                if flags & EXPIRY_DEMOTE != 0 {
                    user.priv_level = user.expiry.priv_level.ok_or_else(|| Error::Invalid {
                        field: "expiry privilege",
                        reason: format!("user {id} has no demotion level"),
                    })?;
                }
                if flags & EXPIRY_HANGUP != 0 {
                    user.deleted_at = Some(now);
                }
                user.expiry.flags &=
                    !(EXPIRY_DATE | EXPIRY_MINUTES | EXPIRY_DEMOTE | EXPIRY_HANGUP);
                user.expiry.minutes = 0;
                user.expiry.date = None;
                users::update(tx, &user)?;
                Ok(Some(user))
            })
            .await?;
        self.subscription = None;
        self.expired = true;
        let Some(user) = updated else {
            tracing::warn!(
                user = id,
                "account changed before subscription expiry could be applied"
            );
            return Ok(false);
        };
        self.user = user;
        Ok(!self.user.is_deleted())
    }

    pub(crate) async fn finish(&mut self, db: &Database, flags: CallerFlags) -> Result<()> {
        let Some(mut data) = self.record.take() else {
            return Ok(());
        };
        let id = self.user.id;
        let login_at = self.login_at;
        let expiry = self.user.expiry.clone();
        let elapsed_minutes =
            u32::try_from(self.started.elapsed().as_secs() / 60).unwrap_or(u32::MAX);
        data.logoff_at = Some(ZonedDateTime::now().datetime());
        data.logoff_priv = self.user.priv_level;
        data.logoff_xkeys = self.user.keys;
        data.flags = CallerFlags::LOGON | flags;
        data.flags |= CallerFlags(self.activity.flags.load(Ordering::Relaxed));
        data.paged = self.activity.pages.load(Ordering::Relaxed);
        data.files_up = self
            .user
            .stats
            .files_uploaded
            .saturating_sub(self.starting_stats.files_uploaded);
        data.files_down = self
            .user
            .stats
            .files_downloaded
            .saturating_sub(self.starting_stats.files_downloaded);
        data.kb_up = self
            .user
            .stats
            .kb_uploaded
            .saturating_sub(self.starting_stats.kb_uploaded);
        data.kb_down = self
            .user
            .stats
            .kb_downloaded
            .saturating_sub(self.starting_stats.kb_downloaded);
        if self.expired {
            data.flags |= CallerFlags::EXPIRED;
        }
        db.write_async(move |tx| {
            if let Some(mut user) = users::get(tx, id)? {
                if user
                    .last_call_at
                    .is_none_or(|last| last.date() != login_at.date())
                {
                    user.stats.calls_today = 0;
                    user.stats.minutes_today = 0;
                }
                user.stats.times_called = user.stats.times_called.saturating_add(1);
                user.stats.calls_today = user.stats.calls_today.saturating_add(1);
                user.stats.minutes_today = user.stats.minutes_today.saturating_add(elapsed_minutes);
                user.last_call_at = Some(login_at);
                if user.expiry == expiry && expiry.flags & EXPIRY_MINUTES != 0 {
                    user.expiry.minutes = expiry.minutes.saturating_sub(elapsed_minutes);
                }
                data.calls = user.stats.times_called;
                users::update(tx, &user)?;
            } else {
                data.user_id = None;
            }
            callers::record(tx, &data)?;
            callers::count_call(tx, data.node, &data.name, login_at)?;
            callers::end_session(tx, data.node)?;
            Ok(())
        })
        .await?;
        Ok(())
    }
}

fn minutes(minutes: u32) -> Duration {
    Duration::from_mins(u64::from(minutes))
}

fn subscription_deadline(user: &User, now: &ZonedDateTime) -> Result<Option<Duration>> {
    let expiry = &user.expiry;
    let mut limit = (expiry.flags & EXPIRY_MINUTES != 0).then(|| minutes(expiry.minutes));
    if expiry.flags & EXPIRY_DATE != 0 {
        let date = expiry
            .date
            .with_context(|| format!("user {} has no expiry date", user.id))?;
        let at = date.to_zoned_datetime(now.time_zone().clone())?;
        let time_left = Duration::try_from(now.duration_until(&at)).unwrap_or(Duration::ZERO);
        limit = Some(limit.map_or(time_left, |remaining| remaining.min(time_left)));
    }
    Ok(limit)
}

fn next_exit(events: &[Event], now: &ZonedDateTime) -> Result<Option<Duration>> {
    for date in now.date().series(jiff::Span::new().days(1)).take(8) {
        let weekday = date.weekday().to_sunday_zero_offset().unsigned_abs();
        let mut first = None;
        for event in events.iter().filter(|event| {
            event.exit_errorlevel.is_some() && !event.is_yell() && event.on_day(weekday)
        }) {
            let (Ok(hour @ 0..=23), Ok(minute @ 0..=59)) = (
                i8::try_from(event.start.hour),
                i8::try_from(event.start.minute),
            ) else {
                continue;
            };
            let at = date
                .at(hour, minute, 0, 0)
                .to_zoned_datetime(now.time_zone().clone())?;
            if at >= *now {
                let until = Duration::try_from(now.duration_until(&at))?;
                first = Some(first.map_or(until, |existing: Duration| existing.min(until)));
            }
        }
        if first.is_some() {
            return Ok(first);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use max_store::password::PasswordHash;
    use std::path::Path;

    #[test]
    fn next_exit_crosses_midnight_and_ignores_yell_and_past_events() {
        let now = "2026-07-12T23:59:30+00:00[UTC]".parse().unwrap();
        let file = EventFile::parse(
            b"Event sun 00:01 exit=8\nEvent mon 00:00 00:30 bells=4\n\
              Event mon 03:00 exit=1\nEvent mon 00:01 exit=2\n",
            Path::new("events00.bbs"),
        );
        assert_eq!(
            next_exit(&file.events, &now).unwrap(),
            Some(Duration::from_secs(90))
        );
    }

    #[test]
    fn yell_uses_the_first_active_window_with_an_exclusive_end() {
        let file = EventFile::parse(
            b"Event All 10:00 12:00 exit=2\n\
              Event Sun 10:00 11:00 bells=1\n\
              Event Sun 10:00 12:00 bells=2\n",
            Path::new("events00.bbs"),
        );
        let limits = CallLimits {
            access: AccessDefinitions::default(),
            events: file.events,
            active: Mutex::default(),
        };
        for (now, bells) in [
            ("2026-07-12T09:59:59+00:00[UTC]", None),
            ("2026-07-12T10:00:00+00:00[UTC]", Some(1)),
            ("2026-07-12T11:00:00+00:00[UTC]", Some(2)),
            ("2026-07-12T12:00:00+00:00[UTC]", None),
            ("2026-07-13T10:00:00+00:00[UTC]", None),
        ] {
            let now = now.parse().unwrap();
            assert_eq!(
                limits.yell_window(&now).and_then(|event| event.bells),
                bells
            );
        }
    }

    #[test]
    fn class_caps_and_daily_credits_apply_only_to_the_call_day() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("max.ctl");
        std::fs::write(
            &path,
            "Access Normal\n Level 10\n Time 15\n Cume 20\n Calls 2\nEnd Access\n",
        )
        .unwrap();
        let (config, _) = max_config::SystemConfig::load(&path).unwrap();
        let limits = CallLimits {
            access: AccessDefinitions::parse(&config).unwrap(),
            events: Vec::new(),
            active: Mutex::default(),
        };
        let now = "2026-07-12T10:00:00".parse().unwrap();
        let mut user = User::new("Caller", PasswordHash::LegacyMd5([0; 16]), now);
        user.priv_level = 11;
        user.last_call_at = Some(now);
        user.stats.calls_today = 1;
        user.stats.minutes_today = 18;
        user.stats.minutes_added_today = 1;
        assert_eq!(limits.class_budget(&user, now).unwrap(), minutes(3));
        user.stats.calls_today = 2;
        assert_eq!(limits.class_budget(&user, now).unwrap(), Duration::ZERO);
        assert_eq!(
            limits.class_budget(&user, now.tomorrow().unwrap()).unwrap(),
            minutes(15)
        );
        let lease = limits.reserve(user.id).unwrap();
        assert!(limits.reserve(user.id).is_none());
        drop(lease);
        assert!(limits.reserve(user.id).is_some());
    }

    #[test]
    fn earliest_subscription_limit_wins() {
        let now: ZonedDateTime = "2026-07-12T23:59:30+00:00[UTC]".parse().unwrap();
        let mut user = User::new("Caller", PasswordHash::LegacyMd5([0; 16]), now.datetime());
        user.expiry.flags = EXPIRY_DATE | EXPIRY_MINUTES;
        user.expiry.date = Some("2026-07-13T00:00:00".parse().unwrap());
        user.expiry.minutes = 5;
        assert_eq!(
            subscription_deadline(&user, &now).unwrap(),
            Some(Duration::from_secs(30))
        );
        user.expiry.flags = EXPIRY_MINUTES;
        assert_eq!(
            subscription_deadline(&user, &now).unwrap(),
            Some(minutes(5))
        );
        user.expiry.minutes = 0;
        assert_eq!(
            subscription_deadline(&user, &now).unwrap(),
            Some(Duration::ZERO)
        );
    }

    #[tokio::test]
    async fn expired_subscription_demotes_the_account_without_deleting_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("max.db")).unwrap();
        let limits = CallLimits {
            access: AccessDefinitions::default(),
            events: Vec::new(),
            active: Mutex::default(),
        };
        let mut user = User::new(
            "Caller",
            PasswordHash::LegacyMd5([0; 16]),
            "2026-07-12T10:00:00".parse().unwrap(),
        );
        user.priv_level = 50;
        user.expiry.flags = EXPIRY_DEMOTE | EXPIRY_MINUTES;
        user.expiry.priv_level = Some(10);
        let id = db.write(|tx| users::insert(tx, &user)).unwrap();
        let mut call = limits.begin(&db, id).await.unwrap().unwrap();
        assert!(call.already_expired());
        assert!(call.expire(&db).await.unwrap());
        assert_eq!(call.boundary().unwrap().1, Boundary::Time);
        let stored = db.read(|tx| users::get(tx, id)).unwrap().unwrap();
        assert_eq!(stored.priv_level, 10);
        assert!(!stored.is_deleted());
        assert_eq!(stored.expiry.flags, 0);
    }
}
