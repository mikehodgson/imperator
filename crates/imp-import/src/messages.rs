//! S03: message areas (Squish and `*.MSG`) and their last-read pointers.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use imp_config::{MessageArea, MessageBaseFormat};
use imp_core::charset::{Charset, ControlMode};
use imp_core::ftn_address::FtnAddress;
use imp_legacy::lastread;
use imp_legacy::sdm::{self, SdmMessage};
use imp_legacy::squish::{self, NetAddr, SquishMessage};
use imp_legacy::text::split_kludges;
use imp_store::messages::{self, AreaId, Attributes, LastRead, MessageData};

use crate::report::{MessageAreaReport, Step};
use crate::{Importer, Progress};

/// How often to report progress within an area.
const PROGRESS_EVERY: usize = 250;

/// Where an area's messages are on disk.
enum Base {
    Squish { sqd: PathBuf },
    Sdm { dir: PathBuf },
    Missing,
}

/// A message converted for the store, with its Maximus uid.
struct Converted {
    uid: u32,
    data: MessageData,
}

/// Imports every configured message area.
pub(crate) fn import(imp: &mut Importer<'_>) -> Result<()> {
    for area in imp.system.message_areas() {
        import_area(imp, area)?;
    }
    Ok(())
}

fn import_area(imp: &mut Importer<'_>, area: &MessageArea) -> Result<()> {
    let tag = area.name.clone();
    let Some(path) = area.path.as_deref().filter(|p| !p.trim().is_empty()) else {
        imp.report
            .skip(Step::Messages, &tag, "the area has no Path");
        return Ok(());
    };
    let resolved = match imp.system.resolve(path) {
        Ok(resolved) => resolved,
        Err(e) => {
            imp.report.skip(
                Step::Messages,
                &tag,
                format!("cannot resolve Path {path}: {e}"),
            );
            return Ok(());
        }
    };
    if imp.db.read(|c| messages::area_by_tag(c, &tag))?.is_some() {
        imp.report.skip(
            Step::Messages,
            &tag,
            "another area already has this name (names are case-insensitive)",
        );
        return Ok(());
    }

    let mut entry = MessageAreaReport {
        tag: tag.clone(),
        path: resolved.display().to_string(),
        ..MessageAreaReport::default()
    };
    let base = locate(imp, area, &resolved);
    let area_id = imp.db.write(|tx| messages::create_area(tx, &tag))?;
    match base {
        Base::Squish { sqd } => {
            entry.format = "squish".into();
            entry.path = sqd.display().to_string();
            import_squish(imp, area_id, &sqd, &mut entry)?;
        }
        Base::Sdm { dir } => {
            entry.format = "sdm".into();
            import_sdm(imp, area_id, &dir, &mut entry)?;
        }
        Base::Missing => {
            entry.format = format_name(area.style.format).into();
            imp.report.warn(
                Step::Messages,
                &tag,
                format!(
                    "no message base at {}; the area was created empty",
                    resolved.display()
                ),
            );
        }
    }
    imp.report.message_areas.push(entry);
    Ok(())
}

fn format_name(format: MessageBaseFormat) -> &'static str {
    match format {
        MessageBaseFormat::Squish => "squish",
        MessageBaseFormat::Sdm => "sdm",
    }
}

/// Finds the base in the configured format, falling back to the other format with a warning.
fn locate(imp: &mut Importer<'_>, area: &MessageArea, resolved: &Path) -> Base {
    let sqd = squish_file(resolved, "SQD");
    let sdm_dir = resolved.is_dir().then(|| resolved.to_path_buf());
    let has_msgs = sdm_dir.as_deref().is_some_and(has_msg_files);
    match area.style.format {
        MessageBaseFormat::Squish => match (sqd, sdm_dir) {
            (Some(sqd), _) => Base::Squish { sqd },
            (None, Some(dir)) if has_msgs => {
                imp.report.warn(
                    Step::Messages,
                    &area.name,
                    "configured as Squish but only *.MSG files were found; imported as *.MSG",
                );
                Base::Sdm { dir }
            }
            _ => Base::Missing,
        },
        MessageBaseFormat::Sdm => match (sdm_dir, sqd) {
            (Some(dir), _) => Base::Sdm { dir },
            (None, Some(sqd)) => {
                imp.report.warn(
                    Step::Messages,
                    &area.name,
                    "configured as *.MSG but a Squish base was found; imported as Squish",
                );
                Base::Squish { sqd }
            }
            _ => Base::Missing,
        },
    }
}

