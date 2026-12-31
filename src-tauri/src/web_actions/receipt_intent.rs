// A receipt is workspace-local. Its only writer holds the atask lock and
// the web batch lease. This module never schedules work or calls a provider.
use super::*;
use crate::atask_lock::AtaskWorkspaceLock;
use crate::atomic_file::{write_atomic_private, PathTransactionParent};
use crate::today_outbox::{
    discard_unsent_web_record, unsent_web_record, web_action_record, OutboxRecord,
};

pub(super) fn applied_ledger_path(work: &Path) -> PathBuf {
    crate::today_store::today_dir(work).join("web-actions/applied.jsonl")
}

fn intent_path(work: &Path, id: &str) -> PathBuf {
    // The validated, canonical UUID is the only variable path component.
    applied_ledger_path(work).with_file_name(format!("{id}.json"))
}

pub(crate) fn pending(work: &Path, record: &OutboxRecord) -> Result<bool, String> {
    // Legacy outbox entries can carry opaque IDs. Never use those as paths.
    let Some(uuid) = record
        .web_action_id
        .as_deref()
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
    else {
        return Ok(false);
    };
    let id = uuid.to_string();
    let Some(row) = ledger_entry(work, &id)? else {
        return Ok(true);
    };
    Ok(!describes(record, row.operation, &row.task_path)
        || read_optional(&intent_path(work, &id), "Receipt intent")?.is_some())
}

fn describes(record: &OutboxRecord, operation: WebActionOperation, task: &str) -> bool {
    record.task_path == task
        && matches!(
            (operation, record.op),
            (WebActionOperation::Upsert, OutboxOp::Upsert)
                | (WebActionOperation::Complete, OutboxOp::Complete)
        )
}

fn hold(reason: impl std::fmt::Display) -> String {
    format!("Web action held: {reason}. Review the pending receipt, task and local web-actions records before retrying")
}

fn read_optional(path: &Path, label: &str) -> Result<Option<String>, String> {
    // The apply loop recognizes a hold by its leading prefix. Keep the file
    // context inside the cause so it does not append a second recovery step.
    let read_error = |e: std::io::Error| hold(format!("{label}: {e}"));
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => fs::read_to_string(path).map(Some).map_err(read_error),
        Ok(_) => Err(hold(format!("{label}: expected a regular evidence file"))),
        Err(e) => Err(read_error(e)),
    }
}

fn check_state_dirs(work: &Path) -> Result<(), String> {
    let today = crate::today_store::today_dir(work);
    for dir in [&today, &today.join("web-actions"), &today.join("outbox")] {
        match fs::symlink_metadata(dir) {
            Ok(meta) if meta.is_dir() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Ok(_) => return Err(hold("expected a real Today state directory")),
            Err(e) => return Err(hold(e)),
        }
    }
    Ok(())
}

fn digest(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value)
        .map(|bytes| revision_for(&bytes))
        .map_err(hold)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LedgerEntry {
    id: String,
    operation: WebActionOperation,
    task_path: String,
    applied_at: String,
    #[serde(default)]
    receipt_digest: Option<String>,
}

// Retain the original JSONL bytes, including legacy rows, when adding an ID.
// A bare legacy ID prevents replay but cannot by itself prove a content match.
fn ledger_entry(work: &Path, target: &str) -> Result<Option<LedgerEntry>, String> {
    check_state_dirs(work)?;
    let Some(raw) = read_optional(&applied_ledger_path(work), "applied.jsonl")? else {
        return Ok(None);
    };
    let mut found = None;
    for (index, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let invalid = |cause: String| hold(format!("applied.jsonl line {}: {cause}", index + 1));
        let row: LedgerEntry = serde_json::from_str(line).map_err(|e| invalid(e.to_string()))?;
        let id = uuid::Uuid::parse_str(&row.id)
            .map_err(|e| invalid(e.to_string()))?
            .to_string();
        DateTime::parse_from_rfc3339(&row.applied_at).map_err(|e| invalid(e.to_string()))?;
        validate_task_path(&row.task_path).map_err(invalid)?;
        if row
            .receipt_digest
            .as_ref()
            .is_some_and(|hash| hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(invalid("damaged ledger digest".into()));
        }
        if id == target && found.replace(row).is_some() {
            return Err(hold("conflicting ledger entries for this ID"));
        }
    }
    Ok(found)
}

