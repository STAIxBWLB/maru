import { normalizeIpcError } from "./ipcError";
import { invoke } from "@tauri-apps/api/core";
import { invokeE2EOverride } from "./e2eInvoke";
import type { MissionMetadata } from "./types";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

const isTauri = () =>
  typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);

export const SKILL_PROPOSAL_APPLY_APPROVAL_KIND = "agent.proposal.apply";

const MOCK_BUILTIN_SKILLS = [
  "meeting-notes",
  "meeting-source-review",
  "vault-extract",
  "vault-connect",
  "task-management",
  "gaejosik",
  "inbox-process",
  "ideation-drafts",
].map((name): SkillRecord => ({
  id: `mock:${name}`,
  sourceId: "mock-builtin",
  name,
  relPath: `skills/${name}/SKILL.md`,
  absPath: `mock://skills/${name}/SKILL.md`,
  title: name,
  description: null,
  runtime: null,
  category: null,
  tier: "core",
  valid: true,
  validationErrors: [],
  editable: false,
  dirty: false,
  contentHash: null,
  savedHash: null,
}));

export type SkillDispatchRuntime = "claude" | "codex" | "kimi" | "kiro";
export type SkillTier = "core" | "public" | "private" | "imported" | "managed";

export interface SkillRecord {
  id: string;
  sourceId: string;
  name: string;
  relPath: string;
  absPath: string;
  title: string;
  description?: string | null;
  runtime?: string | null;
  category?: string | null;
  tier: SkillTier | string;
  valid?: boolean;
  validationErrors?: string[];
  editable: boolean;
  dirty: boolean;
  contentHash?: string | null;
  savedHash?: string | null;
}

export interface SkillRuntimeStatus {
  runtime: SkillDispatchRuntime;
  available: boolean;
  binaryPath?: string | null;
  version?: string | null;
  authStatus: string;
  errorKind?: string | null;
  message: string;
  suggestedAction?: string | null;
}

export interface SkillContextItem {
  path: string;
  kind?: "file" | "directory" | "document" | "folder" | string | null;
}

/** Maru-owned environment injected into every work-scoped skill run. */
export interface MaruRuntimeEnvironment {
  MARU_SCRATCHPAD: string;
  MARU_DRAFTS: string;
  MARU_TEMP: string;
  CLAUDE_CODE_TMPDIR: string;
}

/** Provider-specific entries may be added, while Maru's keys stay typed. */
export type SkillRuntimeEnvironment = Record<string, string> &
  Partial<MaruRuntimeEnvironment>;

export interface DispatchComposition {
  skillId: string;
  skillName: string;
  cwd: string;
  prompt: string;
  context: SkillContextItem[];
  extraEnv: SkillRuntimeEnvironment;
}

export interface TerminalDispatchSpec {
  kind: SkillDispatchRuntime;
  cwd: string;
  command?: string | null;
  extraArgs: string[];
  extraEnv: SkillRuntimeEnvironment;
  title: string;
}

export interface AgentRunEvent {
  id: string;
  runId: string;
  ts: string;
  type: string;
  actor: string;
  payload: unknown;
  schemaVersion: string;
  parentId?: string | null;
}

export interface RunReplaySummary {
  runId: string;
  eventCount: number;
  lastType?: string | null;
  proposalCount: number;
  writeClaimedCount: number;
  writeCommittedCount: number;
  writeConflictCount: number;
  /** Per-run usage from `usage.recorded` receipts; absent from older hosts. */
  usage?: RunUsageSummary;
}

/** Mirrors `agent_host::usage::RunUsageSummary`. Money is USD millionths. */
export interface RunUsageSummary {
  receiptCount: number;
  pricedCount: number;
  unpricedCount: number;
  estimateCount: number;
  subscriptionIncludedCount: number;
  unavailableCount: number;
  failedCount: number;
  inputTokens: number;
  cachedReadTokens: number;
  cacheWriteTokens: number;
  outputTokens: number;
  /** Receipts reporting each counter; 0 means unknown, not a measured zero. */
  inputCounted: number;
  cachedReadCounted: number;
  cacheWriteCounted: number;
  outputCounted: number;
  confirmedMicros: number;
  estimateMicros: number;
  /** Receipts the run could not persist; above 0 means totals are incomplete. */
  pendingCount: number;
}

