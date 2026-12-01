export interface VaultEntry {
  path: string;
  relPath: string;
  ownerWorkspacePath?: string | null;
  title: string;
  /** Raw YAML frontmatter as parsed from disk. Phase 0 surfaces all keys
   *  unmodified; Phase 1 will derive typed lenses (type, project, etc.)
   *  from this map without baking them into the Rust struct. */
  frontmatter: Record<string, unknown>;
  updatedAt: string | null;
  wordCount: number;
  snippet: string;
  fileKind: string;
  versionCount: number;
  /** Raw `[[wikilink]]` targets in this note's body + frontmatter, produced by
   *  the Rust scan. Used to compute backlinks. Optional — absent on older
   *  caches and in test fixtures. */
  links?: string[];
}

export interface DocumentPayload {
  path: string;
  relPath: string;
  title: string;
  content: string;
  body: string;
  meta: Record<string, unknown>;
  fileKind: string;
  revision?: string;
}

export interface VersionSnapshot {
  path: string;
  relPath: string;
  title: string;
  createdAt: string;
}

export interface CreatedDocument {
  path: string;
  relPath: string;
  title: string;
}

/** What qualified a file for a document delete plan (#441). */
export type DocumentDeleteKind =
  | "source"
  | "exportManifest"
  | "exportOutput"
  | "version"
  | "studioOutput"
  | "binderState"
  | "studioState"
  | "kgCache"
  | "exportUnlisted";

export interface DocumentDeleteItem {
  relPath: string;
  kind: DocumentDeleteKind;
  sizeBytes: number;
  isDir: boolean;
  /** The recorded link to the source that qualified this item. */
  evidence: string;
}

export interface DocumentDeletePlan {
  source: DocumentDeleteItem;
  derived: DocumentDeleteItem[];
  metadata: DocumentDeleteItem[];
  /** Found next to listed items but not linked to the source; never deleted. */
  kept: DocumentDeleteItem[];
  fingerprint: string;
}

export interface DocumentDeleteItemOutcome {
  relPath: string;
  kind: DocumentDeleteKind;
  status: "trashed" | "missing" | "failed";
  error: string | null;
}

export interface DocumentDeleteOutcome {
  sourceRelPath: string;
  items: DocumentDeleteItemOutcome[];
}

export type WorkspaceVisibility = "private" | "public";
export type WorkspaceProvider =
  | "local"
  | "googleDrive"
  | "oneDrive"
  | "sharePoint"
  | "nextcloud"
  | "obsidian"
  | "unknown";

/** The typed IPC error contract (Phase 3, ERR-02/ERR-04): the exhaustive list
 *  of codes the frontend branches on. Renaming an entry here without updating
 *  every `err.code === "<code>"` comparison fails `tsc -b` on this side, and
 *  renaming a value in `src-tauri/src/ipc_error.rs` without updating this
 *  array fails `types.test.ts`'s cross-language guard, which asserts the two
 *  sides agree - neither side's own pin test alone catches a one-sided
 *  rename. */
export const IPC_ERROR_CODES = [
  "skills_source_busy",
  "skills_source_stale",
  "skill_resolution_failed",
  "hwped_feature_requires_version",
  "today_conflict",
  "task_conflict",
  "document_conflict",
  "evidence_binder_revision_conflict",
  "web_action_repair_conflict",
  "meeting_source_revision_conflict",
  "document_delete_stale",
  "document_delete_refused",
] as const;
export type IpcErrorCode = (typeof IPC_ERROR_CODES)[number];

/** Wire shape a migrated Tauri command rejects with. */
export interface IpcErrorBody {
  code: string;
  message: string;
}

export type WorkspaceExternalWriter =
  | "gdrive"
  | "onedrive"
  | "sharepoint"
  | "nextcloud"
  | "mcp-obsidian";
export type WorkspaceWritePolicy = "direct" | "delegated" | "managed" | "readOnly";
export type ProviderPermissionSource = "manual" | "filesystem" | "api" | "unknown";

export interface WorkspaceCapabilities {
  canRead: boolean;
  canCreate: boolean;
  canModify: boolean;
  canDelete: boolean;
  canRenameMove: boolean;
  canShare: boolean;
  canManageMembers: boolean;
}

export interface ProviderPermissionSummary {
  role: string | null;
  source: ProviderPermissionSource;
  checkedAt: string | null;
  capabilities: WorkspaceCapabilities;
  warning?: string | null;
}