pub(super) fn ledger_has(work: &Path, receipt: &Receipt) -> Result<bool, String> {
    let Some(row) = ledger_entry(work, &receipt.id)? else {
        return Ok(false);
    };
    let matches = match row.receipt_digest {
        Some(saved) => saved == digest(receipt)?,
        None => archived_match(work, receipt)?,
    };
    if !matches || row.operation != receipt.operation || row.task_path != receipt.task_path {
        return Err(hold(
            "the applied ID does not prove this receipt's contents",
        ));
    }
    Ok(true)
}

fn archived_match(work: &Path, receipt: &Receipt) -> Result<bool, String> {
    let root = work.join(APPLIED_ROOT);
    match fs::symlink_metadata(&root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(hold(e)),
        Ok(meta) if !meta.is_dir() => return Err(hold("invalid receipt archive")),
        Ok(_) => (),
    }
    let mut found = false;
    for entry in walkdir::WalkDir::new(root).min_depth(1).max_depth(2) {
        let entry = entry.map_err(hold)?;
        if entry.path_is_symlink() {
            return Err(hold("unexpected symlink in the receipt archive"));
        }
        if entry.depth() != 2 || entry.path().extension().and_then(|s| s.to_str()) != Some("yaml") {
            continue;
        }
        if !entry.file_type().is_file() {
            return Err(hold("invalid archived receipt file"));
        }
        let old =
            load_receipt(work, entry.path()).map_err(|_| hold("unreadable archived receipt"))?;
        if old.id == receipt.id {
            if old != *receipt {
                return Err(hold("another archived receipt uses this ID"));
            }
            found = true;
        }
    }
    Ok(found)
}

