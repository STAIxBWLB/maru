import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { Compartment, EditorState, RangeSetBuilder } from "@codemirror/state";
import {
  Decoration,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  type DecorationSet,
} from "@codemirror/view";
import { useEffect, useMemo, useRef } from "react";
import type { GaejosikLintIssue } from "../../lib/studio";

interface MarkdownSourceEditorProps {
  value: string;
  onChange: (value: string) => void;
  readOnly?: boolean;
  lintIssues?: GaejosikLintIssue[];
}

export function MarkdownSourceEditor({
  value,
  onChange,
  readOnly = false,
  lintIssues = [],
}: MarkdownSourceEditorProps) {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const readOnlyCompartment = useMemo(() => new Compartment(), []);
  const editableCompartment = useMemo(() => new Compartment(), []);
  const lintCompartment = useMemo(() => new Compartment(), []);
  const latestValueRef = useRef(value);
  const onChangeRef = useRef(onChange);
  const lintIssuesRef = useRef(lintIssues);
  const lintSignature = useMemo(
    () => lintIssues.map((issue) => `${issue.id}:${issue.line}:${issue.column}`).join("|"),
    [lintIssues],
  );

  useEffect(() => {
    latestValueRef.current = value;
  }, [value]);

  useEffect(() => {
    onChangeRef.current = onChange;
  }, [onChange]);

  useEffect(() => {
    lintIssuesRef.current = lintIssues;
  }, [lintIssues]);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;

    const view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: latestValueRef.current,
        extensions: [
          lineNumbers(),
          highlightActiveLineGutter(),
          highlightActiveLine(),
          history(),
          markdown(),
          keymap.of([...defaultKeymap, ...historyKeymap]),
          readOnlyCompartment.of(EditorState.readOnly.of(readOnly)),
          editableCompartment.of(EditorView.editable.of(!readOnly)),
          EditorView.lineWrapping,
          lintCompartment.of(
            EditorView.decorations.compute([], (state) =>
              buildLintDecorations(state, lintIssuesRef.current),
            ),
          ),
          EditorView.updateListener.of((update) => {
            if (!update.docChanged) return;
            const next = update.state.doc.toString();
            latestValueRef.current = next;
            onChangeRef.current(next);
          }),
        ],
      }),
    });
    viewRef.current = view;

    return () => {
      view.destroy();
      if (viewRef.current === view) viewRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- readOnly is applied via readOnlyCompartment.reconfigure in a separate effect below; including it here would recreate the whole CodeMirror view on every toggle instead of reconfiguring in place
  }, [editableCompartment, lintCompartment, readOnlyCompartment]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch({
      effects: [
        readOnlyCompartment.reconfigure(EditorState.readOnly.of(readOnly)),
        editableCompartment.reconfigure(EditorView.editable.of(!readOnly)),
      ],
    });
  }, [editableCompartment, readOnly, readOnlyCompartment]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    view.dispatch({
      effects: lintCompartment.reconfigure(
        EditorView.decorations.compute([], (state) =>
          buildLintDecorations(state, lintIssuesRef.current),
        ),
      ),
    });
  }, [lintCompartment, lintSignature]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    // The editor holds lines. Other line endings are no change, which would be reported
    // as an edit and rewrite the draft.
    const { doc } = view.state;
    if (view.state.toText(value).eq(doc)) return;
    view.dispatch({
      changes: { from: 0, to: doc.length, insert: value },
    });
  }, [value]);

  return <div ref={hostRef} className="studio-codemirror-editor" />;
}

function buildLintDecorations(state: EditorState, issues: GaejosikLintIssue[]): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  for (const issue of issues) {
    if (issue.line < 1 || issue.line > state.doc.lines) continue;
    const line = state.doc.line(issue.line);
    const from = Math.min(line.to, line.from + Math.max(0, issue.column - 1));
    const to = Math.min(line.to, line.from + Math.max(issue.column, issue.endColumn - 1));
    if (to <= from) continue;
    builder.add(
      from,
      to,
      Decoration.mark({
        class: "cm-gaejosik-violation",
        attributes: {
          title: `${issue.message} ${issue.suggestion}`,
          "data-rule": issue.rule,
        },
      }),
    );
  }
  return builder.finish();
}
