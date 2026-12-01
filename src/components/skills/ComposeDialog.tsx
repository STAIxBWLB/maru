import {
  ArrowRight,
  Code2,
  FileText,
  FolderOpen,
  Info,
  Loader2,
  Play,
  Search,
  SquareTerminal,
  Workflow,
  X,
} from "lucide-react";
import type { AdaptivePolicy } from "../../lib/settings";
import { useEffect, useMemo, useRef, useState } from "react";
import type {
  DispatchComposition,
  SkillContextItem,
  SkillDispatchRuntime,
  SkillRuntimeStatus,
  SkillRecord,
  TerminalDispatchSpec,
} from "../../lib/skills";
import { setError } from "../../lib/errorStore";
import { useTranslation } from "../../lib/i18n";
import {
  agentRunStructuredLoop,
  skillsDispatchBackground,
  skillsDispatchCompose,
  skillsDispatchTerminal,
  skillsRuntimeStatus,
} from "../../lib/skills";
import { readDocument } from "../../lib/api";
import { appendSourceBlock } from "../../lib/meetingNotesPrompt";
import { createMeetingSourceSession } from "../../lib/meetingSources";
import { prepareMeetingSourceIntake } from "../../lib/meetingSourceIntake";
import { requestMeetingSourceSession } from "../../lib/meetingSourceNavigation";
import { Button } from "../ui/Button";
import {
  DialogSurface,
  DialogSurfaceClose,
  DialogSurfaceTitle,
} from "../ui/DialogSurface";

export function composeInvocationPolicy(policy: AdaptivePolicy | undefined, runtime: SkillDispatchRuntime, manual: boolean): AdaptivePolicy | undefined {
  return policy?.enabled && manual ? { ...policy, agent: runtime } : policy;
}

type ComposeMode = "terminal" | "background" | "structured";
const EMPTY_RUNTIME_COMMANDS: Partial<Record<SkillDispatchRuntime, string | null>> = {};
export const COMPOSE_SKILL_RUNTIMES = [
  "claude",
  "codex",
  "kimi",
  "kiro",
] as const satisfies readonly SkillDispatchRuntime[];

const MEETING_NOTES_SKILL = "meeting-notes";
// Skills that accept a pasted/dropped transcript-like source in the dialog.
// Today this is a fixed set; a future frontmatter flag can extend it.
const SOURCE_INPUT_SKILLS = new Set<string>([MEETING_NOTES_SKILL]);

function skillAcceptsSource(skill: SkillRecord | null): boolean {
  return Boolean(skill && SOURCE_INPUT_SKILLS.has(skill.name));
}

export interface ComposeDialogSeed {
  metadata?: Record<string, unknown>;
  skill?: SkillRecord | null;
  context?: SkillContextItem[];
  cwd?: string | null;
  prompt?: string;
  onDispatched?: (event: ComposeDialogDispatchEvent) => void | Promise<void>;
}

export interface ComposeDialogDispatchEvent {
  mode: ComposeMode;
  runtime: SkillDispatchRuntime;
  invocationId: string | null;
}

interface ComposeDialogProps {
  open: boolean;
  skills: SkillRecord[];
  seed: ComposeDialogSeed | null;
  onClose: () => void;
  onTerminalDispatch: (spec: TerminalDispatchSpec) => void;
  onBackgroundDispatch?: (invocationId: string) => void;
  terminalRuntimeCommands?: Partial<Record<SkillDispatchRuntime, string | null>>;
  aiRuntimeCommands?: Partial<Record<SkillDispatchRuntime, string | null>>;
  defaultRuntime?: SkillDispatchRuntime;
  adaptivePolicy?: AdaptivePolicy;
  permissionMode?: string;
  /**
   * Workspace root the Meetings pane reads run events from. Meeting-notes runs
   * launched here are pinned to it so the review panel can find their events.
   */
  meetingsWorkspacePath?: string | null;
  /** Switch the app to the Meetings transcript workbench (nudge action). */
  onOpenMeetingsWorkbench?: () => void;
}