pub(super) fn ledger_append(work: &Path, receipt: &Receipt, now: &str) -> Result<(), String> {
    if ledger_has(work, receipt)? {
        return Ok(());
    }
    let path = applied_ledger_path(work);
    let mut raw = read_optional(&path, "applied.jsonl")?.unwrap_or_default();
    if !raw.is_empty() && !raw.ends_with('\n') {
        raw.push('\n');
    }
    let row = serde_json::json!({
        "id": receipt.id,
        "operation": receipt.operation,
        "taskPath": receipt.task_path,
        "appliedAt": now,
        "receiptDigest": digest(receipt)?,
    });
    raw.push_str(&row.to_string());
    raw.push('\n');
    write_atomic_private(&path, raw.as_bytes()).map_err(hold)?;
    #[cfg(test)]
    interruption("ledger")?;
    // An older receipt can have a proven result without an intent file.
    match fs::remove_file(intent_path(work, &receipt.id)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result.map_err(hold),
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReceiptIntent {
    receipt_digest: String,
    before: String,
    destination: String,
    after: String,
    ready_record: Option<String>,
    claimed: bool,
}

/// Only the submitting call can undo its own intent on a returned error.
/// A crash, unwind or failure after publication leaves the evidence intact.
pub(crate) struct PreparedIntent {
    parent: PathTransactionParent,
    path: PathBuf,
    bytes: Vec<u8>,
}

impl PreparedIntent {
    fn discard(self) -> Result<(), String> {
        self.parent.revalidate().map_err(hold)?;
        match read_optional(&self.path, "Receipt intent")? {
            None => Ok(()),
            Some(raw) if raw.as_bytes() == self.bytes => fs::remove_file(self.path).map_err(hold),
            Some(_) => Err(hold("the prepared intent changed before cleanup")),
        }
    }
}

/// Wrap only the first atomic write and its preconditions. Both note and
/// outbox writers return errors before publishing their staged file.
pub(crate) fn first_write(
    intent: Option<PreparedIntent>,
    publish: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    publish().map_err(|error| {
        if let Some(intent) = intent {
            if let Err(cleanup) = intent.discard() {
                return format!("{error}. Could not clear the unused intent. {cleanup}");
            }
        }
        error
    })
}

// Defer cleanup until normal claim, approval and destination checks have
// succeeded. The writer still owns the same workspace lock and path lease.
pub(crate) struct Attempt<'a> {
    pub(super) receipt: &'a Receipt,
    workspace: &'a AtaskWorkspaceLock,
    lease: &'a PathTransactionLease,
    retry: Option<Retry>,
}

struct Retry {
    row: OutboxRecord,
    intent: Option<ReceiptIntent>,
}

fn read_intent(path: &Path, receipt: &Receipt) -> Result<Option<ReceiptIntent>, String> {
    let Some(raw) = read_optional(path, "Receipt intent")? else {
        return Ok(None);
    };
    let (intent, check): (ReceiptIntent, String) = serde_json::from_str(&raw)
        .map_err(|e| hold(format!("cannot parse the receipt intent: {e}")))?;
    if digest(&intent)? != check || intent.receipt_digest != digest(receipt)? {
        return Err(hold("damaged intent or reused receipt ID"));
    }
    Ok(Some(intent))
}

fn ready_revision(record: &OutboxRecord) -> String {
    let mut ready = record.clone();
    ready.status = OutboxStatus::Ready;
    record_revision(&ready)
}

impl Attempt<'_> {
    pub(crate) fn prepare(
        &self,
        work: &Path,
        raw: &str,
        destination: &Path,
        updated: &str,
        record: Option<&OutboxRecord>,
        claimed: bool,
    ) -> Result<PreparedIntent, String> {
        let intent = ReceiptIntent {
            receipt_digest: digest(self.receipt)?,
            before: revision_for(raw),
            destination: rel_path_for(work, destination),
            after: revision_for(updated),
            ready_record: record.map(ready_revision),
            claimed,
        };
        validate_task_path(&intent.destination).map_err(hold)?;
        let path = intent_path(work, &self.receipt.id);
        let previous = read_intent(&path, self.receipt)?;
        if previous.as_ref() != self.retry.as_ref().and_then(|old| old.intent.as_ref()) {
            return Err(hold("the previous intent changed before publication"));
        }
        if let Some(retry) = &self.retry {
            let row = &retry.row;
            let mut expected = record
                .ok_or_else(|| hold("the note no longer has the outbox provider link"))?
                .clone();
            // Only the new allocation ID and the upsert's enqueue time vary.
            expected.id.clone_from(&row.id);
            if expected.op == OutboxOp::Upsert {
                expected.created_at.clone_from(&row.created_at);
                expected.updated_at.clone_from(&row.updated_at);
            }
            let expected_hash = ready_revision(&expected);
            if expected_hash != ready_revision(row) {
                return Err(hold(
                    "outbox provider, payload or timestamp disagrees with the original note",
                ));
            }
            // Compare the newly derived effect with all the saved fields,
            // normalizing only the outbox allocation identity.
            if let Some(mut old) = previous {
                old.ready_record = intent.ready_record.clone();
                if old != intent {
                    return Err(hold(
                        "the note, destination or claim no longer matches the prepared intent",
                    ));
                }
            }
            let source = work.join(&self.receipt.task_path);
            self.workspace.ensure_workspace(work)?;
            self.workspace.check_revision(&source, &intent.before)?;
            if source != destination {
                self.workspace.check_target(destination)?;
            }
            discard_unsent_web_record(self.lease, work, row, || {
                if ledger_has(work, self.receipt)?
                    || read_intent(&path, self.receipt)? != retry.intent
                {
                    return Err(hold("ledger or intent changed before retry"));
                }
                // Interruption here leaves the legacy unsent row, still
                // blocked from draining until explicit acknowledgement.
                if retry.intent.is_some() {
                    self.lease.ensure_covered([path.clone()])?;
                    fs::remove_file(&path).map_err(hold)?;
                    #[cfg(test)]
                    interruption("discard-intent")?;
                }
                Ok(())
            })?;
        }
        let bytes = serde_json::to_vec(&(&intent, digest(&intent)?)).map_err(hold)?;
        let directory = path
            .parent()
            .ok_or_else(|| hold("missing intent directory"))?;
        fs::create_dir_all(directory).map_err(hold)?;
        let parent = PathTransactionParent::capture(directory).map_err(hold)?;
        write_atomic_private(&path, &bytes).map_err(hold)?;
        #[cfg(test)]
        interruption("prepare")?;
        #[cfg(test)]
        PathTransactionLease::test_stage(std::slice::from_ref(&path), "web-action:prepared");
        Ok(PreparedIntent {
            parent,
            path,
            bytes,
        })
    }
}