export function formatUsdMicros(micros: number): string {
  return `$${(micros / 1_000_000).toFixed(4)}`;
}

export interface RedactedRunSummary extends RunReplaySummary {
  providers: string[];
  skills: string[];
}

export interface SkillProposalFile {
  path: string;
  operation: "create" | "replace" | "append" | "delete" | string;
  content?: string | null;
  expectedHash?: string | null;
  diff?: string | null;
}

export interface SkillProposalCommand {
  command: string;
  cwd?: string | null;
  requiresApproval: boolean;
}

export interface SkillProposal {
  summary: string;
  files: SkillProposalFile[];
  commands: SkillProposalCommand[];
  risks: string[];
  requiresApproval: boolean;
  schemaVersion: string;
}

export interface ProposalApplyReport {
  summary: string;
  writes: Array<{
    path: string;
    operation: string;
    previousHash?: string | null;
    committedHash?: string | null;
  }>;
}

export async function skillsListSkills(
  workPath: string | null,
  options: { refresh?: boolean } = {},
): Promise<SkillRecord[]> {
  if (!isTauri()) return MOCK_BUILTIN_SKILLS;
  return invoke<SkillRecord[]>("skills_list_skills", {
    workPath,
    refresh: Boolean(options.refresh),
  }).catch((error: unknown) => { throw normalizeIpcError(error); });
}

export async function skillsRuntimeStatus(params: {
  runtime: SkillDispatchRuntime;
  commandOverride?: string | null;
}): Promise<SkillRuntimeStatus> {
  if (!isTauri()) {
    return {
      runtime: params.runtime,
      available: true,
      binaryPath: `mock://${params.runtime}`,
      version: `${params.runtime} mock`,
      authStatus: "authenticated",
      errorKind: null,
      message: `${params.runtime} runtime ready`,
      suggestedAction: null,
    };
  }
  return invoke<SkillRuntimeStatus>("skills_runtime_status", params);
}

export async function skillsDispatchCompose(params: {
  skillId: string;
  prompt: string;
  cwd?: string | null;
  context?: SkillContextItem[] | null;
}): Promise<DispatchComposition> {
  if (!isTauri()) throw new Error("Skill compose requires the Tauri shell.");
  return invoke<DispatchComposition>("skills_dispatch_compose", params).catch((error: unknown) => { throw normalizeIpcError(error); });
}

export async function skillsDispatchTerminal(params: {
  skillId: string;
  runtime: SkillDispatchRuntime;
  prompt: string;
  cwd?: string | null;
  context?: SkillContextItem[] | null;
  commandOverride?: string | null;
}): Promise<TerminalDispatchSpec> {
  if (!isTauri()) throw new Error("Skill terminal dispatch requires the Tauri shell.");
  return invoke<TerminalDispatchSpec>("skills_dispatch_terminal", params).catch((error: unknown) => { throw normalizeIpcError(error); });
}

export async function skillsDispatchBackground(params: {
  skillId: string;
  runtime: SkillDispatchRuntime;
  prompt: string;
  cwd?: string | null;
  context?: SkillContextItem[] | null;
  metadata?: MissionMetadata | null;
  commandOverride?: string | null;
  permissionMode?: string | null;
}): Promise<string> {
  if (!isTauri()) return `mock-skill-run-${params.runtime}-${Date.now()}`;
  return invoke<string>("skills_dispatch_background", { args: params }).catch((error: unknown) => { throw normalizeIpcError(error); });
}

