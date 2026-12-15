//! Local, text-only accounting for the opt-in Windows export workflow.
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufWriter, Write},
};

use crate::app::{error::RuntimeError, runtime::Config};
use imessage_database::{
    chrono::{DateTime, Utc},
    tables::messages::Message,
};

pub(crate) const PARTIAL: &str = "_PARTIAL.txt";
pub(crate) const REPORT: &str = "export-report.txt";

pub(crate) fn begin(config: &Config) -> Result<(), RuntimeError> {
    let root = &config.options.export_path;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_name() != PARTIAL || !entry.file_type()?.is_file() {
            return Err(RuntimeError::InvalidOptions(
                "Thread exports require a fresh output folder; existing output will not be appended to.".into(),
            ));
        }
    }
    // Atomic claim closes the check-then-open race for simultaneous CLI runs.
    // Launcher runs already use unique directories; failures retain this lock.
    File::options()
        .write(true)
        .create_new(true)
        .open(root.join("_RUNNING.lock"))?;
    fs::write(
        root.join(PARTIAL),
        "PARTIAL EXPORT: this run has not completed successfully. Keep this marker unless export-report.txt says Status: complete.\n",
    )?;
    fs::write(
        root.join(REPORT),
        "Status: partial\nExport started; no successful completion recorded.\n",
    )?;
    Ok(())
}

pub(crate) struct ExportReport {
    seen: HashSet<i32>,
    unassigned_rows: HashSet<i32>,
    pub rows: usize,
    pub unassigned: usize,
    pub decode_issues: usize,
    pub invalid_dates: usize,
    oldest: Option<i64>,
    newest: Option<i64>,
    issues: BufWriter<File>,
}

impl ExportReport {
    pub fn new(config: &Config) -> Result<Self, RuntimeError> {
        Ok(Self {
            seen: HashSet::new(),
            unassigned_rows: HashSet::new(),
            rows: 0,
            unassigned: 0,
            decode_issues: 0,
            invalid_dates: 0,
            oldest: None,
            newest: None,
            issues: BufWriter::new(File::create(
                config.options.export_path.join("export-issues.txt"),
            )?),
        })
    }

    pub fn observe(&mut self, message: &Message, config: &Config) -> Result<(), RuntimeError> {
        // Check every route before deduplicating the source row. A dangling
        // association is reported even if another valid chat also contains it.
        if config.conversation(message).is_none() && self.unassigned_rows.insert(message.rowid) {
            self.unassigned += 1;
            self.issue(message, "No usable conversation association for a source route; see orphaned.txt for renderable text")?;
        }
        if !self.seen.insert(message.rowid) {
            return Ok(());
        }
        self.rows += 1;
        if let Ok(date) = message.date() {
            let timestamp = date.timestamp();
            self.oldest = Some(self.oldest.map_or(timestamp, |date| date.min(timestamp)));
            self.newest = Some(self.newest.map_or(timestamp, |date| date.max(timestamp)));
        } else {
            self.invalid_dates += 1;
            self.issue(message, "Timestamp could not be decoded")?;
        }
        // Upstream recovery intentionally preserves metadata even when body decoding
        // fails. Surface an unexplained empty ordinary message instead of calling it
        // a complete text export. Genuine empty rows are conservatively flagged too.
        if !message.is_announcement()
            && !message.is_tapback()
            && !message.is_poll_vote()
            && !message.is_poll_update()
            && message.components.is_empty()
            && message.text.as_deref().unwrap_or("").is_empty()
            && !message.has_attachments()
            && !message.is_shareplay()
            && message.shared_location_kind().is_none()
        {
            self.decode_issues += 1;
            self.issue(
                message,
                "No readable body recovered (empty or undecodable source item)",
            )?;
        }
        Ok(())
    }

    pub fn issue(&mut self, message: &Message, reason: &str) -> Result<(), RuntimeError> {
        // IDs and diagnostics only; do not duplicate message bodies in the issue log.
        writeln!(
            self.issues,
            "Message row {} ({}): {}",
            message.rowid, message.guid, reason
        )?;
        Ok(())
    }

    pub fn render_issue(&mut self, row: i32, reason: &str) -> Result<(), RuntimeError> {
        self.decode_issues += 1;
        writeln!(self.issues, "Message row {row}: {reason}")?;
        Ok(())
    }

    pub fn finish(
        mut self,
        config: &Config,
        threads: usize,
        failures: u64,
    ) -> Result<(), RuntimeError> {
        self.issues.flush()?;
        self.issues.get_ref().sync_all()?;
        let complete = self.rows > 0
            && threads > 0
            && self.unassigned == 0
            && self.decode_issues == 0
            && self.invalid_dates == 0
            && failures == 0;
        let date = |raw: Option<i64>| {
            raw.and_then(|raw| DateTime::<Utc>::from_timestamp(raw, 0))
                .map(|date| date.to_rfc3339())
                .unwrap_or_else(|| "Unknown".into())
        };
        let content = format!(
            "Status: {}\nThreads exported: {threads}\nSource message rows examined: {}\nOldest message (UTC): {}\nNewest message (UTC): {}\nUnassigned items: {}\nEmpty or undecodable bodies: {}\nFormatting failures: {failures}\nInvalid timestamps: {}\n\nHistory is limited to the selected backup and any CLI date/contact filters.\nReplies appear once in chronological order; reactions retain upstream in-context rendering. Attachments are not copied.\nSee export-issues.txt for item IDs. Missing Contacts names fall back to actual addresses.\n",
            if complete { "complete" } else { "partial" },
            self.rows,
            date(self.oldest),
            date(self.newest),
            self.unassigned,
            self.decode_issues,
            self.invalid_dates,
        );
        let mut file = File::create(config.options.export_path.join(REPORT))?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        eprintln!("{content}");
        if complete {
            fs::remove_file(config.options.export_path.join("_RUNNING.lock"))?;
            // The process wrapper (or launcher) finalizes the marker only after
            // decrypted temporary data cleanup and a successful child exit.
            Ok(())
        } else {
            Err(RuntimeError::InvalidOptions("Export is partial or contains no usable thread data. See export-report.txt and export-issues.txt.".into()))
        }
    }
}