export interface WorkspaceRootEntry {
  label: string;
  path: string;
  visibility: WorkspaceVisibility;
  provider: WorkspaceProvider;
  providerId?: string | null;
  externalWriter?: WorkspaceExternalWriter | null;
  writePolicy: WorkspaceWritePolicy;
  permissionSummary?: ProviderPermissionSummary | null;
}

export interface WorkspaceRegistry {
  workspaces: WorkspaceRootEntry[];
  activeByVisibility: Record<WorkspaceVisibility, string | null>;
  hiddenDefaults: string[];
}

export interface AppError {
  message: string;
}

/** Git working-tree status of the active workspace. Returned by the Rust
 *  `git_status` command via shelling out to the user's git binary. */
export interface GitStatus {
  isRepo: boolean;
  modified: number;
  staged: number;
  untracked: number;
  /** False when badge polling intentionally skipped untracked enumeration. */
  untrackedKnown: boolean;
  clean: boolean;
  branch: string | null;
}

/** Per-file working-tree change. Returned by `git_changes`, capped at
 *  ~200 rows server-side. Renames surface the new path only. */
export interface GitFileChange {
  path: string;
  indexStatus: string;
  worktreeStatus: string;
  staged: boolean;
  untracked: boolean;
}

export interface GitSyncExcludedPath {
  path: string;
  reason: string;
}

export interface GitSyncRepo {
  path: string;
  relPath: string;
  branch: string | null;
  status: string;
  changes: number;
  paths: string[];
  clean: boolean;
  excluded: boolean;
  exclusionReason: string | null;
  isRoot: boolean;
  depth: number;
}

export interface GitSyncScanResult {
  syncRoot: string;
  confirmBeforeCommit: boolean;
  repos: GitSyncRepo[];
  excluded: GitSyncExcludedPath[];
}

export interface GitSyncPullResult {
  repoPath: string;
  stashed: boolean;
  stdout: string;
  stderr: string;
}

export interface GitSyncCommitPushResult {
  repoPath: string;
  committed: boolean;
  pushed: boolean;
  commitStdout: string;
  pushStdout: string;
}

export interface InboxDropItem {
  id: string;
  path: string;
  relPath: string;
  title: string;
  source: string;
  sizeBytes: number;
  receivedAt: string | null;
}

export interface InboxPathConfig {
  drop: string;
  items: string;
  pending: string;
  done: string;
  failed: string;
  duplicate: string;
  state: string;
  receipts: string;
}

export interface InboxNamingConfig {
  item_id_template: string;
  raw_dir: string;
  manifest_file: string;
  extracted_file: string;
  summary_file: string;
  route_file: string;
}

export interface InboxFileDropConfig {
  channel: string;
  drop_path: string;
  operation: "copy";
}

export interface InboxGmailConfig {
  enabled: boolean;
  scan_window_days: number;
  max_results: number;
  auto_refresh_ttl_seconds: number;
  unread_only: boolean;
  query: string;
  gws_path: string | null;
}

export interface OutlookMessage {
  id: string;
  from: string;
  subject: string;
  date: string;
  bodyPreview: string;
  webLink: string | null;
  categories: string[];
  isRead: boolean;
}

export interface OutlookDecisionRequest {
  messageId: string;
  decision: Extract<InboxDecisionValue, "accepted" | "rejected">;
}

export interface OutlookDecisionOutcome {
  messageId: string;
  decision: Extract<InboxDecisionValue, "accepted" | "rejected">;
  categoryName: string;
  archived: boolean;
  ok: boolean;
  error: string | null;
}

export interface TelegramMessage {
  id: string;
  chatId: string;
  chatTitle: string;
  sender: string;
  text: string;
  date: string;
  permalink: string | null;
}

export interface TelegramPollingStatus {
  running: boolean;
  intervalSeconds: number;
  lastStartedAt: string | null;
  lastFetchedAt: string | null;
  lastMessageCount: number;
  lastError: string | null;
}

export interface TelegramFetchOptions {
  workPath?: string | null;
  max?: number | null;
  pythonPath?: string | null;
  scriptPath?: string | null;
  sessionFile?: string | null;
  monitorConfigPath?: string | null;
  legacyAutoDrop?: boolean | null;
}

export interface TelegramDecisionOutcome {
  messageId: string;
  decision: Extract<InboxDecisionValue, "accepted" | "rejected">;
  targetPath: string | null;
  ok: boolean;
  error: string | null;
}

export interface StageOutcome {
  messageId: string;
  channel: string;
  provider: string;
  targetPath: string | null;
  ok: boolean;
  error: string | null;
}

export type ProviderAuthState =
  | "ok"
  | "auth_required"
  | "cli_missing"
  | "env_missing"
  | "error";

