# Document Studio (M2)

The `studio` activity-rail mode (label 스튜디오 / Studio) is a 7-step authoring
wizard that folds ad-hoc dialogs into one guided flow, backed by the M3 template
and M4 export subsystems. Shipped in Phase 4 W11–W12.

## The 7 steps

1. **Source** — start from an existing document or a blank draft.
2. **Template** — pick a Markdown template from the workspace's
   `.maru/templates/` using `src/lib/officeLibrary.ts`.
3. **Guideline** — attach enabled writing rules from the workspace's
   `.maru/rules/` using the same local library.
4. **Sections** — edit section drafts in Rich or Source mode. Runs a debounced
   (350 ms) 개조식 (gaejosik) lint: violations underline via CodeMirror
   decorations (source) or a BlockNote `gaejosikLint` mark (rich). Dismissals
   persist under workspace-state `composer.lintDismissals` with a per-document
   Studio fallback.
5. **HWP fields** — HWPX `{{field}}` placeholder map. Enter a workspace-relative
   HWPX path to scan and fill a local template. Existing Studio state with
   `source: hwp_cli_skill` can still use one of the six released Korean aliases
   as its template key. Existing `hwpx_skill` keys, including template stems
   such as `사업계획서_기본` and compatibility keys such as
   `business_plan_default`, with or without `.hwpx`, map to the same aliases
   in `hwp_cli_template.rs`. The native alias path runs `hwp new --template`,
   scans and fills slots, and validates the staged file before publication to
   `.maru/studio/filled/`. A workspace template path overrides a legacy
   `hwpx_skill` key and uses `template_get_fields` / `template_fill_hwpx`:
   fields come from `hwp slots --forms --json`, whose `fields` list merges
   every `{{slot}}` (under its normalized key) with the Korean form labels:
   label cells (`formLabel`) and inline `라벨:` text (`inlineLabel`). The fill
   is built in a staging directory next to the output in one pass: `hwp fill
   --forms --data … --json --allow-partial` gets every requested value and
   fills slots (padded `{{ name }}` too), the cell next to or below a label
   cell, inline labels, `라벨(  )` blanks, `□옵션` checkboxes and `(라벨:  )`
   blanks. A requested slot it cannot fill fails the fill closed; a form key it
   cannot match stays in `unmatchedFields`. `replacedCount` counts the slot
   keys and `formFilledCount` the form keys; `hwp validate --json` and `hwp
   info --json` check the staged file, which is then published atomically. The
   output may not be the template itself, through a symlink or another
   spelling either. Without a released `hwp` (>= 1.3.0) the field scan and the
   fill fail closed with their `cli_missing:` / `hwp_version:` reason and write
   nothing.
6. **Export** — wraps `export_plan` + the M4 dispatch pipeline (docx / hwpx / pdf
   with a sha256 manifest; see below).
7. **Package** — applies the local body and freezes a version snapshot.
   `studio_apply_body` replaces only the text and keeps every byte above it
   (see "Header and text").

## State

Per-document Studio state persists at
`<workspace>/.maru/studio/<doc-id>/state.json` via `src-tauri/src/studio/mod.rs`:
`studio_state_list`, `studio_state_read`, `studio_state_save`,
`studio_state_delete`, `studio_apply_body`. This directory is disposable runtime
data (gitignored) — canonical content stays in the source markdown.

### Header and text

The draft (`bodyDraft`) is the text of the note without its header. Opening and
Apply use one boundary, and no comparison of text: the first line is `---` (a
byte order mark before it and white space behind it are allowed), the header
ends at the next line that is `---` and nothing else, and the blank lines below
it belong to the header. `studioText` in `src/lib/studio.ts` takes the draft
from it, `text_start` in `studio/mod.rs` keeps what is above it, and
`src-tauri/testdata/studio-text.json` holds both to the same answers. The body
of the vault reader is not used, because it takes some headers for text. A
draft that starts with lines that would become a header is not written into a
note without one: the error says how to keep them as text. Rich mode shows the
whole draft (`textOnly`).

