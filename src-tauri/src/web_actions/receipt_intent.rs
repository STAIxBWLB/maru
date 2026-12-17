// A receipt is workspace-local. Its only writer holds the atask lock and
// the web batch lease. This module never schedules work or calls a provider.
use super::*;
use crate::atomic_file::{write_atomic_private, PathTransactionParent};
use crate::today_outbox::{web_action_record, OutboxRecord};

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
        || read_optional(&intent_path(work, &id))?.is_some())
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

fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => fs::read_to_string(path).map(Some).map_err(hold),
        Ok(_) => Err(hold("expected a regular evidence file")),
        Err(e) => Err(hold(e)),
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
    let Some(raw) = read_optional(&applied_ledger_path(work))? else {
        return Ok(None);
    };
    let mut found = None;
    for line in raw.lines().filter(|line| !line.trim().is_empty()) {
        let row: LedgerEntry = serde_json::from_str(line).map_err(hold)?;
        let id = uuid::Uuid::parse_str(&row.id).map_err(hold)?.to_string();
        DateTime::parse_from_rfc3339(&row.applied_at).map_err(hold)?;
        validate_task_path(&row.task_path).map_err(hold)?;
        if row
            .receipt_digest
            .as_ref()
            .is_some_and(|hash| hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(hold("damaged ledger digest"));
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
    let mut raw = read_optional(&path)?.unwrap_or_default();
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
    fs::remove_file(intent_path(work, &receipt.id)).map_err(hold)
}

#[derive(Serialize, Deserialize)]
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
        match read_optional(&self.path)? {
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

impl Receipt {
    pub(crate) fn prepare(
        &self,
        work: &Path,
        raw: &str,
        destination: &Path,
        updated: &str,
        record: Option<&OutboxRecord>,
        claimed: bool,
    ) -> Result<PreparedIntent, String> {
        let ready_record = record.map(|record| {
            let mut ready = record.clone();
            ready.status = OutboxStatus::Ready;
            record_revision(&ready)
        });
        let intent = ReceiptIntent {
            receipt_digest: digest(self)?,
            before: revision_for(raw),
            destination: rel_path_for(work, destination),
            after: revision_for(updated),
            ready_record,
            claimed,
        };
        validate_task_path(&intent.destination).map_err(hold)?;
        let path = intent_path(work, &self.id);
        if read_optional(&path)?.is_some() {
            return Err(hold("an earlier attempt still needs review"));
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

/// None means there is no history and the caller may attempt a new action.
/// Neither a prepared outbox row nor a task's status alone proves completion.
pub(super) fn replay(
    work: &Path,
    receipt: &Receipt,
    now: &str,
) -> Result<Option<WebActionState>, String> {
    let acknowledged = ledger_has(work, receipt)?;
    let record = web_action_record(work, &receipt.id).map_err(hold)?;
    if record
        .as_ref()
        .is_some_and(|row| !describes(row, receipt.operation, &receipt.task_path))
    {
        return Err(hold("outbox operation or task disagrees with this receipt"));
    }
    let path = intent_path(work, &receipt.id);
    let intent = read_optional(&path)?
        .map(|raw| {
            let (intent, check): (ReceiptIntent, String) =
                serde_json::from_str(&raw).map_err(hold)?;
            if digest(&intent)? != check || intent.receipt_digest != digest(receipt)? {
                return Err(hold("damaged intent or reused receipt ID"));
            }
            Ok(intent)
        })
        .transpose()?;
    if acknowledged {
        if intent.is_some() {
            fs::remove_file(path).map_err(hold)?;
        }
        return Ok(Some(WebActionState::Skipped));
    }
    let Some(intent) = intent else {
        if record.is_some() || archived_match(work, receipt)? {
            return Err(hold(
                "existing outbox or archive lacks a matching acknowledgement",
            ));
        }
        return Ok(None);
    };
    validate_task_path(&intent.destination).map_err(hold)?;
    let source = work.join(&receipt.task_path);
    let destination =
        resolve_inside_vault(&work.to_string_lossy(), &intent.destination).map_err(hold)?;
    let current = read_optional(&destination)?.map(|text| revision_for(&text));
    if intent.claimed {
        return Err(hold(
            "an interrupted completion also requires claim verification",
        ));
    }
    if receipt.operation == WebActionOperation::Complete && source != destination {
        if let Some(text) = read_optional(&source)? {
            return Err(hold(if revision_for(&text) == intent.before {
                "completion was prepared but the original note is still present"
            } else {
                "completion was interrupted before archive or the source changed"
            }));
        }
    } else if intent.ready_record.is_none() && intent.before == intent.after {
        return Err(hold(
            "the pre- and post-action evidence is indistinguishable",
        ));
    }
    if current.as_deref() != Some(&intent.after)
        || record.as_ref().map(record_revision) != intent.ready_record
    {
        return Err(hold("task or outbox does not match the recorded result"));
    }
    ledger_append(work, receipt, now)?;
    Ok(Some(WebActionState::Skipped))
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
