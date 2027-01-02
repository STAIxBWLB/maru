import { ReleaseStatusPanel, releaseStages } from "./ReleaseStatusPanel";
import "./release-status.css";
import "./studio-steps.css";
import {
  BookOpen,
  ChevronLeft,
  ChevronRight,
  FileArchive,
  FilePlus2,
  FileText,
  Library,
  PackageCheck,
  RefreshCcw,
  Save,
  Search,
  Send,
  Trash2,
  Wand2,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button } from "../ui/Button";
import { Field, TextArea, TextInput } from "../ui/Field";
import { EmptyState, ModeHeader, SegmentedControl, StatusBanner } from "../ui/ModeChrome";
import { RichMarkdownEditor } from "../RichMarkdownEditor";
import { MarkdownSourceEditor } from "./MarkdownSourceEditor";
import { setError } from "../../lib/errorStore";
import { createDebouncedSaver } from "../../lib/debouncedSave";
import { settleTeardownSave, useTeardownFlush } from "../../lib/teardownSave";
import { useTranslation } from "../../lib/i18n";
import {
  defaultMaruDocType,
  fetchGuidelines,
  fetchTemplate,
  fetchTemplates,
  renderTemplateBody,
  type DocumentCategory,
  type GuidelineSummary,
  type TemplateSummary,
} from "../../lib/officeLibrary";
import {
  exportDispatch,
  exportPlan,
  summarizeDispatch,
  type ExportFormat,
  type ExportPlanResponse,
} from "../../lib/export";
import {
  STUDIO_STEPS,
  createInitialStudioState,
  gaejosikLint,
  nextStudioStep,
  previousStudioStep,
  studioDocIdFromDocument,
  studioStateDelete,
  studioStateList,
  studioStateRead,
  studioStateSave,
  studioText,
  hwpCliTemplateFields,
  hwpCliTemplateFill,
  hwpBlankRequiredLabels,
  hwpFillValues,
  nativeHwpTemplateSource,
  templateFillHwpx,
  templateGetFields,
  templatePrepareHwpxTemplate,
  type GaejosikLintIssue,
  type StudioCreateDocumentInput,
  type StudioPackageResult,
  type StudioState,
  type StudioHwpTemplateFieldState,
  type StudioStateSummary,
  type StudioStep,
  type TemplateFillResponse,
  type TemplatePrepareResponse,
} from "../../lib/studio";
import { frontmatterScalar } from "../../lib/document";
import type { DocumentPayload } from "../../lib/types";

interface StudioModeProps {
  workspaceRoot?: string | null;
  activeDocument: DocumentPayload | null;
  canCreateDocument: boolean;
  canModifyDocument: boolean;
  onCreateDocument: (input: StudioCreateDocumentInput) => Promise<DocumentPayload | null>;
  onApplyBody: (documentPath: string, bodyMarkdown: string) => Promise<DocumentPayload | null>;
  onFreezePackage: (
    documentPath: string,
    bodyMarkdown: string,
    title: string,
  ) => Promise<StudioPackageResult | null>;
  lintDismissalsByDoc?: Record<string, string[]>;
  onLintDismissalsChange?: (docId: string, dismissedIds: string[]) => void;
  onRevealPath?: (path: string) => void;
  onOpenDocument?: (path: string) => void;
  onOpenOutbox?: () => void;
}

function UnfinishedReleases({ workspaceRoot, summaries, revision, onSelect }: {
  workspaceRoot: string;
  summaries: StudioStateSummary[];
  revision: number;
  onSelect: (docId: string) => void;
}) {
  const { t } = useTranslation();
  const [limit, setLimit] = useState(6);
  const [items, setItems] = useState<Array<{ summary: StudioStateSummary; stage: string }>>([]);
  const [error, setError] = useState(false);
  useEffect(() => {
    let active = true;
    async function read() {
      const unfinished = [];
      let unavailable = false;
      for (const summary of summaries.slice(0, limit)) {
        if (!active) return;
        if (!summary.documentPath) continue;
        try {
          const state = await studioStateRead(workspaceRoot, summary.docId, true);
          if (!state?.releaseArtifacts) continue;
          const stage = releaseStages(state.releaseArtifacts).find((item) => item.state !== "done");
          if (stage) unfinished.push({ summary, stage: stage.id });
        } catch {
          unavailable = true;
        }
      }
      if (active) {
        setItems(unfinished);
        setError(unavailable);
      }
    }
    void read();
    return () => { active = false; };
  }, [workspaceRoot, summaries, limit, revision]);

  return (
    <div className="studio-state-list">
      <h2>{t("studio.release.unfinished")}</h2>
      {error && <p role="status">{t("studio.release.listError")}</p>}
      {items.map(({ summary, stage }) => (
        <button type="button" key={summary.docId} onClick={() => onSelect(summary.docId)}>
          <span>{summary.title || summary.docId}</span>
          <small>{t(`studio.release.stage.${stage}`)}</small>
        </button>
      ))}
      {summaries.length > limit && (
        <button type="button" onClick={() => setLimit((value) => value + 6)}>{t("studio.release.more")}</button>
      )}
    </div>
  );
}

type EditorMode = "rich" | "source";

const CATEGORY_OPTIONS: Array<{ value: DocumentCategory | "all"; key: string }> = [
  { value: "all", key: "studio.category.all" },
  { value: "formal_report", key: "studio.category.formalReport" },
  { value: "admin_approval", key: "studio.category.adminApproval" },
  { value: "evidence_certification", key: "studio.category.evidenceCertification" },
  { value: "operational", key: "studio.category.operational" },
];

const FORMAT_OPTIONS: ExportFormat[] = ["docx", "hwpx", "pdf"];