`bodyIsText: true` in the state says that the draft is only text. A state of an
older version has no such field and its draft can hold the header, or a part of
it that ends with the closing `---` line. When it is read, `settle_older_draft`
takes an untouched draft from the note again, and marks a draft without a `---`
line as text. Any other draft stays as it is with `bodyIsText: false`, and
locks Studio: whatever step was saved, it shows only a banner that asks the
person to check the draft, the draft in Source mode and the button that
confirms it. Save, Reset and opening another draft still work. `patchState` in
`StudioMode.tsx` changes no draft that waits; only `patchWaiting` does, for its
text and for that button, which sets the field to `true` and nothing else.

Limit: Rich mode of v1.1.41 could turn the `---` lines of a header into a
heading or another kind of line. That needs a note that starts with a byte order
mark, or a property name that starts with `---`. Such a draft has no `---` line
and counts as text, so look at the start of it before you apply it.

Frontend: `src/components/studio/StudioMode.tsx` +
`src/components/studio/MarkdownSourceEditor.tsx`.

## Export pipeline (M4)

Studio Step 6 drives the same pipeline exposed by the `export_*` Tauri commands
and the command palette (`src-tauri/src/export/`):

- `export/manifest.rs` — `manifest.yaml` next to a `<source-stem>.exports/`
  bundle. The manifest is the SSOT for export state and the only place output
  sha256s live.
- `export/validate.rs` — per-output existence and sha256 checks plus the
  format structure checks of `artifact_checks.rs`: HWPX through `hwp validate
  --json` and `hwp info --json` (`zip-safety`, `hwpx-sections`, or
  `hwpx-structure` with hwp's first error), with a reduced offline
  `hwpx-structure` check (ZIP, `mimetype`, a `Contents/section*.xml`) when
  `hwp` is unavailable; DOCX and PDF locally.
- `export/dispatch.rs` — a single "Export bundle" command drives
  `pending → ready/failed` using deterministic local converters: `pandoc`
  (DOCX), the released `hwp` (`hwp new --from <md> --preset report` for HWPX,
  and `hwp convert <hwpx> --to pdf` for a PDF when the bundle's HWPX output is
  Ready), and `pandoc` as the PDF fallback; a pandoc PDF after an `hwp`
  failure keeps the `hwp` reason on its dispatch result. Missing converters, missing outputs,
  and source-hash drift surface as partial failures rather than silent success.

## Release status

The Release status panel reads the saved Studio state and checks the artifacts
in the selected workspace. Refresh after editing, exporting, or removing an
artifact to see its current status.

| Stage | Evidence |
| --- | --- |
| Draft | The source document exists and its frontmatter status has advanced past draft. |
| Template fill | Studio records a successful fill and its output is at least as recent as the source. |
| Render and verify | The export manifest binds the current source path and digest to an output that passes validation. |
| Send copy | A Shared Outbox receipt links the export path and digest to a current staged copy with a passing metadata check. |
| Record | The receipt identifies the same staged copy and records when it was staged. |

Stages with missing evidence are pending. Existing artifacts linked to an
older input are stale. Prepare a Shared Outbox copy from a verified export. Studio shows the
personal fields that ahwp reports before the copy counts as ready. Metadata
removal requires a writable protection verdict and operates on the staged
copy. The export and source retain their original bytes. Other formats remain
unchecked. The Studio rail lists saved sessions with an unfinished release.

The opt-in macOS smoke test uses the installed ahwp with the protection
verdict. Set `MARU_STUDIO_RELEASE_NATIVE=1` and select
`e2e-native/specs/studio-release.spec.ts` in the native WebDriver runner.
The fixture seeds a filled template, verified export, and Outbox receipt,
then checks metadata inspection and removal in the real app.

## Related invariants

- **Frontmatter byte-identity** — every field mutation goes through
  `src-tauri/src/frontmatter/ops.rs`; unrelated fields, comments, ordering, and
  quoting are preserved.
- **Provenance** — `create_document` emits `maru:template` / `maru:business_unit`
  / `maru:guidelines` as proper frontmatter (the W5 HTML-comment trailer is
  deprecated).

## Tests

Rust: `cargo test --lib` filters `template_fill`, `hwp_cli_template`,
`artifact_checks`, `doc_format`, `validate` (and the Studio state module). CI
has no `hwp`, so these tests drive stub `hwp` scripts through `MARU_HWP_BIN`.
The HWPX preview runs against the committed
`src-tauri/testdata/hwp-cli-plan-template.hwpx` (`hwp new --template
사업계획서`).