export interface TelegramLoginPaths {
  pythonPath: string;
  authPath: string;
  sessionFile: string;
  monitorConfigPath: string | null;
}

export interface ProviderAuthStatus {
  provider: "gws" | "mso" | "telegram" | string;
  state: ProviderAuthState | string;
  detail: string | null;
  cliPath: string | null;
  account: string | null;
  telegramLogin?: TelegramLoginPaths;
}

export interface TelegramPollingConfig {
  interval_seconds?: number | null;
  [extra: string]: unknown;
}

export interface TelegramMonitorChat {
  chat_id: number;
  name?: string | null;
  enabled: boolean;
  priority?: string | null;
  tags: string[];
  contexts: string[];
  profile?: string | null;
  [extra: string]: unknown;
}

export interface TelegramAuthConfigView {
  apiId: string | null;
  apiHash: string | null;
  hasApiHash: boolean;
  phone: string | null;
  selfId: string | null;
}

export interface TelegramNotificationTelegramView {
  botToken: string | null;
  hasBotToken: boolean;
  chatId: string | null;
}

export interface TelegramMonitorConfigView {
  path: string;
  exists: boolean;
  warnings: string[];
  telegram: TelegramAuthConfigView;
  polling: TelegramPollingConfig;
  chats: TelegramMonitorChat[];
  notification: {
    telegram: TelegramNotificationTelegramView;
  };
}

export interface TelegramMonitorConfigSave {
  telegram: {
    apiId: string | null;
    apiHash: string | null;
    phone: string | null;
    selfId: string | null;
  };
  polling: TelegramPollingConfig;
  chats: TelegramMonitorChat[];
  notification: {
    telegram: {
      botToken: string | null;
      chatId: string | null;
    };
  };
}

export interface ProjectPickerEntry {
  id: string;
  name: string;
  path: string;
  status: string;
  vaultNote?: string | null;
}

/// `scan_project_activity` 한 행. 프로젝트별 최근 회의일과 최근 파일 활동만 담는다.
/// 태스크 집계는 프론트에서 Tasks 모드와 같은 매칭으로 계산한다.
export interface ProjectActivityRow {
  id: string;
  path: string;
  lastMeetingDay: string | null;
  lastActivityAt: string | null;
}

export interface ProjectActivityReport {
  generatedAt: string;
  rows: ProjectActivityRow[];
  warnings: string[];
  elapsedMs: number;
}

export interface InboxChannelConfig {
  provider: string;
  skill?: string | null;
  kind: string;
  drop_paths: string[];
  source_kinds?: Record<string, string>;
  dedupe: string;
  [extra: string]: unknown;
}

export interface InboxRuntimeConfig {
  root: string;
  schema_version?: number | null;
  paths: InboxPathConfig;
  naming: InboxNamingConfig;
  file_drop: InboxFileDropConfig;
  gmail: InboxGmailConfig;
  dedupe?: Record<string, unknown>;
  channels: Record<string, InboxChannelConfig>;
  processing?: Record<string, unknown>;
  hooks?: Record<string, unknown>;
  [extra: string]: unknown;
}

export interface InboxEntry {
  id: string;
  kind: "dropFile" | "pendingItem";
  path: string;
  relPath: string;
  title: string;
  channel: string;
  sourceKind: string | null;
  dropPath: string | null;
  configuredRoot: string;
  itemId: string | null;
  status: string | null;
  manifestPath: string | null;
  summaryPath: string | null;
  routePath: string | null;
  sizeBytes: number;
  receivedAt: string | null;
  /** Who staged the item. Always set: "auto" or "manual", never absent. */
  intakeMode: InboxIntakeMode;
}

export type InboxIntakeMode = "auto" | "manual";

export type InboxProcessedStatus = "done" | "failed" | "duplicate";

export interface InboxProcessedItem {
  id: string;
  status: InboxProcessedStatus | string;
  channel: string;
  provider: string | null;
  kind: string | null;
  receivedAt: string | null;
  itemDir: string;
  manifestPath: string;
  summaryPath: string | null;
  routePath: string | null;
  extractedPath: string | null;
  title: string;
  description: string | null;
  project: string | null;
  classification: string | null;
  routeStatus: string | null;
  summaryPreview: string;
  rawFileCount: number;
  updatedAt: string | null;
  error: string | null;
}

export interface InboxProcessedSnapshot {
  items: InboxProcessedItem[];
  counts: Record<string, number>;
}

export interface InboxProcessedRawFile {
  path: string;
  relPath: string;
  sizeBytes: number;
}