/// `<base>.<extension>`, matched case-insensitively.
fn squish_file(base: &Path, extension: &str) -> Option<PathBuf> {
    let name = format!(
        "{}.{extension}",
        base.file_name().unwrap_or_default().to_string_lossy()
    );
    crate::find_in(base.parent()?, &name).filter(|p| p.is_file())
}

fn has_msg_files(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| sdm::message_number(&e.file_name().to_string_lossy()).is_some())
    })
}

// ---------------------------------------------------------------------------------------
// Squish

fn import_squish(
    imp: &mut Importer<'_>,
    area_id: AreaId,
    sqd: &Path,
    entry: &mut MessageAreaReport,
) -> Result<()> {
    let tag = entry.tag.clone();
    let data = match fs::read(sqd) {
        Ok(bytes) => bytes,
        Err(e) => {
            imp.report.skip(
                Step::Messages,
                &tag,
                format!("cannot read {}: {e}", sqd.display()),
            );
            return Ok(());
        }
    };
    let sqi = sqd.with_extension("");
    let index = squish_file(&sqi, "SQI")
        .and_then(|p| fs::read(p).ok())
        .unwrap_or_else(|| {
            imp.report.warn(
                Step::Messages,
                &tag,
                "no .SQI index; messages are read in frame-chain order",
            );
            Vec::new()
        });
    let base = match squish::read_squish(&data, &index) {
        Ok(base) => base,
        Err(e) => {
            imp.report.skip(
                Step::Messages,
                &tag,
                format!("cannot read {}: {e}", sqd.display()),
            );
            return Ok(());
        }
    };
    for diagnostic in &base.diagnostics {
        imp.report
            .warn(Step::Messages, &tag, diagnostic.to_string());
    }
    entry.source_messages = base.messages.len();

    let mut uid_map = HashMap::new();
    let mut converted = Vec::with_capacity(base.messages.len());
    let mut last_uid = 0u32;
    for message in &base.messages {
        let mut uid = message.uid;
        if uid <= last_uid {
            let new_uid = last_uid + 1;
            imp.report.warn(
                Step::Messages,
                format!("{tag} #{}", message.number),
                format!("uid {uid} is out of order; imported as uid {new_uid}"),
            );
            uid = new_uid;
        }
        uid_map.insert(message.uid, uid);
        last_uid = uid;
        converted.push(Converted {
            uid,
            data: convert_squish(imp, &tag, message),
        });
    }
    for item in &mut converted {
        remap(&mut item.data, &uid_map);
    }
    let count = store(imp, area_id, &tag, &converted)?;
    entry.imported_messages = count;

    // The header keeps the high-water mark as a message number.
    let high_water = match base.header.high_water {
        0 => 0,
        number => base
            .messages
            .iter()
            .filter(|m| m.number <= number)
            .filter_map(|m| uid_map.get(&m.uid).copied())
            .max()
            .unwrap_or(0),
    };
    entry.high_water = high_water;
    let next_uid = base.header.next_uid.max(last_uid + 1);
    imp.db.write(|tx| {
        messages::set_high_water(tx, area_id, high_water)?;
        messages::raise_next_uid(tx, area_id, next_uid)
    })?;

    let pointers = squish_file(&sqi, "SQL")
        .and_then(|p| fs::read(p).ok())
        .map_or_else(Vec::new, |bytes| lastread::read_squish_lastread(&bytes));
    entry.last_read_pointers = write_last_read(imp, area_id, |slot| {
        let uid = lastread::entry(&pointers, slot);
        uid_map.get(&uid).copied().unwrap_or(uid)
    })?;
    Ok(())
}

