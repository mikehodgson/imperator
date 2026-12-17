//! Task event files and their local-calendar occurrences.

use std::{
    io,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context, Result};
use imp_config::{Event, EventAction, EventFile, EventTime};
use imp_paths::SysPath;
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use tokio::{
    sync::{RwLock, RwLockReadGuard},
    time::Instant,
};

#[derive(Default)]
pub(crate) struct Schedule {
    events: Vec<Event>,
    actions: Vec<EventAction>,
    loaded_at: Option<Timestamp>,
    checked: Mutex<Option<Timestamp>>,
    pub(crate) callers: RwLock<()>,
}

pub(crate) struct Occurrence<'a> {
    pub(crate) index: usize,
    pub(crate) day: Date,
    pub(crate) action: &'a EventAction,
    pub(crate) start: Timestamp,
    pub(crate) end: Option<Timestamp>,
}

impl Occurrence<'_> {
    pub(crate) fn active(&self, now: Timestamp) -> bool {
        self.start <= now && self.end.is_some_and(|end| now < end)
    }
}

pub(crate) struct Admission<'a> {
    _guard: RwLockReadGuard<'a, ()>,
    pub(crate) deadline: Option<Instant>,
}

impl Schedule {
    pub(crate) fn load(paths: &SysPath, task: u8, actions: &[EventAction]) -> Result<Self> {
        let name = EventFile::file_name(task);
        let path = paths
            .resolve(&name)
            .with_context(|| format!("invalid {name} path"))?;
        let file = match EventFile::load(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => EventFile::default(),
            Err(error) => return Err(error).with_context(|| format!("cannot read {name}")),
        };
        for diagnostic in &file.diagnostics {
            crate::log_diagnostic(diagnostic);
        }
        for event in &file.events {
            if let Some(number) = event.exit_errorlevel.filter(|number| *number != 0)
                && !actions.iter().any(|action| action.errorlevel == number)
            {
                tracing::warn!(location = %event.location, number, "scheduled errorlevel has no Event Action mapping");
            }
        }
        Ok(Self {
            events: file.events,
            actions: actions.to_vec(),
            loaded_at: Some(Timestamp::now()),
            ..Self::default()
        })
    }

    pub(crate) fn enabled(&self) -> bool {
        !self.events.is_empty() && !self.actions.is_empty()
    }

    pub(crate) fn admit(&self) -> Result<Option<Admission<'_>>> {
        let started = Instant::now();
        self.admit_at(&ZonedDateTime::now(), started)
    }

    fn admit_at(&self, now: &ZonedDateTime, started: Instant) -> Result<Option<Admission<'_>>> {
        let Ok(guard) = self.callers.try_read() else {
            return Ok(None);
        };
        let limit = self.exclusive_limit(now)?;
        if limit == Some(Duration::ZERO)
            || (self.actions.iter().any(|action| action.exclusive)
                && self.due(now)?.iter().any(|job| job.action.exclusive))
        {
            return Ok(None);
        }
        Ok(Some(Admission {
            _guard: guard,
            deadline: limit.map(|remaining| started + remaining),
        }))
    }

    pub(crate) fn finish_scan(&self, now: Timestamp) {
        *self.checked.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
    }

    pub(crate) fn due(&self, now: &ZonedDateTime) -> Result<Vec<Occurrence<'_>>> {
        let checked = *self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        let at = now.timestamp();
        let mut jobs = Vec::new();
        // Include yesterday for a scan crossing midnight (or a DST shift at midnight).
        for day in [now.date().yesterday()?, now.date()] {
            jobs.extend(
                self.on_day(day, now.time_zone())?
                    .into_iter()
                    .filter(|job| {
                        job.start <= at
                            && checked.map_or_else(
                                || {
                                    let loaded = self.loaded_at.unwrap_or(at);
                                    job.start >= loaded || job.active(loaded) || job.active(at)
                                },
                                |last| last < job.start,
                            )
                    }),
            );
        }
        jobs.sort_unstable_by_key(|job| (job.start, job.day, job.index));
        Ok(jobs)
    }

    pub(crate) fn yell_window(&self, now: &ZonedDateTime) -> Option<&Event> {
        let weekday = now.date().weekday().to_sunday_zero_offset().unsigned_abs();
        let minute =
            u32::from(now.hour().unsigned_abs()) * 60 + u32::from(now.minute().unsigned_abs());
        self.events
            .iter()
            .find(|event| event.is_yell() && event.is_active(weekday, minute))
    }

    pub(crate) fn on_day(&self, date: Date, zone: &TimeZone) -> Result<Vec<Occurrence<'_>>> {
        let weekday = date.weekday().to_sunday_zero_offset().unsigned_abs();
        let mut jobs = Vec::new();
        for event in self.events.iter().filter(|event| event.on_day(weekday)) {
            let Some(action) = event.exit_errorlevel.and_then(|number| {
                self.actions
                    .iter()
                    .find(|action| action.errorlevel == number)
            }) else {
                continue;
            };
            if !valid_time(event.start) {
                continue; // The parser already reports the invalid time.
            }
            let start = at(date, event.start, zone)?;
            let end = if event.end > event.start
                && (valid_time(event.end) || (event.end.hour == 24 && event.end.minute == 0))
            {
                Some(at(date, event.end, zone)?).filter(|end| *end > start)
            } else {
                None
            };
            jobs.push(Occurrence {
                index: event.number,
                day: date,
                action,
                start,
                end,
            });
        }
        jobs.sort_unstable_by_key(|job| (job.start, job.index));
        Ok(jobs)
    }

    /// Time until the next exclusive event, or zero during an active window.
    /// The caller supplies the wall-clock observation; call timers use monotonic time.
    pub(crate) fn exclusive_limit(&self, now: &ZonedDateTime) -> Result<Option<Duration>> {
        if !self.actions.iter().any(|action| action.exclusive) {
            return Ok(None);
        }
        let timestamp = now.timestamp();
        if self
            .on_day(now.date().yesterday()?, now.time_zone())?
            .iter()
            .any(|job| job.action.exclusive && job.active(timestamp))
        {
            return Ok(Some(Duration::ZERO));
        }
        for date in now.date().series(jiff::Span::new().days(1)).take(8) {
            let jobs = self.on_day(date, now.time_zone())?;
            if jobs
                .iter()
                .any(|job| job.action.exclusive && job.active(timestamp))
            {
                return Ok(Some(Duration::ZERO));
            }
            if let Some(job) = jobs
                .iter()
                .find(|job| job.action.exclusive && job.start >= timestamp)
            {
                return Ok(Some(Duration::try_from(
                    timestamp.duration_until(job.start),
                )?));
            }
        }
        Ok(None)
    }
}