export interface InboxProcessedItemDetail {
  item: InboxProcessedItem;
  manifestText: string;
  summaryText: string | null;
  routeText: string | null;
  extractedText: string | null;
  extractedTruncated: boolean;
  rawFiles: InboxProcessedRawFile[];
}

/** Latest digest summary for a source channel (from `_state/digests/*.md`). */
export interface InboxSourceDigest {
  generatedAt: string | null;
  itemsTotal: number | null;
  itemsHigh: number | null;
  itemsMed: number | null;
  itemsLow: number | null;
  threads: number | null;
  windowStart: string | null;
  windowEnd: string | null;
  note: string | null;
}

/** Per-source processing run state (from `_state/sync-cursors.jsonl` + digests). */
export interface InboxSourceRun {
  channel: string;
  provider: string | null;
  account: string | null;
  lastRunAt: string | null;
  lastRunKind: string | null;
  lastInternalDateIso: string | null;
  itemsFetched: number | null;
  itemsNew: number | null;
  digest: InboxSourceDigest | null;
}

export interface InboxAcceptRequest {
  id: string;
  targetFolder?: string | null;
}

/** One confirmed routing decision for the inbox batch review flow. Mirrors
 *  `InboxApplyDecision` in `src-tauri/src/inbox.rs`. `itemDir` is the pending
 *  item directory (workspace-relative or absolute inside the inbox). */
export interface InboxApplyDecision {
  itemDir: string;
  /** "accept" promotes the item (filing raw originals into `destination` then
   *  moving the item dir to `done/`); "reject" moves it to `rejected/`. */
  decision: "accept" | "reject";
  /** Workspace-relative project folder for raw originals (accept only). */
  destination?: string | null;
  classification?: string | null;
  project?: string | null;
}

export interface InboxDecisionOutcome {
  id: string;
  decision: InboxDecisionValue;
  sourcePath: string;
  targetPath: string | null;
  fileName: string | null;
  ok: boolean;
  error: string | null;
}

export type InboxDecisionValue = "pending" | "accepted" | "rejected";

export type InboxTrashKind = "dropFile" | "pendingItem" | "processedItem";

export interface InboxTrashTarget {
  id: string;
  kind: InboxTrashKind;
  path: string;
}

export interface InboxTrashOutcome {
  id: string;
  kind: InboxTrashKind;
  originalPath: string;
  ok: boolean;
  error: string | null;
}

export interface ScanOptions {
  includeDotFolders: string[];
}

export interface InboxDropStageOutcome {
  id: string;
  sourcePath: string;
  targetPath: string | null;
  fileName: string | null;
  channel: string;
  dropPath: string;
  ok: boolean;
  error: string | null;
}

export interface InboxDropStageRequest {
  channel?: string | null;
  dropPath?: string | null;
  sourcePaths: string[];
}

/** Live filesystem event from the Rust `notify` watcher. Element of the
 *  batched `inbox://file_events` Tauri event payload; mirrors
 *  `InboxFileEvent` in `src-tauri/src/inbox_watcher.rs`. */
export interface InboxFileEvent {
  vaultPath: string;
  absPath: string;
  relPath: string;
  source: string;
  /** "added" | "modified" | "removed". */
  kind: string;
}

/** Classifier output. Mirrors `Classification` in
 *  `src-tauri/src/inbox_classifier.rs`. */
export interface InboxClassification {
  /** "task" | "reference" | "meeting" | "admin" | "noise". */
  category: string;
  summary: string;
  suggestedFolder: string | null;
  extractedDate: string | null;
}

/** Gmail message envelope from `gws gmail +triage --format json`. */
export interface GmailMessage {
  id: string;
  from: string;
  subject: string;
  date: string;
}

export interface GmailDecisionRequest {
  messageId: string;
  decision: Extract<InboxDecisionValue, "accepted" | "rejected">;
}

export interface GmailDecisionOutcome {
  messageId: string;
  decision: Extract<InboxDecisionValue, "accepted" | "rejected">;
  labelName: string;
  archived: boolean;
  ok: boolean;
  error: string | null;
}

export interface ApprovalBinding {
  logicalTarget: string;
  payloadHash: string;
  sourceRunId: string | null;
  sourceRevision: string;
  baseRevision: string;
  policyRevision: string;
}

export interface ApprovalRequest {
  binding?: ApprovalBinding | null;
  id: string;
  kind: string;
  summary: string;
  target: string | null;
  payloadPreview: string | null;
  autoApproved: boolean;
}

export type ApprovalDecision = "pending" | "approved" | "rejected";