/// The pre-intent writer committed an upsert by publishing the exact Ready
/// payload. Completion additionally requires the archived note. A local
/// timestamp or a "done" flag alone cannot prove either operation.
fn legacy_applied(
    work: &Path,
    receipt: &Receipt,
    row: &OutboxRecord,
    default_list: Option<&str>,
) -> Result<bool, String> {
    let unsent = unsent_web_record(row);
    let synced = row.status == OutboxStatus::Synced
        && !row.google_task_id.trim().is_empty()
        && row.attempts == 0
        && row.last_error.is_none()
        && row.next_retry_at.is_none()
        && DateTime::parse_from_rfc3339(&row.created_at).is_ok()
        && DateTime::parse_from_rfc3339(&row.updated_at).is_ok();
    if !unsent && !synced {
        return Err(hold(
            "outbox status or retry history leaves the provider outcome uncertain",
        ));
    }
    if row.calendar.is_some() || row.calendar_id.is_some() {
        return Err(hold("unexpected calendar fields in the task outbox row"));
    }
    let source = work.join(&receipt.task_path);
    let original = read_optional(&source, "Original task note")?;
    match receipt.operation {
        WebActionOperation::Upsert => {
            let raw = original.ok_or_else(|| hold("the original upsert note is missing"))?;
            if hash_blob(&source, raw.as_bytes())? != receipt.expected_task_blob_sha {
                return Err(hold("the upsert note no longer matches the receipt blob"));
            }
            let expected = upsert_draft(&raw, receipt, default_list);
            // Up to 1.1.40 the row got the link from the first spelling only.
            let fields = note_header(&raw);
            let older = (
                string_field(&fields, "googleTaskId").unwrap_or_default(),
                string_field(&fields, "googleTaskListId")
                    .or_else(|| super::default_list(default_list)),
            );
            let link = (&row.google_task_id, &row.google_task_list_id);
            if row.payload != expected.payload
                || link != (&expected.google_task_id, &expected.google_task_list_id)
                    && link != (&older.0, &older.1)
            {
                return Err(hold(
                    "outbox payload or provider link differs from the receipt note",
                ));
            }
            Ok(row.status != OutboxStatus::Prepared)
        }
        WebActionOperation::Complete => {
            let archive = crate::tasks::target_path_for_bucket(
                &work.join("tasks"),
                &source,
                TaskBucket::Archive,
            )?;
            if source == archive {
                return Err(hold(
                    "the legacy completion has indistinguishable source and archive paths",
                ));
            }
            let archived = read_optional(&archive, "Archived task note")?;
            if original.is_some() {
                if archived.is_some() || !unsent {
                    return Err(hold("the source note remains alongside an occupied archive or a sent outbox row"));
                }
                // The normal apply path must still prove the receipt blob,
                // destination and exact provider record before discarding it.
                return Ok(false);
            }
            let raw = archived
                .ok_or_else(|| hold("the source and expected archived note are missing"))?;
            if row.status == OutboxStatus::Prepared
                || row.payload.is_some()
                || hash_blob(&archive, raw.as_bytes())? != receipt.expected_task_blob_sha
                || has_task_claim(work, &archive)?
            {
                return Err(hold(
                    "the archived note and outbox do not prove a completed move",
                ));
            }
            let fields =
                normalize_task_frontmatter_aliases(yaml_to_json(&parse_frontmatter(&raw).meta));
            if string_field(&fields, "status").as_deref() != Some("done")
                || string_field(&fields, "done").is_none()
                || string_field(&fields, "completedAt").as_deref() != Some(&row.created_at)
                || row.google_task_id.is_empty()
                || string_field(&fields, "googleTaskId").as_deref() != Some(&row.google_task_id)
                || string_field(&fields, "googleTaskListId") != row.google_task_list_id
            {
                return Err(hold(
                    "archived note completion fields or provider link disagree with the outbox",
                ));
            }
            Ok(true)
        }
    }
}