const fn valid_time(time: EventTime) -> bool {
    time.hour < 24 && time.minute < 60
}

fn at(date: Date, time: EventTime, zone: &TimeZone) -> Result<Timestamp> {
    let local = if time.hour == 24 {
        date.tomorrow()?.at(0, 0, 0, 0)
    } else {
        date.at(i8::try_from(time.hour)?, i8::try_from(time.minute)?, 0, 0)
    };
    Ok(local.to_zoned_datetime(zone.clone())?.timestamp())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::path::Path;

    use imp_config::EventActionKind;

    use super::*;

    fn schedule(input: &str) -> Schedule {
        let file = EventFile::parse(input.as_bytes(), Path::new("events00.bbs"));
        let actions = [1, 2, 3].map(|errorlevel| EventAction {
            errorlevel,
            name: format!("job-{errorlevel}"),
            exclusive: errorlevel != 3,
            kind: EventActionKind::Maintenance,
        });
        Schedule {
            events: file.events,
            actions: actions.to_vec(),
            ..Schedule::default()
        }
    }

    #[test]
    fn caller_limit_uses_earliest_exclusive_window_without_counting_shared_or_unmapped_events() {
        let schedule = schedule(
            "Event Sun 00:01 exit=1\nEvent Mon 00:00 00:30 bells=4\n\
             Event Mon 00:00 exit=3\nEvent Mon 00:00 exit=99\n\
             Event Mon 03:00 exit=1\nEvent Mon 00:01 00:30 exit=2\n",
        );
        for (now, remaining) in [
            ("2026-07-12T23:59:30+00:00[UTC]", 90),
            ("2026-07-13T00:01:00+00:00[UTC]", 0),
            ("2026-07-13T00:29:59+00:00[UTC]", 0),
            ("2026-07-13T00:30:00+00:00[UTC]", 9_000),
        ] {
            let now = now.parse().unwrap(); // Inject the clock observation.
            assert_eq!(
                schedule.exclusive_limit(&now).unwrap(),
                Some(Duration::from_secs(remaining))
            );
        }
    }

    #[test]
    fn equal_starts_use_file_order_and_dst_does_not_duplicate_a_job() {
        let schedule =
            schedule("Event All 03:00 exit=1\nEvent All 01:30 exit=2\nEvent All 01:30 exit=1");
        let now: ZonedDateTime = "2026-11-01T00:00-04:00[America/New_York]".parse().unwrap();
        let jobs = schedule.on_day(now.date(), now.time_zone()).unwrap();
        assert_eq!(
            jobs.iter().map(|job| job.index).collect::<Vec<_>>(),
            [1, 2, 0]
        );
        let first = "2026-11-01T05:30:00Z".parse::<Timestamp>().unwrap();
        assert_eq!(jobs[0].start, first);
        assert_eq!(jobs[1].start, first);
    }

    #[test]
    fn spring_gap_shifts_the_start_and_a_24_hour_end_spans_to_midnight() {
        let schedule = schedule("Event Sun 02:15 24:00 exit=1");
        let now: ZonedDateTime = "2026-03-08T01:45-05:00[America/New_York]".parse().unwrap();
        assert_eq!(
            schedule.exclusive_limit(&now).unwrap(),
            Some(Duration::from_mins(30))
        );
        let jobs = schedule.on_day(now.date(), now.time_zone()).unwrap();
        assert_eq!(
            jobs[0].end.unwrap(),
            "2026-03-09T04:00Z".parse::<Timestamp>().unwrap()
        );
        assert!(jobs[0].active("2026-03-09T03:59:59Z".parse().unwrap()));
        assert!(!jobs[0].active(jobs[0].end.unwrap()));
    }

    #[test]
    fn startup_catches_only_active_windows_and_running_schedule_catches_crossed_points() {
        let schedule = schedule(
            "Event All 00:00 exit=1\nEvent All 00:00 02:00 exit=2\n\
             Event Sun 23:59 exit=1\nEvent Mon 01:01 exit=3",
        );
        let now: ZonedDateTime = "2026-07-13T01:00+00:00[UTC]".parse().unwrap();
        let jobs = schedule.due(&now).unwrap();
        assert_eq!(jobs.iter().map(|job| job.index).collect::<Vec<_>>(), [1]);
        schedule.finish_scan(now.timestamp());
        let later = "2026-07-13T01:01:01+00:00[UTC]".parse().unwrap();
        let jobs = schedule.due(&later).unwrap();
        assert_eq!(jobs.iter().map(|job| job.index).collect::<Vec<_>>(), [3]);

        let earlier: ZonedDateTime = "2026-07-12T23:58+00:00[UTC]".parse().unwrap();
        schedule.finish_scan(earlier.timestamp());
        let midnight = "2026-07-13T00:00:01+00:00[UTC]".parse().unwrap();
        let jobs = schedule.due(&midnight).unwrap();
        assert_eq!(
            jobs.iter().map(|job| job.index).collect::<Vec<_>>(),
            [2, 0, 1]
        );
        assert_eq!(jobs[0].day, earlier.date());
    }

    #[tokio::test]
    async fn exclusive_point_closes_admission_before_execution_and_drains_callers() {
        let schedule = schedule("Event All 01:00 exit=1");
        let before: ZonedDateTime = "2026-07-13T00:59:50+00:00[UTC]".parse().unwrap();
        let after: ZonedDateTime = "2026-07-13T01:00:01+00:00[UTC]".parse().unwrap();
        let started = Instant::now();
        schedule.finish_scan(before.timestamp());
        let current = schedule.admit_at(&before, started).unwrap().unwrap();
        assert_eq!(current.deadline, Some(started + Duration::from_secs(10)));
        assert!(schedule.admit_at(&after, started).unwrap().is_none());
        assert!(schedule.callers.try_write().is_err());
        drop(current);
        let exclusive = schedule.callers.write().await;
        schedule.finish_scan(after.timestamp());
        assert!(schedule.admit_at(&after, started).unwrap().is_none());
        drop(exclusive);
        assert!(schedule.admit_at(&after, started).unwrap().is_some());
    }

    #[test]
    fn yell_uses_the_first_active_window_with_an_exclusive_end() {
        let schedule = schedule(
            "Event All 10:00 12:00 exit=2\n\
             Event Sun 10:00 11:00 bells=1\n\
             Event Sun 10:00 12:00 bells=2\n",
        );
        for (now, bells) in [
            ("2026-07-12T09:59:59+00:00[UTC]", None),
            ("2026-07-12T10:00:00+00:00[UTC]", Some(1)),
            ("2026-07-12T11:00:00+00:00[UTC]", Some(2)),
            ("2026-07-12T12:00:00+00:00[UTC]", None),
            ("2026-07-13T10:00:00+00:00[UTC]", None),
        ] {
            let now = now.parse().unwrap();
            assert_eq!(
                schedule.yell_window(&now).and_then(|event| event.bells),
                bells
            );
        }
    }
}