export type MissionStatus = "running" | "idle" | "done" | "failed" | "stopped";

export interface InboxProcessMissionMetadata {
  origin: "inboxProcess";
  /** Agent that owns this run — the join key the Agents pane groups by. */
  agentId?: string | null;
  /** First/primary channel (kept for back-compat with `inboxProcessChannel`). */
  channel: string;
  /** All distinct channels covered by a bundled review-flow run. */
  channels?: string[];
  /** When true, Maru renders the meetings/tasks-style review + confirm flow. */
  reviewFlow?: boolean;
  /** Free-text guidance the user typed at Process time, if any. */
  processingContext?: string;
  inputPaths: string[];
  workspacePath?: string | null;
  skillName?: string | null;
  runtime?: string | null;
  permissionMode?: string | null;
  sourceKind?: string | null;
  parentRunId?: string | null;
}

export interface SkillMissionMetadata {
  origin?: string | null;
  /** Agent that owns this run — the join key the Agents pane groups by. */
  agentId?: string | null;
  skillName?: string | null;
  runtime?: string | null;
  permissionMode?: string | null;
  workspacePath?: string | null;
  inputPaths?: string[];
  sourceKind?: string | null;
  parentRunId?: string | null;
}

export type MissionMetadata = InboxProcessMissionMetadata | SkillMissionMetadata | Record<string, unknown>;

export interface MissionRecord {
  id: string;
  kind: string;
  startedAt: string;
  lastOutputAt: string;
  status: MissionStatus;
  exitCode: number | null;
  outputLogPath: string | null;
  metadata?: MissionMetadata | null;
}

export interface MissionLogTail {
  invocationId: string;
  lines: string[];
}

export interface MeetingNoteRow {
  path: string;
  relPath: string;
  fileName: string;
  sizeBytes: number;
  updatedAt: string | null;
  frontmatter: Record<string, unknown>;
}

export interface MeetingMetadata {
  relPath: string;
  frontmatter: Record<string, unknown>;
  tags: string[];
  attendees: string[];
  date: string | null;
  preview: string;
  lineCount: number;
  charCount: number;
}

export interface MeetingGuides {
  quickStart: string | null;
  glossary: string | null;
  people: string | null;
  tagStandards: string | null;
  notesGuidelines: string | null;
}

export interface MeetingsLogLineRecord {
  raw: string;
  ts: string | null;
  event: string;
  runId: string | null;
  status: string | null;
  skill: string | null;
  target: string | null;
  payload: Record<string, unknown> | null;
  legacy: boolean;
}

export type TaskBucket = "active" | "backlog" | "archive" | "calendar";
export type TaskStatus = "active" | "in-progress" | "done" | "cancelled" | "backlog";

export interface TaskNoteRow {
  path: string;
  relPath: string;
  fileName: string;
  displayTitle?: string | null;
  bucket: TaskBucket;
  sizeBytes: number;
  updatedAt: string | null;
  frontmatter: Record<string, unknown>;
}

export interface TaskMetadata {
  relPath: string;
  frontmatter: Record<string, unknown>;
  body: string;
  preview: string;
  lineCount: number;
  charCount: number;
  tags: string[];
}

export interface CreateTaskDraft {
  slug: string;
  title: string;
  frontmatter: Record<string, unknown>;
  body: string;
  bucket: TaskBucket;
}

export interface TaskSchedulePatch {
  project?: string | null;
  priority?: string | null;
  due?: string | null;
  calendarStart?: string | null;
  calendarEnd?: string | null;
  estimateMinutes?: number | null;
}

export interface TaskDetailsPatch extends TaskSchedulePatch {
  title?: string;
  status?: TaskStatus;
  body?: string;
}

export interface TasksLogLineRecord {
  raw: string;
  ts: string | null;
  event: string;
  runId: string | null;
  status: string | null;
  skill: string | null;
  target: string | null;
  payload: Record<string, unknown> | null;
  legacy: boolean;
}

/** Per-workspace inbox configuration persisted at `<workspace>/.maru/inbox.json`. */
export interface InboxSettings {
  /** Workspace-relative path to the inbox root directory. */
  inboxRoot: string;
  /** Source folder names that should be classified. Empty means no filter. */
  sources: string[];
  /** Optional absolute path to the `gws` CLI binary. */
  gwsPath: string | null;
}

export type FileStoreOperation = "copy" | "move";
export type FileQueueSourceKind = "file" | "directory";

export interface FileQueueSourceInfo {
  path: string;
  sourceRelPath: string;
  fileName: string;
  sourceKind: FileQueueSourceKind;
}

