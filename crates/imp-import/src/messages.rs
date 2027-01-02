//! S03: message areas (Squish and `*.MSG`) and their last-read pointers.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use imp_config::{MessageArea, MessageBaseFormat};
use imp_core::charset::{Charset, ControlMode};
use imp_core::ftn_address::FtnAddress;
use imp_legacy::sdm::{self, SdmMessage};
use imp_legacy::squish::{self, NetAddr, SquishMessage};
use imp_legacy::text::split_kludges;
use imp_legacy::{attachments as lfa, lastread};
use imp_paths::SysPath;
use imp_store::messages::{self, AreaId, Attachment, Attributes, LastRead, MessageData};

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
    let attachments = read_legacy_attachments(imp);
    let mut examined = HashSet::new();
    for area in imp.system.message_areas() {
        import_area(imp, area, &attachments, &mut examined)?;
    }
    for record in attachments
        .iter()
        .filter(|record| !examined.contains(&record.block))
    {
        imp.report.warn(
            Step::Messages,
            format!(
                "{} LFA block {} (uid {})",
                record.area, record.block, record.uid
            ),
            "no imported message area matched this LFA record",
        );
    }
    Ok(())
}

fn read_legacy_attachments(imp: &mut Importer<'_>) -> Vec<lfa::AttachmentRecord> {
    let Some(base) = imp.system.attach_base.as_deref() else {
        return Vec::new();
    };
    let resolved = match imp.system.resolve(base) {
        Ok(path) => path,
        Err(error) => {
            imp.report.warn(
                Step::Messages,
                base,
                format!("cannot resolve Attach Base: {error}"),
            );
            return Vec::new();
        }
    };
    let filename = resolved.with_extension("db");
    let Some(path) = crate::find_in(
        filename.parent().unwrap_or(Path::new(".")),
        &filename.file_name().unwrap_or_default().to_string_lossy(),
    )
    .filter(|path| path.is_file()) else {
        imp.report.warn(
            Step::Messages,
            base,
            format!(
                "local attachment data file {} is missing",
                filename.display()
            ),
        );
        return Vec::new();
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            imp.report.warn(
                Step::Messages,
                path.display().to_string(),
                format!("cannot read local attachment data file: {error}"),
            );
            return Vec::new();
        }
    };
    match lfa::read_attachment_database(&bytes) {
        Ok(database) => {
            for diagnostic in database.diagnostics {
                imp.report.warn(
                    Step::Messages,
                    path.display().to_string(),
                    diagnostic.to_string(),
                );
            }
            database.records
        }
        Err(error) => {
            imp.report.warn(
                Step::Messages,
                path.display().to_string(),
                format!("cannot decode local attachment data file: {error}"),
            );
            Vec::new()
        }
    }
}

fn import_area(
    imp: &mut Importer<'_>,
    area: &MessageArea,
    attachments: &[lfa::AttachmentRecord],
    examined: &mut HashSet<u32>,
) -> Result<()> {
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
            import_squish(imp, area, area_id, &sqd, attachments, examined, &mut entry)?;
        }
        Base::Sdm { dir } => {
            entry.format = "sdm".into();
            import_sdm(imp, area, area_id, &dir, attachments, examined, &mut entry)?;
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

fn import_attachments(
    imp: &mut Importer<'_>,
    area: &MessageArea,
    area_id: AreaId,
    records: &[lfa::AttachmentRecord],
    uid_map: &HashMap<u32, u32>,
    examined: &mut HashSet<u32>,
) -> Result<()> {
    let matching: Vec<_> = records
        .iter()
        .filter(|record| record.area.trim_end().eq_ignore_ascii_case(&area.name))
        .collect();
    let mut records_per_uid = HashMap::new();
    for record in &matching {
        *records_per_uid.entry(record.uid).or_insert(0usize) += 1;
    }
    for record in matching {
        examined.insert(record.block);
        let item = format!(
            "{} LFA block {} (uid {})",
            area.name, record.block, record.uid
        );
        if records_per_uid
            .get(&record.uid)
            .copied()
            .unwrap_or_default()
            != 1
        {
            imp.report.warn(
                Step::Messages,
                item,
                "multiple LFA records refer to this area and message UID; attachment is ambiguous",
            );
            continue;
        }
        let Some(&uid) = uid_map.get(&record.uid) else {
            imp.report.warn(
                Step::Messages,
                item,
                "no imported message has this source UID",
            );
            continue;
        };
        let Some(message) = imp.db.read(|conn| messages::by_uid(conn, area_id, uid))? else {
            imp.report
                .warn(Step::Messages, item, "imported message UID is missing");
            continue;
        };
        if !message
            .data
            .to_name
            .trim_end()
            .eq_ignore_ascii_case(record.recipient.trim_end())
        {
            imp.report.warn(
                Step::Messages,
                item,
                format!(
                    "LFA recipient {:?} does not match imported message recipient {:?}",
                    record.recipient.trim_end(),
                    message.data.to_name
                ),
            );
            continue;
        }
        let path = match attachment_path(imp, area, record) {
            Ok(Some(path)) => path,
            Ok(None) => {
                imp.report.warn(
                    Step::Messages,
                    item,
                    format!(
                        "attachment file {:?} is missing from its configured root",
                        record.filename
                    ),
                );
                continue;
            }
            Err(error) => {
                imp.report.warn(Step::Messages, item, error);
                continue;
            }
        };
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                imp.report.warn(
                    Step::Messages,
                    item,
                    format!("cannot read attachment file {}: {error}", path.display()),
                );
                continue;
            }
        };
        if metadata.len() > messages::MAX_ATTACHMENT_BYTES as u64 {
            imp.report.warn(
                Step::Messages,
                item,
                format!(
                    "attachment file {} exceeds the {}-byte limit",
                    path.display(),
                    messages::MAX_ATTACHMENT_BYTES
                ),
            );
            continue;
        }
        let content = match fs::read(&path) {
            Ok(content) => content,
            Err(error) => {
                imp.report.warn(
                    Step::Messages,
                    item,
                    format!("cannot read attachment file {}: {error}", path.display()),
                );
                continue;
            }
        };
        let filename = record
            .filename
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .trim();
        if filename.is_empty() {
            imp.report
                .warn(Step::Messages, item, "LFA filename is empty");
            continue;
        }
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|time| u32::try_from(time.as_secs()).ok());
        let attachment = Attachment {
            filename: filename.to_owned(),
            content,
            modified,
        };
        imp.db
            .write(|tx| messages::add_attachment(tx, message.id, &attachment))?;
    }
    Ok(())
}