export async function agentReadRunEvents(
  cwd: string,
  runId: string,
): Promise<AgentRunEvent[]> {
  if (!isTauri()) {
    const override = await invokeE2EOverride<AgentRunEvent[]>("agent_read_run_events", {
      cwd,
      runId,
    });
    if (override) return override;
    return [];
  }
  return invoke<AgentRunEvent[]>("agent_read_run_events", { cwd, runId });
}

export async function agentReplayRunSummary(
  cwd: string,
  runId: string,
): Promise<RunReplaySummary> {
  if (!isTauri()) {
    return {
      runId,
      eventCount: 0,
      lastType: null,
      proposalCount: 0,
      writeClaimedCount: 0,
      writeCommittedCount: 0,
      writeConflictCount: 0,
    };
  }
  return invoke<RunReplaySummary>("agent_replay_run_summary", { cwd, runId });
}

export async function agentExportRedactedRunSummary(
  cwd: string,
  runId: string,
): Promise<RedactedRunSummary> {
  if (!isTauri()) {
    return {
      runId,
      eventCount: 0,
      lastType: null,
      proposalCount: 0,
      writeClaimedCount: 0,
      writeCommittedCount: 0,
      writeConflictCount: 0,
      providers: [],
      skills: [],
    };
  }
  return invoke<RedactedRunSummary>("agent_export_redacted_run_summary", { cwd, runId });
}

/** Build the redacted summary backend-side and write it to `targetPath`.
 *  Returns the written path (there is no JS-side file write). */
export async function agentWriteRedactedRunSummary(
  cwd: string,
  runId: string,
  targetPath: string,
): Promise<string> {
  if (!isTauri()) throw new Error("Redacted summary export requires the Tauri shell.");
  return invoke<string>("agent_write_redacted_run_summary", { cwd, runId, targetPath });
}

export interface FiveRoleLoopResult {
  status: string;
  iterations: number;
  advisorCalled: boolean;
  roleOutputs: Array<{ role: string; content: string }>;
  proposal: SkillProposal | null;
  review: { passed: boolean; findings: string[] } | null;
}

/** Run the five-role structured loop against a real CLI provider. Returns the
 *  run id immediately; the loop runs in the background and emits run events
 *  (`proposal.created` etc.) + `ai://done`/`ai://error`, so the resulting
 *  proposal is reviewed/applied through the existing SkillRunsPanel path. */
export async function agentRunStructuredLoop(params: {
  provider: SkillDispatchRuntime;
  directive: string;
  cwd: string;
  highRisk?: boolean | null;
  ambiguous?: boolean | null;
  maxRework?: number | null;
  commandOverride?: string | null;
  permissionMode?: string | null;
  metadata?: Record<string, unknown> | null;
}): Promise<string> {
  if (!isTauri()) return `mock-structured-loop-${params.provider}`;
  return invoke<string>("agent_run_structured_loop", {
    provider: params.provider,
    directive: params.directive,
    cwd: params.cwd,
    highRisk: params.highRisk ?? null,
    ambiguous: params.ambiguous ?? null,
    maxRework: params.maxRework ?? null,
    commandOverride: params.commandOverride ?? null,
    permissionMode: params.permissionMode ?? null,
    metadata: params.metadata ?? null,
  });
}

export async function agentParseSkillProposal(raw: string): Promise<SkillProposal> {
  if (!isTauri()) throw new Error("Proposal parsing requires the Tauri shell.");
  return invoke<SkillProposal>("agent_parse_skill_proposal", { raw });
}

export interface ProposalApprovalContext {
  cwd: string;
  proposal: SkillProposal;
  runId?: string | null;
}

export async function agentApplySkillProposal(params: {
  cwd: string;
  proposal: SkillProposal;
  approvalId: string;
  runId?: string | null;
}): Promise<ProposalApplyReport> {
  if (!isTauri()) throw new Error("Proposal apply requires the Tauri shell.");
  return invoke<ProposalApplyReport>("agent_apply_skill_proposal", {
    cwd: params.cwd,
    proposal: params.proposal,
    approvalId: params.approvalId,
    runId: params.runId ?? null,
  });
}