export function ComposeDialog({
  open,
  skills,
  seed,
  onClose,
  onTerminalDispatch,
  onBackgroundDispatch,
  terminalRuntimeCommands = EMPTY_RUNTIME_COMMANDS,
  aiRuntimeCommands = EMPTY_RUNTIME_COMMANDS,
  defaultRuntime,
  adaptivePolicy,
  permissionMode,
  meetingsWorkspacePath,
  onOpenMeetingsWorkbench,
}: ComposeDialogProps) {
  const { t } = useTranslation();
  const [skillId, setSkillId] = useState("");
  const [prompt, setPrompt] = useState("");
  const [sourceText, setSourceText] = useState("");
  const [sourceFiles, setSourceFiles] = useState<File[]>([]);
  const sourceFileInput = useRef<HTMLInputElement>(null);
  const [skillQuery, setSkillQuery] = useState("");
  const [runtime, setRuntime] = useState<SkillDispatchRuntime>(defaultRuntime ?? "claude");
  const [manualRuntime, setManualRuntime] = useState(false);
  const [mode, setMode] = useState<ComposeMode>("background");
  const [preview, setPreview] = useState<DispatchComposition | null>(null);
  const [busy, setBusy] = useState(false);
  const [runtimeStatuses, setRuntimeStatuses] = useState<
    Partial<Record<SkillDispatchRuntime, SkillRuntimeStatus>>
  >({});
  const [runtimeStatusLoading, setRuntimeStatusLoading] = useState(false);
  const runtimeStatusCommands = mode === "terminal" ? terminalRuntimeCommands : aiRuntimeCommands;

  useEffect(() => {
    if (!open) return;
    setSkillId(seed?.skill?.id ?? skills[0]?.id ?? "");
    setPrompt(seed?.prompt ?? "");
    setSourceText("");
    setSourceFiles([]);
    setSkillQuery("");
    setManualRuntime(false);
    setRuntime(readLastSkillRuntime() ?? defaultRuntime ?? "claude");
    setMode("background");
    setPreview(null);
  }, [open, seed, skills, defaultRuntime]);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    setRuntimeStatusLoading(true);
    Promise.all(
      COMPOSE_SKILL_RUNTIMES.map(async (candidate) => {
        const status = await skillsRuntimeStatus({
          runtime: candidate,
          commandOverride: runtimeStatusCommands[candidate] ?? null,
        });
        return [candidate, status] as const;
      }),
    )
      .then((entries) => {
        if (cancelled) return;
        const next = Object.fromEntries(entries) as Partial<
          Record<SkillDispatchRuntime, SkillRuntimeStatus>
        >;
        setRuntimeStatuses(next);
        setRuntime((current) => {
          if (adaptivePolicy?.enabled || next[current]?.available) return current;
          return (
            COMPOSE_SKILL_RUNTIMES.find((candidate) => next[candidate]?.available) ??
            current
          );
        });
      })
      .catch((err) => {
        if (!cancelled) setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (!cancelled) setRuntimeStatusLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, runtimeStatusCommands, adaptivePolicy?.enabled]);

  const selectedSkill = useMemo(
    () => skills.find((skill) => skill.id === skillId) ?? null,
    [skillId, skills],
  );
  const visibleSkills = useMemo(() => {
    const q = skillQuery.trim().toLowerCase();
    const matches = q
      ? skills.filter((skill) =>
          [skill.name, skill.title, skill.description ?? "", skill.sourceId]
            .join(" ")
            .toLowerCase()
            .includes(q),
        )
      : skills;
    if (selectedSkill && !matches.some((skill) => skill.id === selectedSkill.id)) {
      return [selectedSkill, ...matches];
    }
    return matches;
  }, [selectedSkill, skillQuery, skills]);
  const acceptsSource = skillAcceptsSource(selectedSkill);
  const isMeetingNotes = selectedSkill?.name === MEETING_NOTES_SKILL;
  // Selected external files remain browser-granted File objects until intake.
  // Existing workspace context stays on the guarded document-read path.
  const effectivePrompt = useMemo(() => {
    if (!acceptsSource || !sourceText.trim()) return prompt;
    return appendSourceBlock(prompt, sourceText);
  }, [acceptsSource, prompt, sourceText]);
  const effectiveContext = useMemo<SkillContextItem[]>(() => seed?.context ?? [], [seed?.context]);
  const selectedSourceCount = effectiveContext.length + sourceFiles.length;
  const skillValid = selectedSkill?.valid ?? true;
  const selectedRuntimeStatus = runtimeStatuses[runtime] ?? null;
  const policyActive = adaptivePolicy?.enabled === true && mode !== "terminal";
  const invocationPolicy = composeInvocationPolicy(adaptivePolicy, runtime, manualRuntime);
  const runtimeReady = policyActive || selectedRuntimeStatus?.available === true;
  const canRun = Boolean(selectedSkill && skillValid && (isMeetingNotes
    ? onOpenMeetingsWorkbench && (meetingsWorkspacePath ?? seed?.cwd)
    : effectivePrompt.trim() && runtimeReady));

  useEffect(() => {
    if (!open || !selectedSkill || !skillValid || !effectivePrompt.trim()) {
      setPreview(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void skillsDispatchCompose({
        skillId: selectedSkill.id,
        prompt: effectivePrompt,
        cwd: seed?.cwd ?? null,
        context: effectiveContext,
      })
        .then((composition) => {
          if (!cancelled) setPreview(composition);
        })
        .catch(() => {
          if (!cancelled) setPreview(null);
        });
    }, 180);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [effectiveContext, open, effectivePrompt, seed?.cwd, selectedSkill, skillValid]);

  async function run() {
    if (!selectedSkill || (!isMeetingNotes && (!effectivePrompt.trim() || !runtimeReady))) return;
    setBusy(true);
    setError(null);
    try {
      if (seed?.metadata?.taskExecution && isMeetingNotes) {
        setError(t("tasks.completion.meetingSourceUnsupported"));
        return;
      }
      if (seed?.metadata?.taskExecution && mode === "terminal") {
        setError(t("tasks.completion.trackedModeRequired"));
        return;
      }
      if (isMeetingNotes) {
        const workspace = meetingsWorkspacePath ?? seed?.cwd;
        if (!workspace || !onOpenMeetingsWorkbench) throw new Error(t("skills.compose.meetingNeedsWorkspace"));
        const draft = await prepareMeetingSourceIntake({
          title: t("meetings.sourceReview.title"), prompt, pastedText: sourceText, files: sourceFiles,
          contextPaths: effectiveContext.map((item) => item.path),
          readContext: async (path) => (await readDocument(workspace, path)).content,
        });
        if (draft) {
          const session = await createMeetingSourceSession(workspace, draft);
          requestMeetingSourceSession(workspace, session.id);
        }
        onOpenMeetingsWorkbench();
        return;
      }
      let dispatchEvent: ComposeDialogDispatchEvent;
      if (mode === "structured") {
        if (!seed?.cwd) {
          setError(t("skills.compose.structuredNeedsCwd"));
          setBusy(false);
          return;
        }
        // Compose the full directive (SKILL.md body + selected context + user
        // prompt) the same way terminal/background dispatch does, so the loop
        // sees the skill's actual instructions, not just its name.
        const composition = await skillsDispatchCompose({
          skillId: selectedSkill.id,
          prompt: effectivePrompt,
          cwd: seed.cwd,
          context: effectiveContext,
        });
        const runId = await agentRunStructuredLoop({
          provider: runtime,
          metadata: {
            ...seed?.metadata,
            origin: seed?.metadata?.origin ?? (seed?.metadata?.taskExecution ? "taskManagementExecution" : "skillCompose"),
            skillName: selectedSkill.name,
            skillId: selectedSkill.id,
            skillPrompt: effectivePrompt,
            skillContext: effectiveContext,
            ...(invocationPolicy ? { adaptivePolicy: invocationPolicy } : {}),
          },
          directive: composition.prompt,
          cwd: seed.cwd,
          commandOverride: policyActive ? null : aiRuntimeCommands[runtime] ?? null,
          permissionMode: permissionMode ?? null,
        });
        onBackgroundDispatch?.(runId);
        dispatchEvent = { mode: "structured", runtime, invocationId: runId };
      } else if (mode === "terminal") {
        const spec = await skillsDispatchTerminal({
          skillId: selectedSkill.id,
          runtime,
          prompt: effectivePrompt,
          cwd: seed?.cwd ?? null,
          context: effectiveContext,
          commandOverride: terminalRuntimeCommands[runtime] ?? null,
        });
        onTerminalDispatch(spec);
        dispatchEvent = { mode: "terminal", runtime, invocationId: null };
      } else {
        // Meeting-notes runs are tracked as reviewable missions in the Meetings
        // pane. Pin cwd to the meetings workspace root so the review panel can
        // read this run's events, and tag the metadata so isMeetingsMission
        // surfaces it under Transcript/External.
        const backgroundCwd = isMeetingNotes
          ? meetingsWorkspacePath ?? seed?.cwd ?? null
          : seed?.cwd ?? null;
        if (isMeetingNotes && !backgroundCwd) {
          setError(t("skills.compose.meetingNeedsWorkspace"));
          setBusy(false);
          return;
        }
        const invocationId = await skillsDispatchBackground({
          skillId: selectedSkill.id,
          runtime,
          prompt: effectivePrompt,
          cwd: backgroundCwd,
          context: effectiveContext,
          commandOverride: policyActive ? null : aiRuntimeCommands[runtime] ?? null,
          permissionMode: permissionMode ?? null,
          metadata: isMeetingNotes
            ? {
                ...seed?.metadata,
                ...(invocationPolicy ? { adaptivePolicy: invocationPolicy } : {}),
                origin: seed?.metadata?.origin ?? "meetingNotesFromTranscript",
                skillName: selectedSkill.name,
                runtime,
                reviewFlow: true,
                sourceKind: "transcript",
                workspacePath: backgroundCwd,
                inputPaths: effectiveContext.map((item) => item.path),
              }
            : {
                ...seed?.metadata,
                ...(invocationPolicy ? { adaptivePolicy: invocationPolicy } : {}),
                origin: seed?.metadata?.origin ?? (seed?.metadata?.taskExecution ? "taskManagementExecution" : "skillCompose"),
                skillName: selectedSkill.name,
                runtime,
                workspacePath: backgroundCwd,
                inputPaths: effectiveContext.map((item) => item.path),
              },
        });
        onBackgroundDispatch?.(invocationId);
        dispatchEvent = { mode: "background", runtime, invocationId };
      }
      writeLastSkillRuntime(runtime);
      try {
        await seed?.onDispatched?.(dispatchEvent);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      }
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <DialogSurface
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
      className="compose-dialog"
      overlayClassName="compose-overlay"
    >
        <header className="compose-header">
          <div>
            <DialogSurfaceTitle>{t("skills.compose.title")}</DialogSurfaceTitle>
            <p>
              {selectedSourceCount > 0
                ? t("skills.compose.selectedCount", { count: selectedSourceCount })
                : t("skills.compose.noSelection")}
            </p>
          </div>
          <DialogSurfaceClose>
            <button
              type="button"
              className="icon-button"
              aria-label={t("dialog.close")}
            >
              <X size={14} />
            </button>
          </DialogSurfaceClose>
        </header>

        <div className="compose-body">
          <aside className="compose-run-panel">
            <label className="search-box compose-skill-search" title={t("skills.compose.search")}>
              <Search size={14} />
              <input
                value={skillQuery}
                onChange={(event) => setSkillQuery(event.target.value)}
                placeholder={t("skills.compose.search")}
              />
            </label>
            <label className="field">
              <span>{t("skills.compose.skill")}</span>
              {visibleSkills.length > 0 ? (
                <select value={skillId} onChange={(event) => setSkillId(event.target.value)}>
                  {visibleSkills.map((skill) => (
                    <option key={skill.id} value={skill.id}>
                      {skill.name}
                    </option>
                  ))}
                </select>
              ) : (
                <div className="compose-empty-select">{t("skills.compose.noSkillsAvailable")}</div>
              )}
            </label>

            {selectedSkill ? (
              <div className={`compose-skill-summary ${skillValid ? "" : "invalid"}`}>
                <strong>{selectedSkill.title || selectedSkill.name}</strong>
                <span>{selectedSkill.description || selectedSkill.absPath}</span>
                {!skillValid ? (
                  <small>
                    Invalid frontmatter: {(selectedSkill.validationErrors ?? []).join(", ")}
                  </small>
                ) : null}
              </div>
            ) : (
              <div className="compose-skill-summary muted">
                <strong>{t("skills.compose.noSkillSelected")}</strong>
              </div>
            )}

            <div className="compose-run-groups">
              <div>
                <span className="compose-label">{t("skills.compose.target")}</span>
                <div
                  className="segmented-control"
                  role="group"
                  aria-label={t("skills.compose.runTarget")}
                >
                  {policyActive ? <button type="button" className={!manualRuntime ? "active" : ""} onClick={() => setManualRuntime(false)}>{t("system.ai.workload.auto")}</button> : null}
                  {COMPOSE_SKILL_RUNTIMES.map((candidate) => {
                    const RuntimeIcon = candidate === "codex" ? Code2 : SquareTerminal;
                    return (
                      <button
                        key={candidate}
                        type="button"
                        className={runtime === candidate && (!policyActive || manualRuntime) ? "active" : ""}
                        onClick={() => { setRuntime(candidate); setManualRuntime(true); }}
                        disabled={!policyActive && runtimeStatuses[candidate]?.available === false}
                      >
                        <RuntimeIcon size={13} />
                        <span>{runtimeLabel(candidate)}</span>
                      </button>
                    );
                  })}
                </div>
                <div
                  className="compose-runtime-status"
                  data-state={runtimeStatusState(selectedRuntimeStatus, runtimeStatusLoading)}
                >
                  {policyActive ? <span>{t("skills.compose.policySelection")}</span> : runtimeStatusLoading && !selectedRuntimeStatus ? (
                    <>
                      <Loader2 size={12} className="spin" />
                      <span>{t("skills.runtime.checking")}</span>
                    </>
                  ) : selectedRuntimeStatus?.available ? (
                    <span>
                      {t("skills.runtime.ready", {
                        runtime: runtimeLabel(runtime),
                        version: selectedRuntimeStatus.version ?? "",
                      })}
                    </span>
                  ) : (
                    <span>
                      {selectedRuntimeStatus?.message ?? t("skills.runtime.unavailable")}
                    </span>
                  )}
                  {selectedRuntimeStatus?.suggestedAction ? (
                    <small>{selectedRuntimeStatus.suggestedAction}</small>
                  ) : null}
                </div>
              </div>

              <div>
                <span className="compose-label">{t("skills.compose.mode")}</span>
                <div
                  className="segmented-control"
                  role="group"
                  aria-label={t("skills.compose.runMode")}
                >
                  <button
                    type="button"
                    className={mode === "terminal" ? "active" : ""}
                    onClick={() => setMode("terminal")}
                  >
                    <SquareTerminal size={13} />
                    <span>{t("skills.compose.terminal")}</span>
                  </button>
                  <button
                    type="button"
                    className={mode === "background" ? "active" : ""}
                    onClick={() => setMode("background")}
                  >
                    <Play size={13} />
                    <span>{t("skills.compose.background")}</span>
                  </button>
                  <button
                    type="button"
                    className={mode === "structured" ? "active" : ""}
                    onClick={() => setMode("structured")}
                  >
                    <Workflow size={13} />
                    <span>{t("skills.compose.structured")}</span>
                  </button>
                </div>
                {mode === "terminal" ? (
                  <p className="compose-mode-note">
                    {t("skills.compose.terminalFreeRun")}
                    {isMeetingNotes ? ` ${t("skills.compose.meetingTerminalWarning")}` : ""}
                  </p>
                ) : mode === "structured" ? (
                  <p className="compose-mode-note">
                    {t("skills.compose.structuredNote")}
                  </p>
                ) : (
                  <p className="compose-mode-note">
                    {t("skills.compose.backgroundTracked")}
                  </p>
                )}
              </div>
            </div>

            <div className="compose-context">
              {effectiveContext.length > 0 ? (
                effectiveContext.map((item) => (
                  <span key={`${item.kind ?? "path"}-${item.path}`} title={item.path}>
                    <FileText size={12} />
                    {item.path.split("/").pop() ?? item.path}
                  </span>
                ))
              ) : (
                <span>{t("skills.compose.noContext")}</span>
              )}
            </div>
          </aside>

          <section className="compose-main">
            {acceptsSource ? (
              <div className="compose-source">
                <label className="field">
                  <span>{t("skills.compose.source")}</span>
                  <textarea
                    className="compose-source-text"
                    value={sourceText}
                    onChange={(event) => setSourceText(event.target.value)}
                    placeholder={t("skills.compose.sourcePlaceholder")}
                  />
                </label>
                <div className="compose-source-controls">
                  <button
                    type="button"
                    className="secondary-button"
                    disabled={busy}
                    onClick={() => sourceFileInput.current?.click()}
                  >
                    <FolderOpen size={14} />
                    {t("skills.compose.sourcePick")}
                  </button>
                  <input ref={sourceFileInput} type="file" multiple hidden accept=".txt,.md,.markdown"
                    aria-label={t("skills.compose.sourcePick")} disabled={busy}
                    onChange={(event) => {
                      setSourceFiles(Array.from(event.target.files ?? []));
                      event.target.value = "";
                    }} />
                  <div className="compose-context compose-source-files">
                    {sourceFiles.length > 0 ? (
                      sourceFiles.map((file, index) => (
                        <span key={`${index}-${file.name}`} title={file.name}>
                          <FileText size={12} />
                          {file.name}
                        </span>
                      ))
                    ) : (
                      <span>{t("skills.compose.sourceFilesEmpty")}</span>
                    )}
                  </div>
                </div>
                {isMeetingNotes ? (
                  <div className="compose-nudge">
                    <Info size={14} />
                    <span>{t("skills.compose.meetingTrackedNudge")}</span>
                    {onOpenMeetingsWorkbench ? (
                      <button type="button" onClick={() => void run()} disabled={busy}>
                        {t("skills.compose.openMeetingsWorkbench")}
                        <ArrowRight size={13} />
                      </button>
                    ) : null}
                  </div>
                ) : null}
              </div>
            ) : null}

            <label className="field">
              <span>{t("skills.compose.prompt")}</span>
              <textarea
                value={prompt}
                onChange={(event) => setPrompt(event.target.value)}
                placeholder={t("skills.compose.promptPlaceholder")}
                autoFocus
              />
            </label>

            <details className="compose-preview">
              <summary>{t("skills.compose.preview")}</summary>
              <pre>{preview?.prompt ?? t("skills.compose.previewEmpty")}</pre>
            </details>
          </section>
        </div>

        <footer className="compose-actions">
          <Button variant="secondary" size="sm" onClick={onClose}>
            {t("dialog.cancel")}
          </Button>
          <Button
            variant="primary"
            size="sm"
            onClick={() => void run()}
            disabled={!canRun || busy}
            icon={mode === "terminal" ? <SquareTerminal size={14} /> : <Play size={14} />}
          >
            {busy ? t("skills.compose.running") : isMeetingNotes ? t("meetings.sourceReview.intake") : t("skills.compose.run")}
          </Button>
        </footer>
    </DialogSurface>
  );
}

function runtimeLabel(runtime: SkillDispatchRuntime): string {
  if (runtime === "codex") return "Codex";
  if (runtime === "kimi") return "Kimi";
  if (runtime === "kiro") return "Kiro";
  return "Claude";
}

function runtimeStatusState(
  status: SkillRuntimeStatus | null,
  loading: boolean,
): "loading" | "ready" | "blocked" {
  if (loading && !status) return "loading";
  return status?.available ? "ready" : "blocked";
}

function readLastSkillRuntime(): SkillDispatchRuntime | null {
  if (typeof window === "undefined") return null;
  return parseStoredSkillRuntime(window.localStorage.getItem("maru:last-skill-runtime"));
}

export function parseStoredSkillRuntime(value: string | null): SkillDispatchRuntime | null {
  return COMPOSE_SKILL_RUNTIMES.find((runtime) => runtime === value) ?? null;
}

function writeLastSkillRuntime(runtime: SkillDispatchRuntime) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem("maru:last-skill-runtime", runtime);
  } catch {
    // Best-effort preference only.
  }
}