/// None means the receipt is acknowledged. A retry retains its old evidence
/// until the fresh action passes all normal preconditions in prepare().
pub(super) fn replay<'a>(
    workspace: &'a AtaskWorkspaceLock,
    lease: &'a PathTransactionLease,
    work: &Path,
    receipt: &'a Receipt,
    default_list: Option<&str>,
    now: &str,
) -> Result<Option<Attempt<'a>>, String> {
    let attempt = |retry| {
        Some(Attempt {
            receipt,
            workspace,
            lease,
            retry,
        })
    };
    let acknowledged = ledger_has(work, receipt)?;
    let record = web_action_record(work, &receipt.id).map_err(hold)?;
    if record
        .as_ref()
        .is_some_and(|row| !describes(row, receipt.operation, &receipt.task_path))
    {
        return Err(hold("outbox operation or task disagrees with this receipt"));
    }
    let path = intent_path(work, &receipt.id);
    let intent = read_intent(&path, receipt)?;
    if acknowledged {
        if intent.is_some() {
            fs::remove_file(path).map_err(hold)?;
        }
        return Ok(None);
    }
    let Some(intent) = intent else {
        if archived_match(work, receipt)? {
            return Err(hold("archived receipt lacks a matching acknowledgement"));
        }
        let Some(row) = record else {
            return Ok(attempt(None));
        };
        if legacy_applied(work, receipt, &row, default_list)? {
            ledger_append(work, receipt, now)?;
            return Ok(None);
        }
        return Ok(attempt(Some(Retry { row, intent: None })));
    };
    validate_task_path(&intent.destination).map_err(hold)?;
    let source = work.join(&receipt.task_path);
    let destination =
        resolve_inside_vault(&work.to_string_lossy(), &intent.destination).map_err(hold)?;
    let current =
        read_optional(&destination, "Destination task note")?.map(|text| revision_for(&text));
    if receipt.operation == WebActionOperation::Complete && source != destination {
        if let Some(text) = read_optional(&source, "Original task note")? {
            if revision_for(&text) != intent.before || current.is_some() {
                return Err(hold(
                    "the completion note changed or its archive destination is occupied",
                ));
            }
            let row = record
                .ok_or_else(|| hold("no outbox row proves the prepared completion was unsent"))?;
            if !unsent_web_record(&row)
                || intent.ready_record.as_deref() != Some(&ready_revision(&row))
            {
                return Err(hold(
                    "outbox contents or delivery history differ from the unsent intent",
                ));
            }
            if archived_match(work, receipt)? {
                return Err(hold(
                    "a receipt was already archived without acknowledgement",
                ));
            }
            return Ok(attempt(Some(Retry {
                row,
                intent: Some(intent),
            })));
        }
    } else if intent.ready_record.is_none() && intent.before == intent.after {
        return Err(hold(
            "the pre- and post-action evidence is indistinguishable",
        ));
    }
    if intent.claimed {
        return Err(hold(
            "an interrupted completion also requires claim verification",
        ));
    }
    if current.as_deref() != Some(&intent.after)
        || record.as_ref().map(record_revision) != intent.ready_record
    {
        return Err(hold("task or outbox does not match the recorded result"));
    }
    ledger_append(work, receipt, now)?;
    Ok(None)
}

#[cfg(test)]
thread_local! {
    pub(super) static STOP_AT: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn interruption(stage: &str) -> Result<(), String> {
    STOP_AT.with(|stop| {
        if stop.get() == Some(stage) {
            stop.set(None);
            return Err(format!("injected interruption after {stage}"));
        }
        Ok(())
    })
}