fn convert_squish(imp: &mut Importer<'_>, tag: &str, message: &SquishMessage) -> MessageData {
    let header = &message.header;
    let mut data = content(
        imp,
        &format!("{tag} #{}", message.number),
        &message.text,
        message.kludges.clone(),
    );
    data.from_name.clone_from(&header.from);
    data.to_name.clone_from(&header.to);
    data.subject.clone_from(&header.subject);
    data.orig = address(header.orig);
    data.dest = address(header.dest);
    data.written_at = header.date_written.to_datetime();
    data.arrived_at = header.date_arrived.to_datetime();
    data.utc_offset_minutes = Some(header.utc_ofs);
    data.attributes = Attributes(header.attr);
    data.reply_to_uid = (header.reply_to != 0).then_some(header.reply_to);
    data.replies = header.replies.iter().copied().filter(|&r| r != 0).collect();
    data.fts_date = non_empty(&header.ftsc_date);
    data
}

fn address(addr: NetAddr) -> Option<FtnAddress> {
    (addr != NetAddr::default()).then_some(FtnAddress {
        zone: addr.zone,
        net: addr.net,
        node: addr.node,
        point: addr.point,
        domain: None,
    })
}

/// Rewrites reply links after out-of-order uids were renumbered.
fn remap(data: &mut MessageData, uid_map: &HashMap<u32, u32>) {
    let map = |uid: u32| uid_map.get(&uid).copied().unwrap_or(uid);
    data.reply_to_uid = data.reply_to_uid.map(map);
    for reply in &mut data.replies {
        *reply = map(*reply);
    }
}

// ---------------------------------------------------------------------------------------
// *.MSG

fn import_sdm(
    imp: &mut Importer<'_>,
    area_id: AreaId,
    dir: &Path,
    entry: &mut MessageAreaReport,
) -> Result<()> {
    let tag = entry.tag.clone();
    let area = match sdm::read_sdm_area(dir) {
        Ok(area) => area,
        Err(e) => {
            imp.report.skip(
                Step::Messages,
                &tag,
                format!("cannot read {}: {e}", dir.display()),
            );
            return Ok(());
        }
    };
    for diagnostic in &area.diagnostics {
        imp.report
            .warn(Step::Messages, &tag, diagnostic.to_string());
    }
    entry.source_messages = area.messages.len();
    let converted: Vec<Converted> = area
        .messages
        .iter()
        .map(|message| Converted {
            uid: message.number,
            data: convert_sdm(imp, &tag, message),
        })
        .collect();
    entry.imported_messages = store(imp, area_id, &tag, &converted)?;
    entry.high_water = u32::from(area.high_water);
    imp.db
        .write(|tx| messages::set_high_water(tx, area_id, entry.high_water))?;
    entry.last_read_pointers =
        write_last_read(imp, area_id, |slot| u32::from(area.last_read(slot)))?;
    Ok(())
}

fn convert_sdm(imp: &mut Importer<'_>, tag: &str, message: &SdmMessage) -> MessageData {
    let header = &message.header;
    let mut data = content(
        imp,
        &format!("{tag} #{}", message.number),
        &message.text,
        message.kludges.clone(),
    );
    data.from_name.clone_from(&header.from);
    data.to_name.clone_from(&header.to);
    data.subject.clone_from(&header.subject);
    let (orig, dest) = sdm_addresses(message);
    data.orig = orig;
    data.dest = dest;
    data.written_at = header.date_written.to_datetime();
    data.arrived_at = header.date_arrived.to_datetime();
    data.attributes = Attributes(u32::from(header.attr));
    data.reply_to_uid = (header.reply != 0).then_some(u32::from(header.reply));
    if header.up != 0 {
        data.replies = vec![u32::from(header.up)];
    }
    data.fts_date = non_empty(&header.date);
    data
}

/// The origin and destination of a `*.MSG` message. The header holds only net and node, so
/// zones and points come from the `INTL`, `FMPT` and `TOPT` kludges; without `INTL` the zone
/// is 0 (unknown). A local message (all zero) has no addresses.
fn sdm_addresses(message: &SdmMessage) -> (Option<FtnAddress>, Option<FtnAddress>) {
    let header = &message.header;
    #[allow(clippy::cast_sign_loss)]
    let mut orig = NetAddr {
        zone: 0,
        net: header.orig_net as u16,
        node: header.orig_node as u16,
        point: 0,
    };
    #[allow(clippy::cast_sign_loss)]
    let mut dest = NetAddr {
        zone: 0,
        net: header.dest_net as u16,
        node: header.dest_node as u16,
        point: 0,
    };
    for kludge in &message.kludges {
        let mut words = kludge.split_whitespace();
        match words.next().map(str::to_ascii_uppercase).as_deref() {
            Some("INTL") => {
                let to = words.next().and_then(|w| FtnAddress::parse(w).ok());
                let from = words.next().and_then(|w| FtnAddress::parse(w).ok());
                if let Some(to) = to {
                    (dest.zone, dest.net, dest.node) = (to.zone, to.net, to.node);
                }
                if let Some(from) = from {
                    (orig.zone, orig.net, orig.node) = (from.zone, from.net, from.node);
                }
            }
            Some("FMPT") => orig.point = words.next().and_then(|w| w.parse().ok()).unwrap_or(0),
            Some("TOPT") => dest.point = words.next().and_then(|w| w.parse().ok()).unwrap_or(0),
            _ => {}
        }
    }
    (address(orig), address(dest))
}

