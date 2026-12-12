//! Dev-only verifier for an authentic Maximus 3.01 install running under `DOSBox`.
//!
//! It reads the files the original SILT, FB and MAX wrote and checks them against v4's
//! configuration parsers and the layouts in `docs/v3-reference/`. The lab procedure is in
//! `scripts/v3-lab/README.md`. Nothing here is used at runtime.

mod layout;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow, ensure};
use clap::Parser;
use max_config::{
    AccessClass as ParsedClass, AccessDefinitions, AreaDefinitions, AreaEntry, MaxCtlSettings,
    MessageArea, MessageBaseFormat, SystemConfig, SystemPath,
};
use max_core::access::{AccessClass, AccessContext, AccessEvaluator};
use max_paths::{PathRemap, SysPath};

use layout::{
    SquishBase, USER_LEN, UserRecord, check_callers, check_squish, check_stats, check_users,
    cstring, decode, field, record_differences, slice, stamp_at, u16_at, u32_at, usize_at,
};

/// Check the data files written by a Maximus 3.01 `DOSBox` lab.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// The installed system directory (the lab's `C:\MAX`).
    root: PathBuf,
    /// The DOS path the system was installed at; it is remapped onto ROOT.
    #[arg(long, default_value = r"C:\MAX")]
    dos_root: String,
}

struct Lab {
    resolver: SysPath,
}

impl Lab {
    fn path(&self, name: &str) -> Option<PathBuf> {
        self.resolver.resolve_existing(name).ok()
    }

    fn read(&self, name: &str) -> Result<Vec<u8>> {
        let path = self
            .resolver
            .resolve_existing(name)
            .with_context(|| format!("resolving {name}"))?;
        fs::read(&path).with_context(|| format!("reading {}", path.display()))
    }