export interface StoredFileOutcome {
  sourcePath: string;
  targetPath: string;
  fileName: string;
  operation: FileStoreOperation;
}

export interface WorkspaceFileEntry {
  path: string;
  relPath: string;
  name: string;
  extension: string | null;
  fileKind: string;
  sizeBytes: number;
  updatedAt: string | null;
  gitTracked: boolean;
  binary: boolean;
}

export interface ContentSearchOptions {
  caseSensitive: boolean;
  wholeWord: boolean;
  regex: boolean;
  include: string[];
  exclude: string[];
  includeDotFolders?: string[];
}

export interface ContentSearchMatch {
  /** One-based source line number. */
  line: number;
  text: string;
  /** JavaScript UTF-16 `[start, end]` ranges. */
  ranges: [number, number][];
}

export interface ContentSearchFile {
  path: string;
  relPath: string;
  matches: ContentSearchMatch[];
}

export interface ContentSearchResult {
  files: ContentSearchFile[];
  fileCount: number;
  totalMatches: number;
  truncated: boolean;
}

export type WorkspaceEntryKind = "file" | "directory" | "symlink";
export type WorkspaceEntryTargetKind = "file" | "directory" | "missing";

export interface WorkspaceEntryNode {
  kind: WorkspaceEntryKind;
  targetKind: WorkspaceEntryTargetKind | null;
  path: string;
  relPath: string;
  parentRelPath: string;
  name: string;
  extension: string | null;
  fileKind: string;
  sizeBytes: number;
  updatedAt: string | null;
  gitTracked: boolean;
  binary: boolean;
}

export interface WorkspaceEntriesSnapshot {
  revision: string;
  entries: WorkspaceEntryNode[];
}

export type WorkspaceMutationStatus = "done" | "error";

export interface WorkspaceMutationOutcome {
  sourcePath: string | null;
  targetPath: string | null;
  name: string;
  status: WorkspaceMutationStatus;
  error: string | null;
}

export interface FileQueueApplyItem {
  id: string;
  sourcePath: string;
  sourceKind: FileQueueSourceKind;
  targetDir: string;
  operation: FileStoreOperation;
}

export interface FileQueueApplyOutcome {
  id: string;
  sourcePath: string;
  targetPath: string;
  fileName: string;
  operation: FileStoreOperation;
}

export type FileQueueStatus = "queued" | "done" | "error";

export interface FileQueueItem extends FileQueueApplyItem {
  sourceRelPath: string;
  fileName: string;
  status: FileQueueStatus;
  targetPath?: string | null;
  message?: string | null;
}

export type MemoFormat = "plain" | "markdown";

export interface MemoEntry {
  name: string;
  path: string;
  format: MemoFormat;
  updatedAt: string | null;
  sizeBytes: number;
  preview: string;
}

export interface MemoDocument extends MemoEntry {
  content: string;
}

export type ScratchpadCollection = "ideation" | "memos" | "temp" | "drafts";
export type ScratchpadSource =
  | "maru"
  | "claude"
  | "codex"
  | "kiro"
  | "kimi"
  | "manual"
  | "other";
export type IdeationStage = "seed" | "developing" | "proposal" | "archive";

export interface ScratchpadEntry {
  collection: ScratchpadCollection;
  relativePath: string;
  name: string;
  source: ScratchpadSource;
  ideationStage?: IdeationStage | null;
  format: MemoFormat;
  updatedAt?: string | null;
  sizeBytes: number;
  preview: string;
  revision: string;
  stale: boolean;
  editable: boolean;
}

export interface ScratchpadDocument extends ScratchpadEntry {
  content: string;
}

export interface TempCleanupCandidate {
  relativePath: string;
  sizeBytes: number;
  updatedAt?: string | null;
  revision: string;
  stale: boolean;
}

export interface TempCleanupSelection {
  relativePath: string;
  revision: string;
}

export interface TempCleanupSkipped {
  relativePath: string;
  reason: string;
}

export interface TempCleanupResult {
  trashed: string[];
  skipped: TempCleanupSkipped[];
}

export interface ScratchpadMigrationResult {
  migrated: string[];
  skipped: TempCleanupSkipped[];
  markerPath?: string;
}

export interface ScratchpadChangedEvent {
  workPath: string;
  paths: string[];
  generation: number;
}

export interface ScratchpadWatcherErrorEvent {
  workPath: string;
  message: string;
  generation: number;
}

// === Drafts (AI-generated task/idea drafts, unconfirmed) ===