export function StudioMode({
  workspaceRoot,
  activeDocument,
  canCreateDocument,
  canModifyDocument,
  onCreateDocument,
  onApplyBody,
  onFreezePackage,
  lintDismissalsByDoc,
  onLintDismissalsChange,
  onRevealPath,
  onOpenDocument,
  onOpenOutbox,
}: StudioModeProps) {
  const { t } = useTranslation();
  const [state, setState] = useState<StudioState | null>(null);
  const [releaseRevision, setReleaseRevision] = useState(0);
  const [releaseStatusOpen, setReleaseStatusOpen] = useState(false);
  const [summaries, setSummaries] = useState<StudioStateSummary[]>([]);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [category, setCategory] = useState<DocumentCategory | "all">("all");
  const [templates, setTemplates] = useState<TemplateSummary[]>([]);
  const [guidelines, setGuidelines] = useState<GuidelineSummary[]>([]);
  const [libraryLoading, setLibraryLoading] = useState(false);
  const [libraryError, setLibraryError] = useState<string | null>(null);
  const [editorMode, setEditorMode] = useState<EditorMode>("rich");
  const [lintIssues, setLintIssues] = useState<GaejosikLintIssue[]>([]);
  const [lintLoading, setLintLoading] = useState(false);
  const loadingRef = useRef(false);
  const saveQueueRef = useRef<Promise<void>>(Promise.resolve());
  const saveRevisionRef = useRef(0);
  // D-04 view admission for template/export flows: a flow captures its
  // workspace plus the current generation before invoking an owned wrapper,
  // and patchState runs only while both still match. Workspace/document
  // switches below bump the generation, so A -> B -> A never admits a stale
  // completion from the earlier visit.
  const flowAdmissionRef = useRef({ workspace: "", generation: 0 });
  const beginAdmittedFlow = useCallback((workspace: string) => {
    const generation = ++flowAdmissionRef.current.generation;
    flowAdmissionRef.current = { workspace, generation };
    return () =>
      flowAdmissionRef.current.workspace === workspace &&
      flowAdmissionRef.current.generation === generation;
  }, []);

  const activeDocId = useMemo(
    () => (activeDocument ? studioDocIdFromDocument(activeDocument) : null),
    [activeDocument],
  );

  const activeTemplateSlug = state?.template?.slug ?? null;
  const currentLintDismissals = state
    ? (lintDismissalsByDoc?.[state.docId] ?? state.lintDismissals)
    : [];

  const filteredTemplates = useMemo(
    () =>
      category === "all"
        ? templates
        : templates.filter((template) => template.document_type_category === category),
    [category, templates],
  );

  const filteredGuidelines = useMemo(() => {
    if (!state?.template) return guidelines;
    return guidelines.filter((guideline) => {
      if (guideline.scope === "global") return true;
      if (guideline.scope === "business_unit") {
        return guideline.business_unit_slug === state.template?.businessUnit;
      }
      if (guideline.scope === "document_type") {
        return guideline.document_type_code === state.template?.documentTypeCode;
      }
      return true;
    });
  }, [guidelines, state?.template]);

  const canUseDocumentActions = Boolean(workspaceRoot && state?.source.documentPath);
  const currentStepIndex = state ? STUDIO_STEPS.indexOf(state.currentStep) : 0;

  const loadSummaries = useCallback(async () => {
    if (!workspaceRoot) {
      setSummaries([]);
      return;
    }
    try {
      setSummaries(await studioStateList(workspaceRoot));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [workspaceRoot]);

  const enqueueStudioSave = useCallback(
    (nextState: StudioState): Promise<void> => {
      if (!workspaceRoot) return Promise.resolve();
      const revision = saveRevisionRef.current + 1;
      saveRevisionRef.current = revision;
      setSaving(true);
      const run = saveQueueRef.current
        .catch(() => undefined)
        .then(async () => {
          await studioStateSave(workspaceRoot, nextState);
          if (revision === saveRevisionRef.current) {
            await loadSummaries();
          }
        })
        .catch((err) => {
          if (revision === saveRevisionRef.current) {
            setError(err instanceof Error ? err.message : String(err));
          }
          // Rethrow after bookkeeping so the debounced saver (D-01) can see
          // the failure and report it as a failed settlement.
          throw err;
        })
        .finally(() => {
          if (revision === saveRevisionRef.current) {
            setSaving(false);
          }
        });
      // The shared queue tail must never reject, or the next enqueue's
      // `.catch(() => undefined).then(...)` chain would be poisoned.
      saveQueueRef.current = run.catch(() => undefined);
      return run;
    },
    [loadSummaries, workspaceRoot],
  );

  // A new saver per workspaceRoot so a workspace switch settles the outgoing
  // workspace's pending save via useTeardownFlush (T-09-07-01) instead of
  // losing it. enqueueStudioSave's own identity already changes in lockstep
  // with workspaceRoot (it depends only on workspaceRoot/loadSummaries).
  const saver = useMemo(
    () =>
      workspaceRoot
        ? createDebouncedSaver<StudioState>((nextState) => enqueueStudioSave(nextState), 600)
        : null,
    // eslint-disable-next-line react-hooks/exhaustive-deps -- keyed on workspaceRoot only; enqueueStudioSave changes only when workspaceRoot does
    [workspaceRoot],
  );
  const describeStudioSave = (savedState: StudioState) =>
    workspaceRoot
      ? {
          workPath: workspaceRoot,
          // Review finding #3: label from the saved state's own document
          // path, not the currently active one — after a document switch,
          // a failed save of the OLD document must not be named after the
          // NEW one. source.documentPath is a schedule-time snapshot
          // (createInitialStudioState), unlike the live activeDocument prop.
          // The copy holds Studio's JSON state, not the document, so it gets
          // a .json name that opens as JSON (#373).
          filePath: `${savedState.source.documentPath ?? `studio/${savedState.docId}`}.studio.json`,
          content: JSON.stringify(savedState, null, 2),
        }
      : null;
  useTeardownFlush(saver, describeStudioSave, t);

  useEffect(() => {
    flowAdmissionRef.current = {
      workspace: workspaceRoot ?? "",
      generation: flowAdmissionRef.current.generation + 1,
    };
    if (!workspaceRoot) {
      setState(null);
      setSummaries([]);
      return;
    }
    // A document/root switch must not silently overwrite the previous
    // document's pending debounced save (T-09-07-02) — flush it first, and
    // keep a recovery copy if that fails: the next schedule() replaces the
    // retained value, so a bare flush() would drop it behind a banner.
    if (saver) void settleTeardownSave(saver, describeStudioSave, t);
    let cancelled = false;
    loadingRef.current = true;
    setLoading(true);
    const docId = activeDocId ?? null;
    void (async () => {
      try {
        const [stored, list] = await Promise.all([
          docId ? studioStateRead(workspaceRoot, docId) : Promise.resolve(null),
          studioStateList(workspaceRoot),
        ]);
        if (cancelled) return;
        setSummaries(list);
        setState(stored ?? createInitialStudioState(activeDocument));
      } catch (err) {
        if (!cancelled) setError(err instanceof Error ? err.message : String(err));
      } finally {
        if (!cancelled) {
          setLoading(false);
          loadingRef.current = false;
        }
      }
    })();
    return () => {
      cancelled = true;
      loadingRef.current = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- this effect loads a document by id/path on switch; depending on the full activeDocument object would re-run on every in-place edit, not just on document switch
  }, [activeDocId, activeDocument?.path, workspaceRoot]);

  useEffect(() => {
    if (!workspaceRoot || !state || loadingRef.current || !saver) return;
    saver.schedule(state);
  }, [saver, state, workspaceRoot]);

  useEffect(() => {
    if (!workspaceRoot || !state) return;
    if (state.currentStep !== "template" && state.currentStep !== "guidelines") return;
    let cancelled = false;
    setLibraryLoading(true);
    setLibraryError(null);
    Promise.all([
      fetchTemplates({
        workspaceRoot,
        category: category === "all" ? undefined : category,
      }),
      fetchGuidelines({ workspaceRoot }),
    ])
      .then(([templateList, guidelineList]) => {
        if (cancelled) return;
        setTemplates(templateList);
        setGuidelines(guidelineList);
      })
      .catch((err) => {
        if (!cancelled) setLibraryError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (!cancelled) setLibraryLoading(false);
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- this effect fetches the template/guideline library on step entry; depending on the full `state` object would refetch on every draft keystroke instead of only on step/category change
  }, [category, state?.currentStep, workspaceRoot]);

  useEffect(() => {
    if (!workspaceRoot || !state || state.currentStep !== "sections") {
      setLintLoading(false);
      return;
    }
    let cancelled = false;
    setLintLoading(true);
    const timer = window.setTimeout(() => {
      void gaejosikLint(workspaceRoot, state.bodyDraft, currentLintDismissals)
        .then((report) => {
          if (!cancelled) setLintIssues(report.issues);
        })
        .catch((err) => {
          if (!cancelled) setError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          if (!cancelled) setLintLoading(false);
        });
    }, 350);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the debounced lint pass depends on the draft body text and step, not the whole `state` object, which also holds unrelated fields (title, metadata) that would trigger extra lint runs
  }, [currentLintDismissals, state?.bodyDraft, state?.currentStep, workspaceRoot]);

  const patchState = useCallback((updater: (prev: StudioState) => StudioState) => {
    setState((prev) => {
      // A draft that waits changes only through `patchWaiting`.
      if (!prev?.bodyIsText) return prev;
      return { ...updater(prev), updatedAt: new Date().toISOString() };
    });
  }, []);

  /** An older version saved this draft, and it can still hold the header of its note. Until
   *  the person confirms it, its text and that answer are all that can change. */
  function patchWaiting(patch: Pick<StudioState, "bodyDraft"> | { bodyIsText: true }): void {
    setState((prev) =>
      prev && !prev.bodyIsText ? { ...prev, ...patch, updatedAt: new Date().toISOString() } : prev,
    );
  }

  /** For a result that comes later: another draft can be open by then. Two documents can
   *  have one docId, so the path counts too. */
  function patchDraft(of: StudioState, updater: (prev: StudioState) => StudioState): void {
    patchState((prev) =>
      prev.docId === of.docId && prev.source.documentPath === of.source.documentPath
        ? updater(prev)
        : prev,
    );
  }

  async function saveNow(): Promise<void> {
    if (!workspaceRoot || !state) return;
    saver?.cancel();
    try {
      await enqueueStudioSave(state);
    } catch {
      // enqueueStudioSave already surfaced the error via setError.
    }
  }

  async function loadState(docId: string): Promise<void> {
    if (!workspaceRoot) return;
    setLoading(true);
    loadingRef.current = true;
    try {
      // The saver keeps one value, and the next draft would take its place.
      if (saver) await settleTeardownSave(saver, describeStudioSave, t);
      const stored = await studioStateRead(workspaceRoot, docId);
      if (stored) setState(stored);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
      loadingRef.current = false;
    }
  }

  async function deleteCurrentState(): Promise<void> {
    if (!workspaceRoot || !state) return;
    setBusyAction("delete");
    try {
      await studioStateDelete(workspaceRoot, state.docId);
      setState(createInitialStudioState(activeDocument));
      await loadSummaries();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  function goTo(step: StudioStep): void {
    patchState((prev) => ({ ...prev, currentStep: step }));
  }

  async function createDocumentFromSource(): Promise<void> {
    if (!state) return;
    if (!state.source.title.trim()) {
      setError(t("studio.error.title"));
      return;
    }
    setBusyAction("create");
    try {
      const created = await onCreateDocument({
        title: state.source.title.trim(),
        docType: state.source.docType.trim() || "report",
        body: state.bodyDraft.trim(),
        targetRelPath: state.source.targetRelPath?.trim() || null,
      });
      if (created) {
        setState({
          ...createInitialStudioState(created),
          currentStep: "template",
          updatedAt: new Date().toISOString(),
        });
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  function useActiveDocument(): void {
    if (!activeDocument) return;
    setState({
      ...createInitialStudioState(activeDocument),
      currentStep: "template",
      updatedAt: new Date().toISOString(),
    });
  }

  async function applyTemplate(template: TemplateSummary): Promise<void> {
    if (!workspaceRoot || !state) return;
    setBusyAction(`template:${template.id}`);
    setLibraryError(null);
    try {
      const full = await fetchTemplate(template.slug, { workspaceRoot });
      patchDraft(state, (prev) => ({
        ...prev,
        currentStep: "guidelines",
        template: {
          id: template.id,
          slug: template.slug,
          version: template.version,
          title: template.title,
          businessUnit: template.business_unit_slug ?? null,
          documentTypeCode: template.document_type_code ?? null,
          source: template.source,
          hwpxTemplateKey: template.hwpx_template_key ?? null,
        },
        source: {
          ...prev.source,
          docType: defaultMaruDocType(template),
        },
        hwpFields: {
          status: "placeholder",
          templatePath: null,
          fields: [],
          values: {},
          clearedKeys: [],
          lastOutputPath: null,
          formFilledCount: 0,
          unmatchedFields: [],
          validationChecks: [],
          warnings: [],
        },
        bodyDraft: renderTemplateBody(full, t("studio.template.slotHint")),
      }));
    } catch (err) {
      setLibraryError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  function toggleGuideline(id: string): void {
    patchState((prev) => ({
      ...prev,
      guidelineIds: prev.guidelineIds.includes(id)
        ? prev.guidelineIds.filter((item) => item !== id)
        : [...prev.guidelineIds, id],
    }));
  }

  function toggleFormat(format: ExportFormat): void {
    patchState((prev) => {
      const formats = new Set(prev.export.formats);
      if (formats.has(format)) formats.delete(format);
      else formats.add(format);
      return {
        ...prev,
        export: {
          ...prev.export,
          formats: FORMAT_OPTIONS.filter((item) => formats.has(item)),
        },
      };
    });
  }

  async function applyBody(): Promise<DocumentPayload | null> {
    if (!state?.source.documentPath) {
      setError(t("studio.error.noDocument"));
      return null;
    }
    setBusyAction("apply");
    try {
      return await onApplyBody(state.source.documentPath, state.bodyDraft);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      return null;
    } finally {
      setBusyAction(null);
    }
  }

  function dismissLintIssue(issueId: string): void {
    if (!state) return;
    const base = lintDismissalsByDoc?.[state.docId] ?? state.lintDismissals;
    if (base.includes(issueId)) return;
    const nextDismissals = [...base, issueId];
    setLintIssues((prev) => prev.filter((issue) => issue.id !== issueId));
    onLintDismissalsChange?.(state.docId, nextDismissals);
    patchState((prev) => {
      if (prev.docId !== state.docId) return prev;
      return { ...prev, lintDismissals: nextDismissals };
    });
  }

  async function scanHwpFields(): Promise<void> {
    if (!workspaceRoot || !state) return;
    const workspace = workspaceRoot;
    const templateKey = state.template?.hwpxTemplateKey ?? null;
    const configuredPath = state.hwpFields.templatePath?.trim() || null;
    if (!templateKey && !configuredPath) {
      setError(t("studio.hwp.error.noTemplate"));
      return;
    }

    const isCurrent = beginAdmittedFlow(workspace);
    setBusyAction("hwp-scan");
    try {
      const templateSource = nativeHwpTemplateSource(state.template?.source, configuredPath);
      if (templateSource) {
        if (!templateKey) {
          throw new Error("hwp_cli_template_alias_missing");
        }
        const response = await hwpCliTemplateFields({
          source: templateSource,
          templateKey,
        });
        if (!isCurrent()) return;
        patchState((prev) => {
          const values = { ...prev.hwpFields.values };
          for (const field of response.fields) {
            if (values[field.key] === undefined) values[field.key] = "";
          }
          return {
            ...prev,
            hwpFields: {
              ...prev.hwpFields,
              status: "ready",
              templatePath: `hwp-cli:${response.templateSlug}`,
              fields: response.fields,
              values,
              formFilledCount: 0,
              unmatchedFields: [],
              validationChecks: [],
              warnings: response.fields.length === 0
                ? [t("studio.hwp.warning.noFields"), ...response.warnings]
                : response.warnings,
            },
          };
        });
        return;
      }
      let scanPath = configuredPath;
      if (scanPath?.toLowerCase().endsWith(".hwp")) {
        // Owned wrapper: fulfillments (including manualFallback) and rejections
        // publish exactly one terminal notice from the module.
        let prepared: TemplatePrepareResponse;
        try {
          prepared = await templatePrepareHwpxTemplate(workspace, scanPath);
        } catch {
          return;
        }
        if (!prepared.preparedPath) {
          if (isCurrent()) {
            patchState((prev) => ({
              ...prev,
              hwpFields: {
                ...prev.hwpFields,
                status: "manualFallback",
                formFilledCount: 0,
                unmatchedFields: [],
                validationChecks: [],
                warnings: [prepared.reason ?? t("studio.hwp.manualFallback")],
              },
            }));
          }
          return;
        }
        scanPath = prepared.preparedPath;
      }

      const response = await templateGetFields(workspace, {
        templateKey,
        templatePath: scanPath,
      });
      if (!isCurrent()) return;
      patchState((prev) => {
        const values = { ...prev.hwpFields.values };
        for (const field of response.fields) {
          if (values[field.key] === undefined) values[field.key] = "";
        }
        return {
          ...prev,
          hwpFields: {
            ...prev.hwpFields,
            status: "ready",
            templatePath: response.templatePath || scanPath,
            fields: response.fields,
            values,
            formFilledCount: 0,
            unmatchedFields: [],
            validationChecks: [],
            warnings:
              response.fields.length === 0
                ? [t("studio.hwp.warning.noFields"), ...response.warnings]
                : response.warnings,
          },
        };
      });
    } catch (err) {
      // Read-path failures (hwp cli fields / templateGetFields) stay
      // component-owned; the owned prepare wrapper never reaches this catch.
      if (!isCurrent()) return;
      patchState((prev) => ({
        ...prev,
        hwpFields: {
          ...prev.hwpFields,
          status: "error",
          formFilledCount: 0,
          unmatchedFields: [],
          validationChecks: [],
          warnings: [err instanceof Error ? err.message : String(err)],
        },
      }));
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function fillHwpTemplate(): Promise<void> {
    if (!workspaceRoot || !state) return;
    const workspace = workspaceRoot;
    const templateKey = state.template?.hwpxTemplateKey ?? null;
    const templatePath = state.hwpFields.templatePath?.trim() || null;
    if (!templateKey && !templatePath) {
      setError(t("studio.hwp.error.noTemplate"));
      return;
    }
    if (state.hwpFields.fields.length === 0) {
      setError(t("studio.hwp.error.noFields"));
      return;
    }

    const isCurrent = beginAdmittedFlow(workspace);
    setBusyAction("hwp-fill");
    try {
      const values = hwpFillValues(state.hwpFields);
      if (Object.keys(values).length === 0) {
        setError(t("studio.hwp.error.noValues"));
        return;
      }
      const blankRequired = hwpBlankRequiredLabels(state.hwpFields);
      let response: TemplateFillResponse;
      const templateSource = nativeHwpTemplateSource(state.template?.source, templatePath);
      if (templateSource) {
        response = await hwpCliTemplateFill(workspace, {
          source: templateSource,
          templateKey: templateKey ?? "",
          values,
        });
      } else {
        // Owned wrapper: validation failures, unmatched fields and rejections
        // publish exactly one terminal notice from the module.
        try {
          response = await templateFillHwpx(workspace, {
            templateKey,
            templatePath,
            values,
          });
        } catch {
          return;
        }
      }
      if (!isCurrent()) return;
      patchState((prev) => ({
        ...prev,
        hwpFields: {
          ...prev.hwpFields,
          status: "filled",
          lastOutputPath: response.outputPath,
          formFilledCount: response.formFilledCount,
          unmatchedFields: response.unmatchedFields,
          validationChecks: response.validationChecks,
          warnings: blankRequired.length
            ? [...response.warnings, t("studio.hwp.blankRequired", { fields: blankRequired.join(", ") })]
            : response.warnings,
        },
      }));
    } catch (err) {
      // hwp cli fill is unowned, so its rejection stays component-owned.
      if (!isCurrent()) return;
      patchState((prev) => ({
        ...prev,
        hwpFields: {
          ...prev.hwpFields,
          status: "error",
          formFilledCount: 0,
          unmatchedFields: [],
          validationChecks: [],
          warnings: [err instanceof Error ? err.message : String(err)],
        },
      }));
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function runExport(): Promise<void> {
    if (!workspaceRoot || !state?.source.documentPath) {
      setError(t("studio.error.noDocument"));
      return;
    }
    const workspace = workspaceRoot;
    const formats = state.export.formats.filter((format): format is ExportFormat =>
      FORMAT_OPTIONS.includes(format as ExportFormat),
    );
    if (formats.length === 0) {
      setError(t("studio.export.error.noFormat"));
      return;
    }
    const isCurrent = beginAdmittedFlow(workspace);
    setBusyAction("export");
    try {
      let plan: ExportPlanResponse;
      try {
        plan = await exportPlan({
          workspaceRoot: workspace,
          sourcePath: state.source.documentPath,
          formats,
        });
      } catch (err) {
        // exportPlan is an ordinary read/plan step; its failure stays here.
        setError(err instanceof Error ? err.message : String(err));
        return;
      }
      // Owned wrapper: partial and all-failed fulfilled payloads and rejections
      // publish exactly one terminal notice from the module. The partial
      // summary still lands in admitted detail state below.
      const dispatched = await exportDispatch({
        workspaceRoot: workspace,
        manifestPath: plan.manifest_path,
        formats,
      });
      if (!isCurrent()) return;
      const summary = summarizeDispatch(dispatched);
      patchState((prev) => ({
        ...prev,
        currentStep: "package",
        export: {
          ...prev.export,
          formats,
          manifestPath: dispatched.manifest_path,
          summary,
          lastRunAt: new Date().toISOString(),
        },
      }));
    } catch {
      // exportDispatch already published the terminal notice.
    } finally {
      setBusyAction(null);
    }
  }

  async function freezePackage(): Promise<void> {
    if (!state?.source.documentPath) {
      setError(t("studio.error.noDocument"));
      return;
    }
    setBusyAction("package");
    try {
      const result = await onFreezePackage(
        state.source.documentPath,
        state.bodyDraft,
        state.source.title || t("studio.package.defaultTitle"),
      );
      if (!result) return;
      const text = studioText(result.document.content);
      patchDraft(state, (prev) => ({
        ...prev,
        // The person can have typed since.
        bodyDraft: prev.bodyDraft === state.bodyDraft ? text : prev.bodyDraft,
        package: {
          frozen: true,
          frozenAt: new Date().toISOString(),
          snapshotPath: result.snapshotRelPath,
        },
      }));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  if (!workspaceRoot) {
    return (
      <main className="studio-pane">
        <EmptyState
          className="studio-empty"
          icon={<FileText size={24} />}
          title={t("studio.empty.noWorkspace.title")}
          description={t("studio.empty.noWorkspace.description")}
        />
      </main>
    );
  }

  if (loading || !state) {
    return (
      <main className="studio-pane">
        <EmptyState
          className="studio-empty"
          icon={<RefreshCcw size={24} />}
          title={t("studio.loading")}
        />
      </main>
    );
  }

  const releaseOpen = releaseStatusOpen && state.bodyIsText;

  return (
    <main className="studio-pane">
      <ModeHeader
        className="studio-header"
        titleAs="h1"
        title={t("studio.title")}
        subtitle={t("studio.subtitle")}
        actions={(
          <div className="studio-header-actions">
          <Button variant="ghost" size="sm" aria-pressed={releaseOpen}
            disabled={!workspaceRoot || !state.bodyIsText} onClick={() => setReleaseStatusOpen((open) => !open)}>
            {t("studio.release.title")}
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<Save size={14} />}
            onClick={() => void saveNow()}
            disabled={saving}
          >
            {saving ? t("studio.saving") : t("studio.save")}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            icon={<Trash2 size={14} />}
            onClick={() => void deleteCurrentState()}
            disabled={busyAction === "delete"}
          >
            {t("studio.reset")}
          </Button>
          </div>
        )}
      />

      <div className="studio-layout">
        <aside className="studio-step-rail" aria-label={t("studio.steps.label")}>
          {STUDIO_STEPS.map((step, index) => (
            <button
              key={step}
              type="button"
              className={[
                "studio-step-button",
                state.currentStep === step ? "active" : "",
                index < currentStepIndex ? "complete" : "",
              ]
                .filter(Boolean)
                .join(" ")}
              disabled={!state.bodyIsText}
              onClick={() => goTo(step)}
            >
              <span className="studio-step-index">{index + 1}</span>
              <span>{t(`studio.step.${step}`)}</span>
            </button>
          ))}

          {releaseOpen && workspaceRoot && summaries.length > 0 ? (
            <UnfinishedReleases key={workspaceRoot} workspaceRoot={workspaceRoot} summaries={summaries} revision={releaseRevision}
              onSelect={(docId) => void loadState(docId)} />
          ) : summaries.length > 0 ? (
            <div className="studio-state-list">
              <h2>{t("studio.states.title")}</h2>
              {summaries.slice(0, 6).map((summary) => (
                <button
                  type="button"
                  key={summary.docId}
                  className={summary.docId === state.docId ? "active" : ""}
                  onClick={() => void loadState(summary.docId)}
                  title={summary.title || summary.docId}
                >
                  <span>{summary.title || summary.docId}</span>
                  <small>{t(`studio.step.${summary.currentStep}`)}</small>
                </button>
              ))}
            </div>
          ) : null}
        </aside>

        {!state.bodyIsText ? (
          <section className="studio-workbench">
            <StatusBanner tone="warning">
              <span>{t("studio.olderDraft.check")}</span>
              <Button size="sm" onClick={() => patchWaiting({ bodyIsText: true })}>
                {t("studio.olderDraft.confirm")}
              </Button>
            </StatusBanner>
            <div className="studio-step-panel studio-sections-panel">
              {/* Rich mode would rewrite a header that is still in the draft. */}
              <MarkdownSourceEditor
                value={state.bodyDraft}
                onChange={(bodyDraft) => patchWaiting({ bodyDraft })}
              />
            </div>
          </section>
        ) : releaseOpen && workspaceRoot ? (
          <ReleaseStatusPanel key={`${workspaceRoot}:${state.docId}`} workPath={workspaceRoot} docId={state.docId}
            onEvidenceChange={() => setReleaseRevision((value) => value + 1)}
            onOpenDocument={onOpenDocument} onOpenOutbox={onOpenOutbox}
            onOpenStep={(step) => { setReleaseStatusOpen(false); goTo(step); }} />
        ) : <section className="studio-workbench">
          {state.currentStep === "source" ? (
            <SourceStep
              state={state}
              activeDocument={activeDocument}
              canCreateDocument={canCreateDocument}
              busy={busyAction === "create"}
              onPatch={patchState}
              onUseActive={useActiveDocument}
              onCreate={() => void createDocumentFromSource()}
            />
          ) : null}

          {state.currentStep === "template" ? (
            <TemplateStep
              category={category}
              templates={filteredTemplates}
              activeTemplateSlug={activeTemplateSlug}
              loading={libraryLoading}
              error={libraryError}
              busyAction={busyAction}
              onCategory={setCategory}
              onApply={(template) => void applyTemplate(template)}
            />
          ) : null}

          {state.currentStep === "guidelines" ? (
            <GuidelinesStep
              guidelines={filteredGuidelines}
              selectedIds={state.guidelineIds}
              loading={libraryLoading}
              error={libraryError}
              onToggle={toggleGuideline}
            />
          ) : null}

          {state.currentStep === "sections" ? (
            <SectionsStep
              value={state.bodyDraft}
              editorMode={editorMode}
              lintIssues={lintIssues}
              lintLoading={lintLoading}
              canModifyDocument={canModifyDocument}
              busy={busyAction === "apply"}
              onEditorMode={setEditorMode}
              onChange={(bodyDraft) => patchState((prev) => ({ ...prev, bodyDraft }))}
              onDismissLint={dismissLintIssue}
              onApply={() => void applyBody()}
            />
          ) : null}

          {state.currentStep === "hwp" ? (
            <HwpStep
              state={state}
              busyAction={busyAction}
              onPatch={patchState}
              onScan={() => void scanHwpFields()}
              onFill={() => void fillHwpTemplate()}
              onRevealPath={onRevealPath}
            />
          ) : null}

          {state.currentStep === "export" ? (
            <ExportStep
              state={state}
              canRun={canUseDocumentActions}
              busy={busyAction === "export"}
              onToggleFormat={toggleFormat}
              onRun={() => void runExport()}
              onRevealPath={onRevealPath}
            />
          ) : null}

          {state.currentStep === "package" ? (
            <PackageStep
              state={state}
              canFreeze={canUseDocumentActions && canModifyDocument}
              busy={busyAction === "package"}
              onFreeze={() => void freezePackage()}
              onRevealPath={onRevealPath}
            />
          ) : null}

          <footer className="studio-nav">
            <Button
              variant="ghost"
              icon={<ChevronLeft size={14} />}
              onClick={() => goTo(previousStudioStep(state.currentStep))}
              disabled={state.currentStep === "source"}
            >
              {t("studio.nav.previous")}
            </Button>
            <Button
              variant={
                state.currentStep === "template" || state.currentStep === "guidelines"
                  ? "primary"
                  : "secondary"
              }
              icon={<ChevronRight size={14} />}
              onClick={() => goTo(nextStudioStep(state.currentStep))}
              disabled={state.currentStep === "package"}
            >
              {t("studio.nav.next")}
            </Button>
          </footer>
        </section>}
      </div>
    </main>
  );
}

function SourceStep({
  state,
  activeDocument,
  canCreateDocument,
  busy,
  onPatch,
  onUseActive,
  onCreate,
}: {
  state: StudioState;
  activeDocument: DocumentPayload | null;
  canCreateDocument: boolean;
  busy: boolean;
  onPatch: (updater: (prev: StudioState) => StudioState) => void;
  onUseActive: () => void;
  onCreate: () => void;
}) {
  const { t } = useTranslation();
  const activeDocType = frontmatterScalar(activeDocument?.meta, "type") ?? "reference";
  return (
    <div className="studio-step-panel">
      <div className="studio-step-head">
        <FileText size={20} />
        <div>
          <h2>{t("studio.source.title")}</h2>
          <p>{t("studio.source.description")}</p>
        </div>
      </div>

      {activeDocument ? (
        <Button type="button" variant="secondary" className="studio-active-document" onClick={onUseActive}>
          <span className="studio-document-card">
            <span className="studio-document-summary">
              <strong>{activeDocument.title}</strong>
              <small>{activeDocument.relPath} · {activeDocType}</small>
            </span>
            <span className="studio-document-action">{t("studio.source.useActive")}</span>
          </span>
        </Button>
      ) : (
        <EmptyState className="studio-step-empty" title={t("studio.source.noActive")} />
      )}

      <div className="studio-form-grid">
        <Field label={t("studio.source.field.title")}>
          <TextInput
            value={state.source.title}
            onChange={(event) =>
              onPatch((prev) => ({
                ...prev,
                source: { ...prev.source, title: event.target.value, mode: "newDocument" },
              }))
            }
            placeholder={t("studio.source.field.title.placeholder")}
          />
        </Field>
        <Field label={t("studio.source.field.type")}>
          <TextInput
            value={state.source.docType}
            onChange={(event) =>
              onPatch((prev) => ({
                ...prev,
                source: { ...prev.source, docType: event.target.value, mode: "newDocument" },
              }))
            }
            placeholder={t("studio.source.field.type.placeholder")}
          />
        </Field>
        <Field label={t("studio.source.field.path")} helper={t("studio.source.field.path.helper")}>
          <TextInput
            value={state.source.targetRelPath ?? ""}
            onChange={(event) =>
              onPatch((prev) => ({
                ...prev,
                source: {
                  ...prev.source,
                  targetRelPath: event.target.value,
                  mode: "newDocument",
                },
              }))
            }
            placeholder={t("studio.source.field.path.placeholder")}
          />
        </Field>
      </div>

      <div className="studio-action-row">
        <Button
          variant="primary"
          icon={<FilePlus2 size={14} />}
          onClick={onCreate}
          disabled={!canCreateDocument || busy}
        >
          {busy ? t("studio.source.creating") : t("studio.source.create")}
        </Button>
      </div>
    </div>
  );
}

function TemplateStep({
  category,
  templates,
  activeTemplateSlug,
  loading,
  error,
  busyAction,
  onCategory,
  onApply,
}: {
  category: DocumentCategory | "all";
  templates: TemplateSummary[];
  activeTemplateSlug: string | null;
  loading: boolean;
  error: string | null;
  busyAction: string | null;
  onCategory: (category: DocumentCategory | "all") => void;
  onApply: (template: TemplateSummary) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="studio-step-panel">
      <div className="studio-step-head">
        <Library size={20} />
        <div>
          <h2>{t("studio.template.title")}</h2>
          <p>{t("studio.template.description")}</p>
        </div>
      </div>

      <SegmentedControl
        className="studio-segmented"
        label={t("studio.category.label")}
        value={category}
        options={CATEGORY_OPTIONS.map(({ value, key }) => ({ value, label: t(key) }))}
        onChange={onCategory}
      />

      {loading ? <EmptyState className="studio-step-empty" title={t("studio.library.loading")} role="status" /> : null}
      {error ? <StatusBanner tone="danger">{error}</StatusBanner> : null}
      {!loading && templates.length === 0 ? (
        <EmptyState className="studio-step-empty" title={t("studio.template.empty")} />
      ) : null}

      <div className="studio-template-grid">
        {templates.map((template) => {
          const titlePlaceholder = /\{\{\s*title\s*\}\}/g;
          const title = /^\{\{\s*title\s*\}\}$/.test(template.title.trim())
            ? template.slug
            : template.title.replace(titlePlaceholder, t("studio.template.sampleTitle"));
          const summary = template.summary?.replace(titlePlaceholder, () => title);
          const categoryKey = CATEGORY_OPTIONS.find(({ value }) => value === template.document_type_category)?.key;
          return (
            <Button
              type="button"
              variant="secondary"
              key={template.id}
              className={activeTemplateSlug === template.slug ? "active" : ""}
              onClick={() => onApply(template)}
              disabled={busyAction === `template:${template.id}`}
            >
              <span className="studio-template-card">
                <strong>{title}</strong>
                <span>
                  {t(categoryKey ?? "studio.template.unknownCategory")} · {template.business_unit_slug ?? t("studio.scope.global")} · {t("studio.template.version", { version: template.version })}
                </span>
                {summary ? <small>{summary}</small> : null}
              </span>
            </Button>
          );
        })}
      </div>
    </div>
  );
}

function GuidelinesStep({
  guidelines,
  selectedIds,
  loading,
  error,
  onToggle,
}: {
  guidelines: GuidelineSummary[];
  selectedIds: string[];
  loading: boolean;
  error: string | null;
  onToggle: (id: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="studio-step-panel">
      <div className="studio-step-head">
        <BookOpen size={20} />
        <div>
          <h2>{t("studio.guidelines.title")}</h2>
          <p>{t("studio.guidelines.description")}</p>
        </div>
      </div>
      {loading ? <EmptyState className="studio-step-empty" title={t("studio.library.loading")} role="status" /> : null}
      {error ? <StatusBanner tone="danger">{error}</StatusBanner> : null}
      {!loading && guidelines.length === 0 ? (
        <EmptyState className="studio-step-empty" title={t("studio.guidelines.empty")} />
      ) : null}
      <div className="studio-guideline-list">
        {guidelines.map((guideline) => {
          const checked = selectedIds.includes(guideline.id);
          return (
            <div key={guideline.id} className={checked ? "studio-check-row active" : "studio-check-row"}>
              <Field
                label={guideline.title}
                helper={[guideline.scope === "global" ? t("studio.scope.global") : guideline.scope,
                  guideline.business_unit_slug, guideline.document_type_code].filter(Boolean).join(" · ")}
              >
                <input type="checkbox" checked={checked} onChange={() => onToggle(guideline.id)} />
              </Field>
            </div>
          );
        })}
      </div>
      <div className="studio-count-strip">
        {t("studio.guidelines.selected", { count: selectedIds.length })}
      </div>
    </div>
  );
}

function SectionsStep({
  value,
  editorMode,
  lintIssues,
  lintLoading,
  canModifyDocument,
  busy,
  onEditorMode,
  onChange,
  onDismissLint,
  onApply,
}: {
  value: string;
  editorMode: EditorMode;
  lintIssues: GaejosikLintIssue[];
  lintLoading: boolean;
  canModifyDocument: boolean;
  busy: boolean;
  onEditorMode: (mode: EditorMode) => void;
  onChange: (value: string) => void;
  onDismissLint: (issueId: string) => void;
  onApply: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="studio-step-panel studio-sections-panel">
      <div className="studio-step-head">
        <FileText size={20} />
        <div>
          <h2>{t("studio.sections.title")}</h2>
          <p>{t("studio.sections.description")}</p>
        </div>
      </div>
      <div className="studio-editor-toolbar">
        <SegmentedControl<EditorMode>
          className="studio-segmented"
          label={t("studio.sections.editorMode")}
          value={editorMode}
          options={[
            { value: "rich", label: t("studio.sections.rich") },
            { value: "source", label: t("studio.sections.source") },
          ]}
          onChange={onEditorMode}
        />
        <Button
          variant="primary"
          size="sm"
          icon={<Save size={14} />}
          disabled={!canModifyDocument || busy}
          onClick={onApply}
        >
          {busy ? t("studio.sections.applying") : t("studio.sections.apply")}
        </Button>
      </div>
      <div className={lintIssues.length > 0 ? "studio-lint-strip active" : "studio-lint-strip"}>
        <span>
          {lintLoading
            ? t("studio.sections.lint.checking")
            : t("studio.sections.lint.count", { count: lintIssues.length })}
        </span>
        {lintIssues.slice(0, 4).map((issue) => (
          <Button key={issue.id} type="button" variant="ghost" size="sm" onClick={() => onDismissLint(issue.id)}>
            <span className="studio-lint-content">
              <span>{issue.line}</span>
              {issue.suggestion}
              <X size={12} />
            </span>
          </Button>
        ))}
      </div>
      {editorMode === "rich" ? (
        <div className="studio-rich-editor">
          <RichMarkdownEditor
            textOnly
            value={value}
            onChange={onChange}
            readOnly={!canModifyDocument}
            lintIssues={lintIssues}
          />
        </div>
      ) : (
        <MarkdownSourceEditor
          value={value}
          onChange={onChange}
          readOnly={!canModifyDocument}
          lintIssues={lintIssues}
        />
      )}
    </div>
  );
}

function HwpStep({
  state,
  busyAction,
  onPatch,
  onScan,
  onFill,
  onRevealPath,
}: {
  state: StudioState;
  busyAction: string | null;
  onPatch: (updater: (prev: StudioState) => StudioState) => void;
  onScan: () => void;
  onFill: () => void;
  onRevealPath?: (path: string) => void;
}) {
  const { t, locale } = useTranslation();
  const hwpStatus = state.hwpFields.status;
  const hwpStatusKey: Record<StudioState["hwpFields"]["status"], string> = {
    placeholder: "studio.release.state.pending",
    ready: "skills.runtime.readyShort",
    filled: "studio.release.state.done",
    manualFallback: "studio.hwp.manualFallback",
    error: "inbox.processed.status.failed",
  };
  const fieldCount = state.hwpFields.fields.length;
  const templateKey = state.template?.hwpxTemplateKey ?? "";
  const canFill = fieldCount > 0 && state.hwpFields.status !== "manualFallback";
  return (
    <div className="studio-step-panel">
      <div className="studio-step-head">
        <FileArchive size={20} />
        <div>
          <h2>{t("studio.hwp.title")}</h2>
          <p>{t("studio.hwp.description")}</p>
        </div>
      </div>

      <div className="studio-hwp-source">
        <Field label={t("studio.hwp.templateKey")}>
          <TextInput value={templateKey || t("studio.hwp.noTemplateKey")} readOnly />
        </Field>
        <Field
          label={t("studio.hwp.templatePath")}
          helper={t("studio.hwp.templatePath.helper")}
        >
          <TextInput
            value={state.hwpFields.templatePath ?? ""}
            onChange={(event) =>
              onPatch((prev) => ({
                ...prev,
                hwpFields: {
                  ...prev.hwpFields,
                  templatePath: event.target.value || null,
                },
              }))
            }
            placeholder={t("studio.hwp.templatePath.placeholder")}
          />
        </Field>
      </div>

      <div className="studio-action-row">
        <Button
          variant={canFill ? "secondary" : "primary"}
          icon={<Search size={14} />}
          onClick={onScan}
          disabled={busyAction === "hwp-scan"}
        >
          {busyAction === "hwp-scan" ? t("studio.hwp.scanning") : t("studio.hwp.scan")}
        </Button>
        <Button
          variant={canFill ? "primary" : "secondary"}
          icon={<Wand2 size={14} />}
          onClick={onFill}
          disabled={!canFill || busyAction === "hwp-fill"}
        >
          {busyAction === "hwp-fill" ? t("studio.hwp.filling") : t("studio.hwp.fill")}
        </Button>
      </div>

      <div className="studio-hwp-status">
        <strong>{t("studio.hwp.status", { status: locale === "ko" && hwpStatusKey[hwpStatus] ? t(hwpStatusKey[hwpStatus]) : hwpStatus })}</strong>
        <span>{t("studio.hwp.fields", { count: fieldCount })}</span>
        {state.hwpFields.formFilledCount > 0 ? (
          <span>{t("studio.hwp.formFilled", { count: state.hwpFields.formFilledCount })}</span>
        ) : null}
      </div>

      {state.hwpFields.warnings.length > 0 || state.hwpFields.unmatchedFields.length > 0 ? (
        <div className="studio-inline-error">
          {state.hwpFields.warnings.map((warning) => (
            <span key={warning}>{warning}</span>
          ))}
          {state.hwpFields.unmatchedFields.length > 0 ? (
            <span>{t("studio.hwp.unmatched", { fields: state.hwpFields.unmatchedFields.join(", ") })}</span>
          ) : null}
        </div>
      ) : null}

      {state.hwpFields.validationChecks.length > 0 ? (
        <div className="studio-hwp-checks">
          {state.hwpFields.validationChecks.map((check) => (
            <span key={`${check.name}-${check.status}`}>
              {check.name}: {check.status}
              {check.reason ? ` (${check.reason})` : ""}
            </span>
          ))}
        </div>
      ) : null}

      {fieldCount > 0 ? (
        <div className="studio-hwp-fields">
          {state.hwpFields.fields.map((field) => {
            const cleared = state.hwpFields.clearedKeys.includes(field.key);
            return (
              <Field
                key={field.key}
                label={`${field.label} (${field.occurrences})`}
                helper={
                  cleared
                    ? [fieldHelper(field, t), t("studio.hwp.field.cleared")].filter(Boolean).join(" · ")
                    : fieldHelper(field, t)
                }
              >
                <div className="studio-hwp-field-row">
                  <TextArea
                    value={cleared ? "" : state.hwpFields.values[field.key] ?? ""}
                    disabled={cleared}
                    onChange={(event) =>
                      onPatch((prev) => ({
                        ...prev,
                        hwpFields: {
                          ...prev.hwpFields,
                          values: {
                            ...prev.hwpFields.values,
                            [field.key]: event.target.value,
                          },
                        },
                      }))
                    }
                  />
                  <Button
                    variant="ghost"
                    size="sm"
                    icon={cleared ? <RefreshCcw size={12} /> : <Trash2 size={12} />}
                    aria-pressed={cleared}
                    aria-label={t(cleared ? "studio.hwp.field.undoClear" : "studio.hwp.field.clear", {
                      field: field.label,
                    })}
                    onClick={() =>
                      onPatch((prev) => ({
                        ...prev,
                        hwpFields: {
                          ...prev.hwpFields,
                          clearedKeys: cleared
                            ? prev.hwpFields.clearedKeys.filter((key) => key !== field.key)
                            : [...prev.hwpFields.clearedKeys, field.key],
                        },
                      }))
                    }
                  >
                    {t(cleared ? "studio.hwp.field.undoClearShort" : "studio.hwp.field.clearShort")}
                  </Button>
                </div>
              </Field>
            );
          })}
        </div>
      ) : (
        <EmptyState
          className="studio-step-empty"
          title={t("studio.hwp.placeholder.title")}
          description={t("studio.hwp.placeholder.description")}
        />
      )}

      {state.hwpFields.lastOutputPath ? (
        <div className="studio-result-block">
          <strong>{t("studio.hwp.lastOutput")}</strong>
          <Button type="button" variant="ghost" size="sm" onClick={() => onRevealPath?.(state.hwpFields.lastOutputPath!)}>
            {state.hwpFields.lastOutputPath}
          </Button>
        </div>
      ) : null}
      </div>
  );
}

function fieldHelper(
  field: StudioHwpTemplateFieldState,
  t: (key: string, vars?: Record<string, string | number>) => string,
): string | undefined {
  const parts = [
    field.required ? t("studio.hwp.field.required") : null,
    field.source ? t("studio.hwp.field.source", { source: field.source }) : null,
    typeof field.confidence === "number"
      ? t("studio.hwp.field.confidence", { confidence: Math.round(field.confidence * 100) })
      : null,
  ].filter(Boolean);
  return parts.length > 0 ? parts.join(" · ") : undefined;
}

function ExportStep({
  state,
  canRun,
  busy,
  onToggleFormat,
  onRun,
  onRevealPath,
}: {
  state: StudioState;
  canRun: boolean;
  busy: boolean;
  onToggleFormat: (format: ExportFormat) => void;
  onRun: () => void;
  onRevealPath?: (path: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="studio-step-panel">
      <div className="studio-step-head">
        <Send size={20} />
        <div>
          <h2>{t("studio.export.title")}</h2>
          <p>{t("studio.export.description")}</p>
        </div>
      </div>
      <div className="studio-format-list">
        {FORMAT_OPTIONS.map((format) => (
          <div key={format} className={state.export.formats.includes(format) ? "studio-check-row active" : "studio-check-row"}>
            <Field label={format.toUpperCase()}>
              <input
                type="checkbox"
                checked={state.export.formats.includes(format)}
                onChange={() => onToggleFormat(format)}
              />
            </Field>
          </div>
        ))}
      </div>
      <div className="studio-action-row">
        <Button
          variant="primary"
          icon={<Send size={14} />}
          onClick={onRun}
          disabled={!canRun || busy}
        >
          {busy ? t("studio.export.running") : t("studio.export.run")}
        </Button>
      </div>
      {state.export.summary ? (
        <div className="studio-result-block">
          <strong>{t("studio.export.lastRun")}</strong>
          <span>{state.export.summary}</span>
          {state.export.manifestPath ? (
            <Button type="button" variant="ghost" size="sm" onClick={() => onRevealPath?.(state.export.manifestPath!)}>
              {state.export.manifestPath}
            </Button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

function PackageStep({
  state,
  canFreeze,
  busy,
  onFreeze,
  onRevealPath,
}: {
  state: StudioState;
  canFreeze: boolean;
  busy: boolean;
  onFreeze: () => void;
  onRevealPath?: (path: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="studio-step-panel">
      <div className="studio-step-head">
        <PackageCheck size={20} />
        <div>
          <h2>{t("studio.package.title")}</h2>
          <p>{t("studio.package.description")}</p>
        </div>
      </div>
      <div className="studio-package-summary">
        <div>
          <span>{t("studio.package.document")}</span>
          <strong>{state.source.targetRelPath ?? state.source.documentPath ?? "-"}</strong>
        </div>
        <div>
          <span>{t("studio.package.manifest")}</span>
          <strong>{state.export.manifestPath ?? t("studio.package.noManifest")}</strong>
        </div>
        <div>
          <span>{t("studio.package.snapshot")}</span>
          <strong>{state.package.snapshotPath ?? t("studio.package.notFrozen")}</strong>
        </div>
      </div>
      <div className="studio-action-row">
        <Button
          variant="primary"
          icon={<PackageCheck size={14} />}
          onClick={onFreeze}
          disabled={!canFreeze || busy}
        >
          {busy ? t("studio.package.freezing") : t("studio.package.freeze")}
        </Button>
        {state.package.snapshotPath ? (
          <Button
            variant="secondary"
            icon={<FileText size={14} />}
            onClick={() => onRevealPath?.(state.package.snapshotPath!)}
          >
            {t("studio.package.reveal")}
          </Button>
        ) : null}
      </div>
      <div className="studio-inline-note">{t("studio.package.localOnly")}</div>
    </div>
  );
}