fn attachment_path(
    imp: &Importer<'_>,
    area: &MessageArea,
    record: &lfa::AttachmentRecord,
) -> std::result::Result<Option<PathBuf>, String> {
    let root = if record.attributes & lfa::flags::AREA_OVERRIDE != 0 {
        area.attach_path.as_deref()
    } else {
        imp.system.attach_path.as_deref()
    };
    let Some(root) = root.filter(|root| !root.trim().is_empty()) else {
        return Err(if record.attributes & lfa::flags::AREA_OVERRIDE != 0 {
            "LFA record requests an area's AttachPath, but none is configured"
        } else {
            "no Attach Path is configured for this LFA record"
        }
        .to_owned());
    };
    let root_path = imp
        .system
        .resolve(root)
        .map_err(|error| format!("cannot resolve attachment root {root}: {error}"))?;
    let canonical_root = fs::canonicalize(&root_path).map_err(|error| {
        format!(
            "cannot access attachment root {}: {error}",
            root_path.display()
        )
    })?;
    if !canonical_root.is_dir() {
        return Err(format!(
            "attachment root {} is not a directory",
            root_path.display()
        ));
    }
    let resolver = SysPath::new(&canonical_root).map_err(|error| {
        format!(
            "cannot open attachment root {}: {error}",
            root_path.display()
        )
    })?;
    if record.filename.trim().is_empty() {
        return Err("LFA filename is empty".to_owned());
    }
    let resolved = if record.attributes & lfa::flags::FILE_PATH != 0 {
        imp.system.resolve(&record.filename)
    } else {
        resolver.resolve(&record.filename)
    };
    let path = resolved
        .map_err(|error| format!("cannot resolve LFA filename {:?}: {error}", record.filename))?;
    let canonical_path = match fs::canonicalize(&path) {
        Ok(path) if path.starts_with(&canonical_root) && path.is_file() => path,
        Ok(_) => {
            return Err(format!(
                "LFA file {} is outside its configured root",
                path.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "cannot access LFA file {}: {error}",
                path.display()
            ));
        }
    };
    Ok(Some(canonical_path))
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
    area: &MessageArea,
    area_id: AreaId,
    sqd: &Path,
    attachments: &[lfa::AttachmentRecord],
    examined: &mut HashSet<u32>,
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
    import_attachments(imp, area, area_id, attachments, &uid_map, examined)?;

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
    area: &MessageArea,
    area_id: AreaId,
    dir: &Path,
    attachments: &[lfa::AttachmentRecord],
    examined: &mut HashSet<u32>,
    entry: &mut MessageAreaReport,
) -> Result<()> {
    let tag = entry.tag.clone();
    let source_area = match sdm::read_sdm_area(dir) {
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
    for diagnostic in &source_area.diagnostics {
        imp.report
            .warn(Step::Messages, &tag, diagnostic.to_string());
    }
    entry.source_messages = source_area.messages.len();
    let converted: Vec<Converted> = source_area
        .messages
        .iter()
        .map(|message| Converted {
            uid: message.number,
            data: convert_sdm(imp, &tag, message),
        })
        .collect();
    entry.imported_messages = store(imp, area_id, &tag, &converted)?;
    let uid_map: HashMap<_, _> = source_area
        .messages
        .iter()
        .map(|message| (u32::from(message.number), u32::from(message.number)))
        .collect();
    import_attachments(imp, area, area_id, attachments, &uid_map, examined)?;
    entry.high_water = u32::from(source_area.high_water);
    imp.db
        .write(|tx| messages::set_high_water(tx, area_id, entry.high_water))?;
    entry.last_read_pointers =
        write_last_read(imp, area_id, |slot| u32::from(source_area.last_read(slot)))?;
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