    fn read_optional(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.path(name)
            .map(|path| fs::read(&path).with_context(|| format!("reading {}", path.display())))
            .transpose()
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut resolver = SysPath::new(&cli.root)?;
    resolver.add_remap(PathRemap::new(&cli.dos_root, &cli.root));
    let lab = Lab { resolver };

    let entry = lab.resolver.resolve_existing("max.ctl")?;
    let (config, warnings) = SystemConfig::load_with_resolver(entry, &lab.resolver)?;
    let areas = AreaDefinitions::parse(&config)?;
    let access = AccessDefinitions::parse(&config)?;
    let settings = MaxCtlSettings::parse(&config)?;
    ensure!(
        access.diagnostics.is_empty(),
        "access.ctl diagnostics: {:?}",
        access.diagnostics
    );
    ensure!(
        areas.diagnostics.is_empty(),
        "area diagnostics: {:?}",
        areas.diagnostics
    );
    let (_, misc) = settings
        .system
        .paths
        .iter()
        .find(|(kind, _)| *kind == SystemPath::Misc)
        .ok_or_else(|| anyhow!("max.ctl has no Path Misc"))?;
    ensure!(
        lab.resolver.resolve_existing(misc)?.is_dir(),
        "Path Misc is not a directory"
    );
    let message_areas = flatten(&areas.message);
    println!(
        "Installed .CTL: {} files, {} access classes, {} message areas, {} file areas; {} loader and {} settings diagnostics",
        config.files.len(),
        access.classes.len(),
        message_areas.len(),
        areas.file.len(),
        warnings.len(),
        settings.diagnostics.len(),
    );

    check_access_dat(&lab.read("ACCESS.DAT")?, &access)?;
    check_file_base(&lab)?;
    let users = lab.read_optional("USER.BBS")?.unwrap_or_default();
    let index = lab.read_optional("USER.IDX")?.unwrap_or_default();
    let user_records = check_user_classes(&users, &index, &access)?;
    check_squish_areas(&lab, &message_areas, &user_records)?;
    check_session_files(&lab, &users)?;
    Ok(())
}

/// Checks `USER.BBS`/`USER.IDX` and that every privilege names an access class.
fn check_user_classes(
    users: &[u8],
    index: &[u8],
    access: &AccessDefinitions,
) -> Result<Vec<UserRecord>> {
    let user_records = check_users(users, index)?;
    let evaluator = AccessEvaluator::new(
        access
            .classes
            .iter()
            .map(|class| AccessClass {
                name: class.name.clone(),
                aliases: class.alias.iter().cloned().collect(),
                level: class.level,
            })
            .collect(),
    );
    for user in &user_records {
        let class = access
            .classes
            .iter()
            .find(|class| class.level == user.privilege)
            .ok_or_else(|| anyhow!("{}: privilege {} has no class", user.name, user.privilege))?;
        let context = AccessContext {
            privilege: user.privilege,
            real_privilege: user.privilege,
            keys: user.keys,
            name: user.name.clone(),
            alias: user.alias.clone(),
        };
        ensure!(evaluator.evaluate(&format!("={}", class.name), &context)?);
        ensure!(evaluator.evaluate("Transient", &context)?);
        println!(
            "USER.BBS record {}: {}, level {} ({}), first call {}{}",
            user.slot,
            user.name,
            user.privilege,
            class.name,
            user.first_call
                .map_or_else(|| "unset".to_owned(), |t| t.to_string()),
            if user.deleted { ", deleted" } else { "" },
        );
    }
    Ok(user_records)
}

/// Walks every Squish message area declared in the area control files.
fn check_squish_areas(lab: &Lab, areas: &[&MessageArea], users: &[UserRecord]) -> Result<()> {
    let mut squish_messages = 0;
    for area in areas
        .iter()
        .filter(|area| area.style.format == MessageBaseFormat::Squish)
    {
        let path = area
            .path
            .as_deref()
            .ok_or_else(|| anyhow!("area {} has no Path", area.name))?;
        let base = check_squish(
            &lab.read(&format!("{path}.SQD"))?,
            &lab.read(&format!("{path}.SQI"))?,
            &lab.read_optional(&format!("{path}.SQL"))?
                .unwrap_or_default(),
        )
        .with_context(|| format!("Squish area {}", area.name))?;
        if let Some(limit) = area.renum.max_messages {
            ensure!(
                base.max_msg == limit,
                "area {}: header max_msg {} but Renum Max {limit}",
                area.name,
                base.max_msg
            );
        }
        println!(
            "Squish {}: {} messages, {} free frames, next UID {}",
            area.name,
            base.messages.len(),
            base.free_frames,
            base.next_uid
        );
        report_messages(&area.name, &base)?;
        for (slot, &uid) in base
            .last_read
            .iter()
            .enumerate()
            .filter(|(_, uid)| **uid != 0)
        {
            let user = users
                .get(slot)
                .ok_or_else(|| anyhow!("{}.SQL slot {slot} has no user", area.name))?;
            println!(
                "Squish {}.SQL slot {slot} ({}) last read #{uid}",
                area.name, user.name
            );
        }
        squish_messages += base.messages.len();
    }
    println!(
        "Squish: {squish_messages} messages; headers, frame chains, indexes, hashes, links and last-read pointers agree with squish.md"
    );
    Ok(())
}

fn report_messages(area: &str, base: &SquishBase) -> Result<()> {
    for message in &base.messages {
        println!(
            "Squish {area} #{}: {} -> {}, \"{}\", {}, {}, {} kludge bytes, {} body bytes",
            message.uid,
            message.from,
            message.to,
            message.subject,
            message
                .written
                .map_or_else(|| "undated".to_owned(), |t| t.to_string()),
            if message.is_private() {
                "private"
            } else {
                "public"
            },
            message.control_len,
            message.body_len,
        );
        if message.reply_to != 0 {
            let parent = base.message(message.reply_to).ok_or_else(|| {
                anyhow!("#{} replies to missing #{}", message.uid, message.reply_to)
            })?;
            ensure!(
                parent.replies.contains(&message.uid),
                "#{} does not list reply #{}",
                parent.uid,
                message.uid
            );
            println!(
                "Squish {area} #{} replies to #{}, which links back",
                message.uid, parent.uid
            );
        }
    }
    Ok(())
}

fn flatten(entries: &[AreaEntry<MessageArea>]) -> Vec<&MessageArea> {
    entries
        .iter()
        .flat_map(|entry| match entry {
            AreaEntry::Area(area) => vec![area],
            AreaEntry::Division(division) => flatten(&division.children),
        })
        .collect()
}

/// Decodes SILT's compiled `ACCESS.DAT` and compares it with v4's `access.ctl` parse.
fn check_access_dat(data: &[u8], source: &AccessDefinitions) -> Result<()> {
    ensure!(u32_at(data, 0)? == 0x8f7c_9321, "ACCESS.DAT magic");
    let records = usize::from(u16_at(data, 4)?);
    let count = usize::from(u16_at(data, 6)?);
    let stride = usize::from(u16_at(data, 8)?);
    let heap_len = usize::from(u16_at(data, 10)?);
    ensure!(
        count == source.classes.len(),
        "ACCESS.DAT has {count} classes"
    );
    ensure!(stride == 46, "ACCESS.DAT record size {stride}");
    let heap_offset = records + count * stride;
    let heap = slice(data, heap_offset, heap_len)?;
    ensure!(heap_offset + heap_len == data.len(), "ACCESS.DAT length");
    let text = |offset: u16| decode(cstring(heap, usize::from(offset))?);

    let mut compiled = BTreeMap::new();
    for record in slice(data, records, count * stride)?.chunks_exact(stride) {
        ensure!(
            compiled.insert(text(u16_at(record, 4)?)?, record).is_none(),
            "duplicate class"
        );
    }
    for class in &source.classes {
        let record = compiled
            .remove(&class.name)
            .ok_or_else(|| anyhow!("{} is absent from ACCESS.DAT", class.name))?;
        let login_file = text(u16_at(record, 30)?)?;
        let checks = access_numbers(class, record)?;
        for (what, parsed, compiled) in checks {
            ensure!(
                parsed == compiled,
                "{} {what}: parsed {parsed}, ACCESS.DAT {compiled}",
                class.name
            );
        }
        ensure!(
            class.description == text(u16_at(record, 6)?)?,
            "{} description",
            class.name
        );
        ensure!(
            class.alias.as_deref().unwrap_or("") == text(u16_at(record, 8)?)?,
            "{} alias",
            class.name
        );
        ensure!(
            class.old_privilege.unwrap_or(-1).to_le_bytes() == layout::array::<2>(record, 44)?,
            "{} old privilege",
            class.name
        );
        let expected = class
            .login_file
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        ensure!(
            login_file.to_ascii_lowercase().ends_with(&expected)
                && (expected.is_empty() == login_file.is_empty()),
            "{} login file",
            class.name
        );
    }
    println!("SILT ACCESS.DAT: {count} classes, every decoded field agrees with the v4 parser");
    Ok(())
}

/// Pairs each numeric `access.ctl` field with the value SILT compiled into the record.
fn access_numbers(class: &ParsedClass, record: &[u8]) -> Result<[(&'static str, u32, u32); 14]> {
    let word = |offset| u16_at(record, offset).map(u32::from);
    Ok([
        ("level", class.level.into(), word(0)?),
        ("key", class.key.into(), word(2)?),
        ("time", class.daily_time_minutes.into(), word(10)?),
        ("cume", class.call_time_minutes.into(), word(12)?),
        (
            "calls",
            class.calls_per_day.unwrap_or(u16::MAX).into(),
            word(14)?,
        ),
        ("logon baud", class.minimum_logon_baud, word(16)? * 100),
        ("xfer baud", class.minimum_transfer_baud, word(18)? * 100),
        ("ratio", class.file_ratio.into(), word(20)?),
        ("free ratio", class.free_ratio_kilobytes.into(), word(22)?),
        (
            "file limit",
            class.file_limit_kilobytes,
            u32_at(record, 24)?,
        ),
        (
            "upload reward",
            class.upload_reward_percent.into(),
            word(28)?,
        ),
        (
            "access flags",
            class.access_flags.bits(),
            u32_at(record, 32)?,
        ),
        ("mail flags", class.mail_flags.bits(), u32_at(record, 36)?),
        ("user flags", class.user_flags, u32_at(record, 40)?),
    ])
}

/// Checks the FB output for the lab's `FILE\UTIL\CHECK.TXT` sample listing, if it was built.
fn check_file_base(lab: &Lab) -> Result<()> {
    let Some(data) = lab.read_optional(r"FILE\UTIL\FILES.DAT")? else {
        println!("FB: FILE\\UTIL\\FILES.DAT not built; skipped");
        return Ok(());
    };
    let dump = lab.read(r"FILE\UTIL\FILES.DMP")?;
    let index = lab.read(r"FILE\UTIL\FILES.IDX")?;
    ensure!(
        data.len() == 64 && index.len() == 16,
        "one file record expected"
    );
    ensure!(field(&data, 0, 13)? == b"CHECK.TXT" && field(&index, 0, 12)? == b"CHECK.TXT");
    ensure!(data.get(13) == Some(&64), "struct_len");
    ensure!(u16_at(&data, 14)? == 1, "file flags");
    ensure!(
        u16_at(&index, 12)? == 2 && u16_at(&index, 14)? == 0,
        "index area/record"
    );
    ensure!(
        lab.read("MAXFILES.IDX")? == index,
        "MAXFILES.IDX differs from the area index"
    );
    let size = u64::from(u32_at(&data, 34)?);
    ensure!(size == fs::metadata(lab.resolver.resolve_existing(r"FILE\UTIL\CHECK.TXT")?)?.len());
    ensure!(slice(&dump, 0, 3)? == [0; 3], "FILES.DMP prefix");
    for (offset, expected) in [(42, "Maximus compatibility test file"), (16, "Demoted")] {
        let ptr = usize_at(&data, offset)?;
        let len = usize::from(u16_at(&dump, ptr)?);
        ensure!(
            decode(field(&dump, ptr + 2, len)?)? == expected,
            "FILES.DMP string at {ptr}"
        );
    }
    stamp_at(&data, 26)?;
    stamp_at(&data, 30)?;
    println!("FB: file record, area/global indexes, description, ACS and DOS stamps verified");
    Ok(())
}

/// Checks `CALLERS.BBS`, `BBSTAT01.BBS` and `LASTUS01.BBS` against each other and `USER.BBS`.
fn check_session_files(lab: &Lab, users: &[u8]) -> Result<()> {
    let Some(callers) = lab.read_optional("CALLERS.BBS")? else {
        println!("CALLERS.BBS not written yet; session checks skipped");
        return Ok(());
    };
    let calls = check_callers(&callers)?;
    let names: Vec<String> = users
        .as_chunks::<USER_LEN>()
        .0
        .iter()
        .map(|record| decode(field(record, 0, 36)?))
        .collect::<Result<_>>()?;
    for call in &calls {
        ensure!(
            names.contains(&call.name),
            "caller {} is not in USER.BBS",
            call.name
        );
        println!(
            "CALLERS.BBS: {}, {} to {}, node {}, flags {:#06x}, priv {} -> {}, call #{}, posted {}",
            call.name,
            call.login,
            call.logoff,
            call.task,
            call.flags,
            call.logon_priv,
            call.logoff_priv,
            call.calls,
            call.posted,
        );
    }
    let last = calls
        .last()
        .ok_or_else(|| anyhow!("CALLERS.BBS is empty"))?;

    let stats = check_stats(&lab.read("BBSTAT01.BBS")?)?;
    let posted: u32 = calls.iter().map(|call| u32::from(call.posted)).sum();
    ensure!(
        stats.num_callers == u32::try_from(calls.len())?,
        "BBSTAT callers vs CALLERS.BBS"
    );
    ensure!(
        stats.msgs_written == posted,
        "BBSTAT msgs_written vs CALLERS.BBS posted"
    );
    ensure!(stats.last_user == last.name, "BBSTAT lastuser");
    println!(
        "BBSTAT01.BBS: {} callers, {} messages written, {} on {}, last user {}",
        stats.num_callers,
        stats.msgs_written,
        stats.today_callers,
        stats
            .date
            .map_or_else(|| "unset".to_owned(), |t| t.date().to_string()),
        stats.last_user
    );

    let lastus = lab.read("LASTUS01.BBS")?;
    let slot = usize::from(u16_at(&lastus, 108)?);
    let user = slice(users, slot * USER_LEN, USER_LEN)?;
    // LASTUS is written at logon; USER.BBS is rewritten at logoff with a new
    // `timeremaining` (offset 110) and today's `call` count (offset 232).
    let differing = record_differences(&lastus, user)?;
    ensure!(
        differing
            .iter()
            .all(|offset| matches!(offset, 110 | 111 | 232 | 233)),
        "LASTUS01.BBS differs from USER.BBS record {slot} at {differing:?}"
    );
    ensure!(
        decode(field(&lastus, 0, 36)?)? == last.name,
        "LASTUS01.BBS is not the last caller"
    );
    println!("LASTUS01.BBS: copy of USER.BBS record {slot} (differs at {differing:?})");
    Ok(())
}