// ---------------------------------------------------------------------------------------
// Shared

/// Converts message text and kludges: decodes the body in its `CHRS` charset (CP437 when
/// none), and moves `SEEN-BY` lines and `PATH` kludges into their own fields. The body keeps
/// its CR line ends.
fn content(imp: &mut Importer<'_>, item: &str, text: &[u8], kludges: Vec<String>) -> MessageData {
    let (text_kludges, body) = split_kludges(text);
    let mut data = MessageData::default();
    for kludge in kludges.into_iter().chain(text_kludges) {
        match kludge.strip_prefix("PATH:") {
            Some(path) => data.path.push(path.trim().to_owned()),
            None => data.kludges.push(kludge),
        }
    }

    let chrs = data
        .kludges
        .iter()
        .find(|k| k.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("CHRS:")));
    let mut charset = Charset::Cp437;
    if let Some(chrs) = chrs {
        data.charset = chrs[5..].split_whitespace().next().map(str::to_owned);
        match chrs.parse::<Charset>() {
            Ok(parsed) => charset = parsed,
            Err(e) => imp
                .report
                .warn(Step::Messages, item, format!("{e}; text read as CP437")),
        }
    }
    let decoded = charset
        .decode(&body, ControlMode::Text)
        .unwrap_or_else(|e| {
            imp.report
                .warn(Step::Messages, item, format!("{e}; text read as CP437"));
            imp_legacy::text::cp437(&body)
        });

    for line in decoded.split_inclusive('\r') {
        match line.strip_prefix("SEEN-BY:") {
            Some(seen) => data
                .seen_by
                .push(seen.trim_end_matches('\r').trim().to_owned()),
            None => data.body.push_str(line),
        }
    }
    data
}

fn non_empty(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Writes an area's messages in one transaction, reporting progress.
fn store(
    imp: &mut Importer<'_>,
    area_id: AreaId,
    tag: &str,
    converted: &[Converted],
) -> Result<usize> {
    let total = converted.len();
    let progress = &mut *imp.progress;
    if total > 0 {
        progress(Progress::Items {
            name: tag,
            done: 0,
            total,
        });
    }
    imp.db.write(|tx| {
        for (done, item) in converted.iter().enumerate() {
            messages::append_with_uid(tx, area_id, item.uid, &item.data)?;
            if (done + 1) % PROGRESS_EVERY == 0 {
                progress(Progress::Items {
                    name: tag,
                    done: done + 1,
                    total,
                });
            }
        }
        Ok(())
    })?;
    progress(Progress::Items {
        name: tag,
        done: total,
        total,
    });
    Ok(total)
}

/// Writes last-read pointers for every imported user with a Maximus slot; `pointer` returns the
/// uid for a slot (0 for none). Returns how many were written.
fn write_last_read(
    imp: &mut Importer<'_>,
    area_id: AreaId,
    pointer: impl Fn(u16) -> u32,
) -> Result<usize> {
    let pointers: Vec<_> = imp
        .users_by_slot
        .iter()
        .map(|(&slot, &user)| (user, pointer(slot)))
        .filter(|&(_, uid)| uid != 0)
        .collect();
    imp.db.write(|tx| {
        for &(user, uid) in &pointers {
            messages::set_last_read(
                tx,
                user,
                area_id,
                LastRead {
                    last_read_uid: uid,
                    high_read_uid: uid,
                },
            )?;
        }
        Ok(())
    })?;
    Ok(pointers.len())
}