export type DraftKind = "task" | "idea" | "implementation";
export type DraftStatus = "new" | "in-review" | "accepted" | "discarded";
export type DraftImportance = "high" | "medium" | "low";
export type DraftPromoteTarget = "document" | "task";

export interface DraftEntry {
  id: string;
  kind: DraftKind;
  title: string;
  status: DraftStatus;
  importance?: DraftImportance | null;
  confidence?: number | null;
  source: ScratchpadSource;
  originRefs: string[];
  bodyPath: string;
  promotedTo?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface DraftDocument extends DraftEntry {
  content: string;
}

export interface DraftsChangedEvent {
  workPath: string;
  draftId?: string | null;
}

// === Gap analysis (promoted draft vs. frozen baseline) ===

export type GapHunkType = "external-info" | "direct-edit" | "cross-doc-reference" | "formatting";

export type GapHunkOp = "equal" | "insert" | "delete" | "replace";

export interface GapDiffLine {
  /** " " context, "-" removed from baseline, "+" added in promoted doc. */
  kind: " " | "-" | "+";
  text: string;
}

export interface GapHunk {
  op: GapHunkOp;
  /** 1-based first affected baseline line; for pure insertions the baseline line after which content was added. */
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  lines: GapDiffLine[];
  hunkType: GapHunkType;
  evidence: string[];
}

export interface GapTypeCounts {
  externalInfo: number;
  directEdit: number;
  crossDocReference: number;
  formatting: number;
}

export interface GapSummary {
  totalHunks: number;
  addedLines: number;
  removedLines: number;
  byType: GapTypeCounts;
}

export interface GapReport {
  draftId: string;
  draftTitle: string;
  promotedTo: string;
  baselineHash?: string | null;
  analyzedAt: string;
  hunks: GapHunk[];
  summary: GapSummary;
}

export interface GapLogEntry {
  at: string;
  draftId: string;
  promotedTo: string;
  addedLines: number;
  removedLines: number;
  byType: GapTypeCounts;
  hunkCount: number;
  /** Provenance, absent on rows written before it was recorded. */
  baselineHash?: string;
  /** Baseline size, so churn can be read against the document it belongs to. */
  baselineLines?: number;
  draftKind?: string;
  /** AI runtime that produced the draft. */
  generatedBy?: string;
}

export interface GapReportSummary {
  draftId: string;
  title: string;
  promotedTo: string;
  promotedAt: string;
  hasBaseline: boolean;
  hasDocument: boolean;
}

// === Knowledge-graph reference mapping (kg_refs) ===

export type KgRefMatchKind = "wikilink" | "entity";

export interface KgRefSpan {
  /** UTF-8 BYTE offset of the span start in the raw document content (what
   *  readDocument returns) — not a JS string char index. */
  start: number;
  /** UTF-8 byte offset one past the span end. */
  end: number;
  /** 0-based blank-line-separated block index of the span start, counted over
   *  the whole raw document (the frontmatter block counts as paragraph 0). */
  paragraph: number;
}

export interface KgNodeRef {
  /** Vault-relative path of the referenced note (matches GraphNode.relPath). */
  nodePath: string;
  nodeTitle: string;
  matchKind: KgRefMatchKind;
  spans: KgRefSpan[];
}

export interface DocumentRefMap {
  /** Vault-relative document path (forward slashes). */
  docPath: string;
  /** sha256 hex of the raw document bytes at compute time. */
  docHash: string;
  /** sha256 hex of the vault scan cache file at compute time. */
  vaultStamp: string;
  refs: KgNodeRef[];
  computedAt: string;
}

// === Scheduler (recurring skill missions) ===

export interface SchedulerSchedule {
  id: string;
  name: string;
  skillId: string;
  runtime: string;
  prompt: string;
  hour: number;
  minute: number;
  /** 0 = Sunday .. 6 = Saturday; empty means daily. */
  daysOfWeek: number[];
  enabled: boolean;
  /** Agent this schedule runs; its current config wins at dispatch. */
  agentId?: string | null;
  lastRunAt?: string | null;
  nextRunAt?: string | null;
}

export interface SchedulerScheduleInput {
  name: string;
  skillId: string;
  runtime: string;
  prompt: string;
  hour: number;
  minute: number;
  daysOfWeek?: number[];
  enabled?: boolean;
  agentId?: string | null;
}

export interface SchedulerChangedEvent {
  workPath: string;
}

export interface SchedulerFiredEvent {
  workPath: string;
  scheduleId: string;
  invocationId: string;
}

export interface SchedulerErrorEvent {
  workPath: string;
  scheduleId: string;
  message: string;
}

// === Workspace pairing + .maru/ system mode ===

export interface WorkspaceOwner {
  name?: string | null;
  affiliation?: string | null;
  roles?: string[];
  emails?: Record<string, string>;
  github?: string | null;
}

export interface WorkspacePaths {
  primary?: string | null;
  vault?: string | null;
  mirror?: string | null;
  "private"?: string | string[] | null;
  "public"?: string | string[] | WorkspacePublicPathSpec | WorkspacePublicPathSpec[] | null;
}

export interface WorkspacePublicPathSpec {
  label?: string | null;
  path: string;
  provider?: WorkspaceProvider | null;
  providerId?: string | null;
  externalWriter?: WorkspaceExternalWriter | null;
  writePolicy?: WorkspaceWritePolicy | null;
  role?: string | null;
}

export interface WorkspaceConfig {
  version: number;
  owner?: WorkspaceOwner | null;
  paths: WorkspacePaths;
  ssot?: Record<string, string>;
  skills?: Record<string, unknown>;
  io?: Record<string, unknown>;
  inbox?: Record<string, unknown>;
  /** Unmodelled keys in workspace.config.yaml are surfaced here. */
  [extra: string]: unknown;
}

export interface SecretsRootStatus {
  workPath: string;
  primaryRoot: string;
  primaryExists: boolean;
  legacyPath: string;
  legacyExists: boolean;
  legacyKind: string;
  legacyTarget: string | null;
}

export interface SecretInventoryItem {
  relPath: string;
  absPath: string;
  root: string;
  kind: string;
  sizeBytes: number;
  mode: string | null;
  permissionsOk: boolean;
  symlinkTarget: string | null;
}

export interface SecretCandidate {
  relPath: string;
  absPath: string;
  reason: string;
  recommendedRelPath: string;
  recommendedAbsPath: string;
}

export interface SecretIssue {
  severity: string;
  code: string;
  path: string | null;
  message: string;
}

export interface SecretsScanReport {
  ok: boolean;
  root: SecretsRootStatus;
  managed: SecretInventoryItem[];
  candidates: SecretCandidate[];
  legacySymlinks: SecretCandidate[];
  issues: SecretIssue[];
}

export interface SecretsMigrationAction {
  action: string;
  sourcePath: string | null;
  targetPath: string | null;
  relPath: string | null;
  status: string;
}

export interface SecretsMigrationReport {
  applied: boolean;
  ok: boolean;
  scan: SecretsScanReport;
  actions: SecretsMigrationAction[];
}

export interface SecretTextDocument {
  relPath: string;
  absPath: string;
  contents: string;
  sizeBytes: number;
  mode: string | null;
}

export interface WorkspaceDetect {
  workPath: string;
  configPath: string;
  config: WorkspaceConfig;
  resolvedPrivatePath: string | null;
  resolvedPrivateExists: boolean;
  resolvedPublicPath: string | null;
  resolvedPublicExists: boolean;
  publicWorkspaces?: Array<{
    label: string;
    path: string;
    exists: boolean;
    provider: WorkspaceProvider;
    providerId?: string | null;
    externalWriter?: WorkspaceExternalWriter | null;
    writePolicy: WorkspaceWritePolicy;
    role?: string | null;
  }>;
}

export interface WorkspaceSummary {
  root: string;
  privateLabel: string | null;
  privatePath: string | null;
  publicLabel: string | null;
  publicPath: string | null;
}

export interface RegisterWorkspaceOutcome {
  workspaceRegistry: WorkspaceRegistry;
  privateWorkspacePath: string;
  publicWorkspacePath: string | null;
}

export interface MaruWorkspaceMeta {
  version: number;
  workPath: string;
  pairedVaultPath: string | null;
  ownerName: string | null;
  locale: string | null;
  /** "pkm" | "inbox" | "system" */
  lastActiveMode: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface MaruWorkspaceMetaPatch {
  /** v1 semantics: pass a string to set the field. Omitting (or
   *  passing `null`/`undefined`) leaves the existing value unchanged.
   *  Clearing a field is not yet supported through this patch. */
  pairedVaultPath?: string | null;
  ownerName?: string | null;
  locale?: string | null;
  lastActiveMode?: string | null;
}

export interface RuleEntry {
  name: string;
  title: string;
  enabled: boolean;
  scope: string | null;
  origin: string | null;
  updatedAt: string | null;
}

export interface RuleDocument {
  name: string;
  relPath: string;
  content: string;
  title: string;
  enabled: boolean;
}

export interface TemplateEntry {
  name: string;
  title: string;
  docType: string | null;
  origin: string | null;
  updatedAt: string | null;
}
