//! The import report: counts, warnings, and skipped items, as text or JSON.

use std::fmt::{self, Write as _};

use serde::Serialize;

/// The importer step an issue belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Loading the control files.
    Config,
    /// `USER.BBS`.
    Users,
    /// Message areas and last-read pointers.
    Messages,
    /// File areas.
    Files,
    /// The caller log and statistics.
    Callers,
    /// The post-import invariant check.
    Verify,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Config => "config",
            Self::Users => "users",
            Self::Messages => "messages",
            Self::Files => "files",
            Self::Callers => "callers",
            Self::Verify => "verify",
        })
    }
}

/// A warning or a skipped item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    /// The step that found it.
    pub step: Step,
    /// What it concerns: a file, area, user, or message.
    pub item: String,
    /// What happened.
    pub message: String,
}

/// User counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UserCounts {
    /// Records read from `USER.BBS`.
    pub read: usize,
    /// Users written to the database.
    pub imported: usize,
    /// Imported users that Maximus had marked deleted.
    pub deleted: usize,
    /// Users imported under a changed name or without their alias because of a clash.
    pub renamed: usize,
    /// Records not imported.
    pub skipped: usize,
}

/// One message area.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MessageAreaReport {
    /// The area name (the Imperator tag).
    pub tag: String,
    /// `squish` or `sdm`.
    pub format: String,
    /// The resolved base path.
    pub path: String,
    /// Messages found in the Maximus base.
    pub source_messages: usize,
    /// Messages written to the database.
    pub imported_messages: usize,
    /// The Maximus high-water mark.
    pub high_water: u32,
    /// Last-read pointers written.
    pub last_read_pointers: usize,
}

/// One file area.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FileAreaReport {
    /// The area name (the Imperator tag).
    pub tag: String,
    /// Where the listing came from: `files.bbs`, `files.bbs+files.dat`, `files.dat` (no
    /// FILES.BBS), or `none`.
    pub source: String,
    /// The listing path.
    pub listing: String,
    /// File entries in the Maximus listing.
    pub source_files: usize,
    /// File entries written.
    pub imported_files: usize,
    /// Comment lines written.
    pub comments: usize,
    /// Listed files missing on disk, with their paths.
    pub missing: Vec<String>,
}

/// Caller-log counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CallerCounts {
    /// Records read from the caller log.
    pub read: usize,
    /// Calls written.
    pub imported: usize,
    /// Records not imported.
    pub skipped: usize,
}

/// One node's statistics.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NodeReport {
    /// Node number.
    pub node: u16,
    /// Total callers.
    pub num_callers: u32,
    /// Messages written.
    pub msgs_written: u32,
    /// Total downloads (KB).
    pub total_dl: u32,
    /// Total uploads (KB).
    pub total_ul: u32,
    /// The last caller recorded in `LASTUSnn.BBS`, if present.
    pub last_user: Option<String>,
}

/// Everything the importer did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The Maximus entry control file.
    pub source: String,
    /// The database written, or `None` for a dry run.
    pub database: Option<String>,
    /// Whether this was a dry run.
    pub dry_run: bool,
    /// Users.
    pub users: UserCounts,
    /// Message areas, in control-file order.
    pub message_areas: Vec<MessageAreaReport>,
    /// File areas, in control-file order.
    pub file_areas: Vec<FileAreaReport>,
    /// The caller log.
    pub callers: CallerCounts,
    /// Per-node statistics.
    pub nodes: Vec<NodeReport>,
    /// Problems that did not stop an item from being imported.
    pub warnings: Vec<Issue>,
    /// Items that were not imported.
    pub skipped: Vec<Issue>,
    /// Post-import invariant failures; empty when the database is consistent.
    pub invariant_failures: Vec<String>,
}

impl Report {
    /// Records a warning.
    pub fn warn(&mut self, step: Step, item: impl Into<String>, message: impl Into<String>) {
        let issue = Issue {
            step,
            item: item.into(),
            message: message.into(),
        };
        tracing::warn!(step = %issue.step, item = %issue.item, "{}", issue.message);
        self.warnings.push(issue);
    }

    /// Records an item that was not imported.
    pub fn skip(&mut self, step: Step, item: impl Into<String>, message: impl Into<String>) {
        let issue = Issue {
            step,
            item: item.into(),
            message: message.into(),
        };
        tracing::warn!(step = %issue.step, item = %issue.item, "skipped: {}", issue.message);
        self.skipped.push(issue);
    }

    /// The report as pretty-printed JSON.
    ///
    /// # Errors
    ///
    /// Never fails in practice; serialisation errors are passed through.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::new();
        let _ = writeln!(out, "Maximus 3.02 import report");
        let _ = writeln!(out, "  Source    {}", self.source);
        let _ = writeln!(
            out,
            "  Database  {}",
            self.database
                .as_deref()
                .unwrap_or("(dry run: nothing written)")
        );
        let u = &self.users;
        let _ = writeln!(
            out,
            "\nUsers: {} read, {} imported ({} deleted, {} renamed), {} skipped",
            u.read, u.imported, u.deleted, u.renamed, u.skipped
        );
        let _ = writeln!(out, "\nMessage areas: {}", self.message_areas.len());
        for area in &self.message_areas {
            let _ = writeln!(
                out,
                "  {:<16} {:<6} {}/{} messages, high water {}, {} last-read pointers",
                area.tag,
                area.format,
                area.imported_messages,
                area.source_messages,
                area.high_water,
                area.last_read_pointers
            );
        }
        let _ = writeln!(out, "\nFile areas: {}", self.file_areas.len());
        for area in &self.file_areas {
            let _ = writeln!(
                out,
                "  {:<16} {:<9} {}/{} files, {} comments, {} missing on disk",
                area.tag,
                area.source,
                area.imported_files,
                area.source_files,
                area.comments,
                area.missing.len()
            );
            for path in &area.missing {
                let _ = writeln!(out, "    missing: {path}");
            }
        }
        let c = &self.callers;
        let _ = writeln!(
            out,
            "\nCallers: {} read, {} imported, {} skipped",
            c.read, c.imported, c.skipped
        );
        for node in &self.nodes {
            let _ = writeln!(
                out,
                "  node {:<3} {} callers, {} messages written, last user {}",
                node.node,
                node.num_callers,
                node.msgs_written,
                node.last_user.as_deref().unwrap_or("-")
            );
        }
        for (title, issues) in [("Warnings", &self.warnings), ("Skipped", &self.skipped)] {
            let _ = writeln!(out, "\n{title}: {}", issues.len());
            for issue in issues {
                let _ = writeln!(out, "  [{}] {}: {}", issue.step, issue.item, issue.message);
            }
        }
        if !self.invariant_failures.is_empty() {
            let _ = writeln!(
                out,
                "\nInvariant check FAILED: {}",
                self.invariant_failures.len()
            );
            for failure in &self.invariant_failures {
                let _ = writeln!(out, "  {failure}");
            }
        }
        f.write_str(&out)
    }
}
