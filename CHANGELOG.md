# Changelog

All notable changes to Maru. Format is loosely [Keep a Changelog](https://keepachangelog.com/);
entries are grouped by release milestone rather than one section per patch tag,
because releases cut frequently during active development. Versions before
**v0.3.0 shipped under the name Anchor**; the M0 rename landed in v0.3.0.

Dates are the release-tag dates. Only `feat`/`fix`-level changes are listed;
`chore(release)` version bumps and merge commits are omitted.


## v1.1.41 - Right Note (2027-01-02)

- Task requests to Google are sent only when you choose it. The calendar sync sends calendar requests only, and Apply web changes lists what it will send and asks first. The output of `maru calendar-sync --json` no longer has the keys `taskFailed` and `taskBlocked` (#815).
- Today shows which note each plan item, yesterday item and completed row means. An item whose note is missing or not certain says why, and Complete and Undo are off for it. In the yesterday list you can still choose Keep for later (#818, #819, #823, #824).
- Google requests from Today and Tasks:
  - The answer of Google decides whether a failed request waits, ends or asks for a sign-in. A refused task list can be repaired again after a later refusal (#810, #827).
  - A request whose note has a Google property twice waits and names the note. A completion or an undo is refused when the state of the note does not fit, with the cause and the next step (#809, #817).
  - An undo while a completion is being sent now queues a reopen. Send it with Refresh all in Sync status; before, the task stayed completed at Google (#825).
  - A second Maru process on the same workspace leaves a request alone while the first one sends it, and no longer takes it for interrupted (#813, #829).
  - Sync status lists request files that cannot be read and says why a request was not sent. When a run stops, `maru calendar-sync --json` still reports what Google confirmed (#812, #826, #828).
- Plans: work that ends late does not change the workspace or day on the screen, a carried-over item is placed once, and a manual plan says how it ended (#820, #822).
- Inbox:
  - In a workspace with an `inbox` section in `workspace.config.yaml`, accept, reject and trash take the lock that `achan` and the workspace scripts use, so they do not change the same items at the same time. Items that were not applied stay in the review with your decisions (#814, #831).
  - A folder of items that overlaps the state folder or the receipt ledger of the inbox is not listed (#831).
  - A failed Gmail call names a missing permission by the answer of Google, and no unread mail is not an error (#830).
- An edit of a note whose header Maru cannot read is refused with advice instead of writing a second header above it (#811).

## v1.1.40 - Sure Send (2026-12-31)

- Google requests from Today and Tasks follow the note and say what happened to them:
  - Completing or reopening a linked task uses a partial update instead of replacing the whole task (#784).
  - A held request names its real cause. "Sign-in required" appears only for a sign-in failure (#779, #791).
  - A new task or event whose result is unknown is never sent a second time. Today asks you to check Google first (#788, #792).
  - Retry sends only its own request, Apply web changes sends only the changes it just applied, and Refresh all lists each waiting request and asks first (#796).
  - Each request is checked against its note right before the call. It is sent with what the note says now, ended without a call, or held with a reason (#793, #801).
  - A completion that is undone before a sync is not sent (#785, #801, #805).
- Tasks shares one workspace lock with `atask` and rejects an edit that started from an older version of the note. Web changes are applied once, and interrupted ones are recovered when the local evidence is clear (#753, #757, #772, #773, #774).
- The Today review queue lists failed `ajob` jobs with a link to the job (#780, #781).
- The HWP editor bridge has new commands to inspect and build papers with figures, prepare a copy for blind review, and export PDF and HWP. No screen uses them yet (#747, #748, #756).
- Graph uses the shared vmem graph client in every placement and can add links from the live source (#669, #755).
- The rail, workspace tabs and Settings are simpler: Settings keeps search and Back visible, shows the active section and has a Close button (#770).
- Cmd/Ctrl+F in Settings goes to the Settings search and no longer opens the find bar of the document behind it (#807, #808).
- Inbox notices directories moved into a watched folder and changes under symlinked folders (#758, #765, #769, #771).
- Agent Console opens with the Maru palette (#737, #745).
- Shortened paths in Settings fields no longer start in the middle of a character (#741, #743, #744, #754).

## v1.1.39 - Tidy Rows (2026-12-06)

- A long frontmatter `status` or `type` in the document list stays on one line ending in "..." with the full value on hover, so it no longer overlaps the title. The Tasks and Meetings Settings path fields fill the row and show the end of the path, and the workspace tab strip no longer repeats a label that matches the mode name (#738, #739).
- Sites keeps each site name accessible in the narrow rail and shows the site's initial when it has no favicon. Settings numeric fields share one width and the Comms path fields show the end of the path. Studio guideline rows match the export format spacing (#730, #736).
- The Korean UI translates the remaining Today, Settings, task status and meeting labels, and task, Inbox, meeting and agent times use the app locale (#729, #735).
- Inbox ignores a channel-root `_index.json` and Office lock files (`~$*`) (#728, #734).
- The Comms Gmail card shows the newest run that covers Gmail, with its time, counts and digest (#727, #733).
- Sites resolves suite tools through the trusted install layout (#726, #732).
- Missions keep loading when one mission state file is corrupt, and the Review Queue names the skipped files (#725, #731).

## v1.1.38 - Polished Desk (2026-12-05)

- The Dashboard mode is retired. Today opens with a summary header: due-today, overdue and waiting task counts, catalog attention signals and recent documents, each opening the matching Tasks filter, Catalog view or document. A saved `dashboard` or `agents` mode opens Today (#692, #717).
- Settings has one Intake channels tab. Channel paths, the Gmail section and the Telegram monitor share one draft and one Save, and the former Comms links open the matching section (#694, #714).
- The surfaces added by the six-workspace design are polished (#715):
  - The review queue, Projects view, Studio release panel and Settings fields use the shared header, toolbar, field, empty-state and error-banner components (#716, #718, #719, #721).
  - Studio shows Korean step names, labels and buttons in the Korean UI, drops internal milestone labels, and keeps one primary action per step (#721, #722).
  - The workspace tab strip names the active workspace, the rail shows one active marker, and narrow windows no longer break the Sites hint or overlap terminal bar labels (#720).
  - Inbox groups its source toolbar and shows one processing heading; Comms aligns its channel cards with the header (#723).

## v1.1.37 - Form Panel (2026-12-05)

- The HWP editor moves to `@hwp-editor` 1.5.0. On a form document the editor shows its Form panel, which previews and applies field values through Maru's existing form commands. A refused edit shows the editor's code-based message (#626, #711).

## v1.1.36 - Suite Resolver (2026-12-05)

- Office skills and sites find `askill` in the package agent-suite installs, before falling back to npm global installs. The install must stay inside the agent-suite askill folder. When none is found, the error now suggests `asuite update askill` first (#708, #709).

## v1.1.35 - Probe Path (2026-12-04)

- Office AI dispatch checks the provider CLI with the same PATH it uses to run it. When Maru starts from Finder or the Dock and finds a forwarding wrapper such as cmux's Claude wrapper first, the probe can find the installed Claude CLI and dispatch continues past the former `claude not found in PATH` error (#705, #706).

## v1.1.34 - Six Workspaces (2026-12-04)

- The rail groups modes into six workspaces and pins App Hub at the bottom. Each workspace remembers its last-used mode (#674, #686).
- Workspace surface opens are counted by month under `<workspace>/.maru/usage/`. These counts stay local, including when Graph opens in the tool panel (#673, #681, #685).
- Today has a read-only review queue for pending Inbox items, drafts, unconfirmed meeting sources, failed jobs and runs, and pending vmem proposals. Each row opens the owning view. Proposal decisions happen in the vmem console (#676, #687, #691, #698).
- The Work workspace's Projects tab shows a searchable project hierarchy with related tasks, meetings, documents, and recent activity (#677, #688).
- Studio tracks five document release stages and shows when an edit makes an export stale. It can inspect and remove personal metadata from a staged HWP or HWPX copy through ahwp before it is shared. The original document and export are preserved (#678, #695).
- `maru agent run <agent-id> --work <path>` runs a saved agent headlessly. On macOS, agent jobs use launchd with weekday schedules. Existing schedules migrate once and the original file is archived. The in-app scheduler ticker has been removed, and scheduled runs retain their provider attribution (#675, #679, #682, #683, #689).
- Sites migrates bookmarks to registry v2. Family tools open through a healthy resident server first, with a local launcher as fallback. Reimporting by provider key updates the existing entry and preserves its placement (#667, #670).
- Install and update skills with askill. Maru removes its bundled bootstrap, skill sync, and host skill-link management. `maru skills sync` exits with a nonzero status and points to askill, and Office AI dispatch resolves skills through askill (#668, #670).
- Vault relationship writes use vmem with a repeated dry run before confirmation. Graph keeps existing links visible and removes the controls that wrote relations directly to note frontmatter (#669, #697).
- The built-in vault-hygiene, vault-proposal, daily-digest, and git-sync agents are retired. Overrides already stored in `~/.maru/agents.json` are preserved, and `git-sync` remains available on demand (#691, #696).
- Maru classifies workspace and home state in one `.maru` layout table. Its managed workspace `.gitignore` allows configuration and the two Markdown logs to be tracked and preserves text outside the managed block (#699, #701).
- `maru doctor` reports the storage layout. `maru doctor --prune` previews eligible cleanup, and adding `--apply` removes dead indexes, migrated legacy entries, and items over their caps. Retention removes the oldest items first, including old snapshots and trashed tasks. Versions keep up to 1,000 files and 1 GiB, trash up to 500 files and 512 MiB, and terminal runtime up to 500 session streams and 64 MiB (#699, #702).
- Rule, template, Studio state, and Inbox settings saves now replace their files atomically. New workspaces no longer create `skills.json` (#699, #703).
- Telegram settings explain the default Agent Skills Python environment and the installed `io-telegram` skill (#684).

## v1.1.33 - Export Folders (2026-11-25)

- Diagram export no longer starts the save panel at the workspace root by default. It opens at the last folder an export of that workspace was written to, otherwise at `diagrams/` when the workspace has saved diagrams, otherwise at Downloads. The folder is remembered only after the export file is written, so a canceled or failed save keeps the previous one (#659, #662, #663, #665).
- Exporting a document that was never saved no longer adds a render to the Renders history, where it showed as Document missing; the exported file is still written (#658, #661).
- Renders lists each document's renders newest first by their verified render time, then verified renders without a readable time, then unverified ones, each group by ID (#657, #660, #663, #664).

## v1.1.32 - Faster Layout (2026-11-23)

- Layout and routing of a 1,000-node diagram is faster: the p95 on hosted Chromium WebAssembly fell from 243.4 ms to 158.0 ms, and the geometry is byte-identical (#552, #641, #651).
- The Archify sidecar, its pin check and the diagram code's last Node path (the oracle the tests spawned) are removed from the source tree. The app has run diagrams on the Maru engine alone, with no sidecar in its bundle, since v1.1.27 (#573); the README now says Node is a development requirement only. Archify-era diagrams, receipts and stored renders still open. The engine's tests check it against the last Archify verdicts, which are frozen in its corpus with a digest so they cannot be edited unnoticed (#554, #643, #646, #649, #652, #653).
- On macOS and Linux, a workspace whose root is the filesystem root (/) can be scanned for a floorplan map. Read permission on / is asked for only when the scan lists / itself, and a refused read names the missing permission and how to grant it (#647, #650).
- The standalone `maru` CLI, published for macOS only (#654), keeps tables within the terminal width, including wide and emoji characters. Pending and refused actions show the pending or warning marker, usage errors name the invalid input, reports name the resolved workspace outbox path and use singular counts, and control and bidirectional formatting characters are removed from external text in human output; `--json` is unchanged (#645).

## v1.1.31 - Scanned Maps (2026-11-22)

- Diagram > File can propose a floorplan map from a read-only repository scan. The scan stays inside the workspace root: on macOS and Linux every read and listing is opened from a handle on that root without following links; on Windows, links at the root and at each read file are refused. It is bounded by files, folder depth, time and bytes, and every refusal names its cause and next step. Nothing is written until Save (#553, #617, #642).
- Floorplan documents are validated, laid out and rendered by the Maru engine, and floorplan edits pass the engine apply gate before they commit (#616, #619, #622, #634). The engine receipt envelope is checked before a candidate is admitted (#637).
- The HWP editor saves edited workspace HWPX with revision guards (#614). The host can return the engine's structured refusal report to editor clients that request it (#621; the bundled editor 1.4.0 does not request it yet) and adds form binding host commands with the formBindings v1 capability (#628). Form worker and staging failures explain their cause safely (#638).
- Document staging, template fill, memo migration and Archify candidate directories are created private (0700) on macOS and Linux (#635, #636, #639).
- Opted-in task completion requires reviewed, revision-bound artifact evidence (#630).
- The standalone `maru` CLI follows the shared CLI output standard v1: semantic colors with `--color` and `NO_COLOR`, ASCII markers under `--ascii` or a non-UTF-8 locale, help on stdout with exit 0, usage errors with exit 2, and `maru: <what>: <why>` failures. `--json` output is unchanged; human output changed (doctor findings move to stdout, several lists became tables), so scripts should use `--json` (#618, #640).
- Skills cleanup keeps ownership checks within trusted roots (#615).

## v1.1.30 - Editable Pages (2026-11-13)

- A `.hwpx` file now opens in the published hwp-editor (`@hwp-editor/core` and `@hwp-editor/react` 1.3.0) on request, while the read-only preview stays the default. Edits travel over the engine's edit-ops-v1 JSON channel, every rendered SVG page is sanitized before it is painted, and edits stay in that window: nothing is written back to the file yet. A native macOS test opens, edits and re-applies a real `.hwpx` (#563, #609).
- `maru skills env repair [--force] [--json]` rebuilds the active hashed skills env without a bundle update, using the same setup code as Settings > Skills > Bootstrap. A healthy env is refused unless `--force` is given, the legacy env layout is refused, and a failed repair restores the prior env exactly. `maru doctor` and `maru skills update --check` name the command when the env is missing or incomplete (#608, #611).
- The HWP engine is resolved as `ahwp` first, with `hwp` as the 1.x fallback (#592, #604).
- The hwped JSON edit channel keeps insert-image and seal paths inside the workspace (#590, #600), refuses `apply_form_bindings` (#601, #606), and a failed edit now reports its stage directory (#605, #607).

## v1.1.29 - Counted Tables (2026-11-13)

- The HWP editor bridge now sends the engine's own table count (`bodyTables`, from `hwp info --json --body-stats`) with each read, so the editor's table guard refuses index-addressed table edits when a table inside a note, header, footer or hidden comment would shift the indices. The extra call needs hwp-cli 0.19.2 or newer and never fails the read (#591).

## v1.1.28 - Single Links (2026-11-12)

- Skills sync no longer links a tool directory through a root that is Maru's skills folder itself. A target whose root resolves to it, such as `~/.qwen/skills` pointing at `~/.maru/skills`, is reported in the sync plan and left alone, so its entries stay the canonical ones, and a link write that would point at its own source is refused before it happens (#587).

## v1.1.27 - Measured Lines (2026-11-12)

- Diagram has its own layout engine. It validates, lays out and routes all five semantic types (architecture, workflow, sequence, data flow, lifecycle), and the canvas draws the engine's geometry: node boxes, routes, label breaks and diagnostics anchored at the element they describe (#548, #556, #557, #558, #559, #577, #578, #580).
- Korean and English node labels wrap and shrink to fit before a layout is refused, and SVG export draws text from pinned glyph outlines, so it looks the same on machines without the fonts (#571, #572, #574).
- Verified SVG and PNG export, native PNG export with engine receipts, and an offline interactive HTML viewer. Renders are kept in the workspace and open in Diagram (#539, #542, #562, #565, #566, #573).
- Semantic structure editing with cascades, range containers, and Floorplan as a new diagram type (#530, #531, #540).
- Canvas fixes: diagnostic badges stay on the page; hidden and layer-hidden members are no longer snap targets or marquee hits, and select all, find, replace and fit view skip them; header subtitles stay clear of lane and stage captions; endpoint masks are scoped to their routes (#567, #569, #581, #583).
- Faster layout and routing on large diagrams (#576, #584).
- Retired the read-only Architecture gallery. Existing Architecture mode preferences open Diagram, where blueprint JSON files can be imported; copied gallery documents and repository architecture documentation remain available (#533).
- Tasks can opt in to execution ownership with conditional release, and document and Today writers take the task claim lock (#538, #564).
- Agent runs and background skill dispatch record usage receipts and mark costs that have no price (#529, #568).
- The HWP editor bridge adds version-gated JSON edits and layout metadata for an upcoming editor release (#570).

## v1.1.26 - Clear Frames (2026-11-05)

- The Kakao relay console now opens in your system browser instead of inside the Maru window, and the Maru window no longer hosts any remote frame. If the browser cannot be launched, Communications shows the cause and how to open the console manually. Updating is recommended (#505, #508).

## v1.1.25 - Bound Channels (2026-11-05)

- Security hardening: application commands also require the requesting window to be on Maru's own address, Sites pages cannot navigate to Tauri-internal hosts, and large streamed replies such as terminal output go only to the Maru window that asked for them. Updating is recommended (#492, #496, #499, #500).
- Sites shows the right loading state for pages that started or finished loading while you were in another mode (#490, #498).
- Maru now builds on Tauri 2.12.5, which includes the fixes for the published Tauri advisories GHSA-w28w-mhc8-qvjv and GHSA-7gmj-67g7-phm9 (CVE-2026-42184). Building from source needs Rust 1.90 or newer (#503, #504).

## v1.1.24 - Closed Doors (2026-11-05)

- Security: application commands now answer only Maru's own windows (the main window and the skill editor). Pages opened in Sites, including the local Agent Console, can no longer reach them; plugin permissions are unchanged. Updating is recommended (#491).
- Sites keeps an Agent Console start that finishes while you are in another mode, and the loading indicator follows the page's real load progress (#483, #489).
- Skill fingerprints and snapshots skip runtime junk even when it is a symbolic link, such as a linked `.venv` or `node_modules` (#485, #488).

## v1.1.23 - Staged Generations (2026-11-05)

- Skill bundle updates are staged: each update publishes a verified side-by-side generation and switches skill links atomically, the previous generation stays for `maru skills rollback [--json]`, and a running bundled skill session keeps the generation it started with (#466, #470).
- Skill environments are built per environment hash before activation, so a failed setup leaves the active environment byte-identical; a missing activated environment is rebuilt instead of silently falling back to the legacy one (#466, #469, #471, #477).
- Bundle updates refuse a registry written by a newer Maru, name each unmet tool floor (`vmem >=X.Y.Z`) before download, and read knowledge grants from installed tool manifests (#466, #467).
- Bundle recovery, retained-generation reuse and same-hash environment repair are guarded against interrupted journals, reused ids and live sessions, and cleanup failures name the path and the next step (#473, #478, #479, #480).
- Cleanup advice for a removed skill is platform-safe: Unix gets a quoted `rm --` for the verified links only, Windows gets link-only wording with no removal command, so a target directory is never at risk. A failed environment restore keeps the conflicting env and its backup for recovery while still removing the unapplied bundle artifacts (#481, #484).
- Sites can start the installed Agent Console and open its single-use local URL; launcher tabs never copy or bookmark that URL, and a console started while Sites is hidden appears when you return (#462, #474, #476, #482).
- Settings > Family tools shows the installed ahub, amem, vmem and acon versions with read-only checks and the exact install, update or rollback command to run in a terminal (#463, #475).

## v1.1.22 - Settled Grants (2026-10-30)

- Agent tasks get vault access through the vmem server: knowledge grants move from the retired Obsidian MCP server (`obsidian`, mcpvault) to `vmem` with a frozen tool list (move and delete stay out of unattended tasks), and a task still carrying an old `obsidian` grant is refused by name instead of being remapped (#461, #464).
- Agent tasks get memory access through amem: knowledge grants move from claude-mem to `amem`, and old claude-mem grants are refused by name (#458, #460).

## v1.1.21 - Even Footing (2026-10-09)

- Rename or trash a workspace folder on Windows while another write waits on a file inside it: a waiting transaction no longer holds a directory handle that made Windows deny the rename. NTFS/ReFS parents are pinned by file identity; other volumes keep the open handle (#455).
- Apply web task actions on Windows: receipts were always reported stale because Git could not read the note path (#453, #455).
- Replace and remove skill install links on Windows, and recognize Maru-owned links whose stored target Windows reads back in a different form (#452, #455).
- Run scheduled and manual jobs on Windows with native process identity, stop AI missions whose console CLI ignores a graceful close, and resolve CLIs the way Windows actually launches them (an npm shell shim no longer wins over its `.cmd`) (#455).
- Fix Windows path handling in the ops catalog scan and watcher, Evidence Binder rekeys on document move, inbox and document relative paths, scratchpad containment and atomic writes over a directory (#455).
- Show Ctrl/Alt shortcut hints on Windows; macOS keeps ⌘/Option (#448).
- `make verify` passes end to end on Windows (Git Bash tools on `PATH`); see README §Verification and CI (#449, #454).

## v1.1.20 - Linked Canvas (2026-10-09)

- Review every file before deleting a document from the Explorer menu or an editor tab: the source plus, on request, the derived files (export bundle, version snapshots, Studio outputs) and Maru metadata (Evidence Binder, Studio, KG cache) that record a link to it; reviewed items move to the system Trash, a changed plan deletes nothing, and managed vaults and promoted-draft targets are refused. Deletes no longer go to `.maru/trash/documents` (existing items there are left in place); Files mode keeps its own trash flow (#441).
- Generate, validate, preview and apply sequence, dataflow and lifecycle diagrams alongside architecture and workflow, with lanes, stages and boundaries drawn as containers and stable relation ids (#444).
- Keep semantic diagrams canonical while editing: canvas text writes through to the spec, the inspector reorders sequence messages and sets lifecycle types, dataflow classifications, lanes and stages as one undo step, and deleting members asks to detach first (#444).
- Regenerate a semantic dataset in place from a member selection, keeping one dataset, imported extension fields and freeform annotation edges; ids owned by another dataset block instead of being overwritten (#444).
- Direct Mermaid import accepts flowcharts only: other diagram headers import nothing instead of best-effort nodes, and sequence and state diagrams point to generation; warn when a Mermaid export drops semantics, and project imported archify-json specs onto the canvas instead of an empty one (#444).
- Ribbon Delete now also asks before detaching pattern-view members, like keyboard Delete (#444).
- Compatibility: documents stay at schema v9. Opened in 1.1.17-1.1.19, a document created or regenerated here shows containers as plain sections and does not write canvas text through; a document holding a sequence, dataflow or lifecycle dataset refuses scoped apply there (#444).

This release delivers the P2 slice scoped in #444. Workflow groups and phases, sequence segments and activations, boundary membership editing and semantic add/remove stay deferred; verified HTML/static publication (P3) and exploration (P4) remain open in #433.

## v1.1.19 - Steady Workspace (2026-10-07)

- Preserve the latest application mode and terminal layout choices when settings load or save acknowledgements arrive late (#388).
- Isolate native test workspaces and browser profiles, bind terminal assertions to the visible owned session, and propagate setup failures through the test runner (#388).
- Verify native menu actions, terminal text and paint, and split restoration with five consecutive runs on the same reviewed commit (#388).

## v1.1.18 - Bound Intent (2026-10-05)

- Bind one-time proposal approvals to the exact workspace, provider, operations, file bytes and policy; record private audit receipts and reject stale or replayed grants (#426).
- Retain durable, bounded job run receipts across app and CLI restarts, including process ownership, termination and launcher recovery evidence (#427).
- Route Cmd+R to Reload Workspace through the native menu and preserve the current application window (#438).

## v1.1.17 - Structured Canvas (2026-10-05)

- Add pinned Archify 3.0.0 interchange and architecture/workflow generation with strict validation, preview, scoped apply, stale-result rejection and one-step undo.
- Copy validated Architecture gallery specs into new Diagram documents without modifying source submodules or overwriting existing files.
- Preserve legacy v7/v8 documents through schema v9 migration and guarded backups; conditional saves compare the exact loaded file bytes.
- Bundle the pinned engine in desktop artifacts, resolve installed Node through the existing runtime paths, and preserve dirty documents when cancelling new-generation replacement.
- Validate imports against pinned schemas, enforce UTF-8 payload budgets and portable output paths, and choose semantic export types correctly.

This release delivers the architecture/workflow MVP for #433. Sequence/dataflow/lifecycle editing, verified HTML publication and exploration remain open in P2-P4.

## v1.1.16 - 2026-10-04 - Recovered Rhythm

- **Calendar jobs can recover missed daily fires (#420).** An opt-in
  `missedFire` schedule uses a lightweight interval guard and durable run
  state, preserving the calendar cadence and retrying unsuccessful runs.
- **Six-agent skill sync reports effective profiles and link sources
  (#396, #422).** Mixed sticky roots fail with an explicit retarget remedy;
  selected sync keeps unrelated installs intact.
- **The Kakao relay operator console is available in Comms (#419, #421).**
  It follows the app theme and supports local-network relay connections.
- **Source builds now require Rust 1.89 or newer.** The application and CLI
  declare the same MSRV, while the verification toolchain remains pinned.
- **The offline skill bootstrap includes the corrected summary-schema
  example (#417, skills#73).** The snapshot was refreshed from the signed
  OTA channel.

## v1.1.15 - 2026-10-01 - Clear Path

- **Skills bundle updates no longer fail with `uv: command not found` when
  Maru is opened from Finder or the Dock (#414, #415).** The skills
  environment setup now gets the same augmented PATH as Maru's other tool
  calls, so it finds uv, Homebrew and pnpm in `~/.local/bin` or
  `/opt/homebrew/bin`. The bundled setup script reuses an existing uv
  instead of reinstalling it, no longer edits shell profiles, and runs the
  Homebrew step without auto-update or upgrades, warning instead of failing.
- **The native responsiveness e2e waits for the app to boot (#413).** It
  polls for the harness bridge before sampling, like the other native specs,
  instead of failing about 300 ms after launch on a slow start.

## v1.1.14 - 2026-09-30 - Blueprint Gallery

- **An Architecture mode (설계도) gathers archify blueprints (#410, #411).**
  Every `<slug>-rendered.html` viewer that a dev/ or sites/ submodule keeps
  in `docs/architecture/`, `docs/` or `architecture/` is listed by repo group
  with its spec title (or slug) and search, read straight from the working
  tree. The selected viewer runs in a sandboxed iframe over a single-file
  asset grant, follows the app theme live, and offers reveal in Files and
  opening the file outside the app. Stray clones, symlinks leaving a
  submodule, and plain-folder workspaces list nothing.
- **Remote links no longer replace app content in the main webview (#411).**
  A navigation to a remote http(s) page inside the main webview, such as a
  viewer or preview link, is cancelled and handed to the system browser,
  at most one per second. On Windows, viewer links stay inert; Sites
  browsing is unchanged.
- **Skill federation reaches six agents (#401).** Claude, Codex, Kimi, Qwen,
  Grok and OpenCode can each receive an explicit skill selection through
  `maru skills sync --check|--apply --tools <csv> --skills <csv>`,
  discoverable with `maru skills capabilities --json`; native, plugin and
  system skills keep their own installers.
- **Adaptive agent runtime policy (#404, #405).** An opt-in policy picks the
  runtime, model, effort and permissions per task before provider argv is
  built, native Claude/Codex flags derive from typed policy, and exact
  memory/vault no-confirmation grants carry across chat, structured and
  background runs. Manual selections and legacy schedules are unchanged.

## v1.1.13 - 2026-09-27 - Guarded State

- **A failed Today brain-dump autosave is reported immediately, not silently
  kept pending (#381, #393).** The text is written to a recovery copy in its
  own workspace with the usual notice, so typing after a workspace switch can
  no longer replace it; when the recovery copy itself cannot be written, the
  value stays pending and the quit flush reports the failure instead of
  clean.
- **An app mode picked during boot stays picked (#387, #394).** A selection
  made in the first second after launch is queued and persisted once settings
  become writable, and boot, settings hydration, and the save-echo listener no
  longer revert it to the stored mode.
- **Preview links open in the system browser (#382, #395).** Clicking a link
  inside the HWPX or Markdown preview no longer navigates Maru's own webview:
  http(s) links open externally and other schemes are ignored. The Files
  trash confirmation also names one selected file correctly and counts "and N
  others" as N minus one (#389).
- **Studio's HWPX fill keeps template text for blank fields (#380, #397).**
  Only fields with an entered value are sent, so label cells and inline
  `라벨: 값` text survive; an explicit per-field clear sends an empty value
  on purpose, and the clear marks persist with the document's Studio state.
- **Browser dialogs are gone (#377, #384).** `window.confirm`/`prompt` paths
  now use native and in-app dialogs, so the confirmations above actually
  appear in the shipped app, and the file watcher ignores recovery copies
  under `.maru/recovery/` (#390).
- **HWPX checks, preview, forms, and fill run on the released `hwp` (#364,
  #379).** kordoc_lite is retired; Maru now requires `hwp` 1.3.0 or newer
  (#399), and v1.3.1 fixes the inline-label fields that always reported
  unmatched (hwp-cli#385).
- **Skill editor saving works (#370, #371, #376).** Cmd+S and Save As apply
  to the skill editor, and its confirm queue handles one dialog at a time.
  Terminal tab close also ends SIGHUP-catching children without job control
  (#372, #375), and switch-time brain-dump edits keep their recovery copy
  tidy (#378).

## v1.1.12 - 2026-09-27 - Durable Sessions

- **Closing a terminal tab or quitting ends what it should, and only that
  (#353, #361).** A tab close runs SIGHUP, then SIGTERM after 2 s, then
  SIGKILL after 4 s: SIGHUP reaches the tab's process group and the pty's
  foreground job, SIGTERM and SIGKILL reach the shell or agent itself and the
  foreground job. A shell that traps SIGHUP, and a foreground job such as
  `trap '' HUP; sleep 600`, no longer outlive the tab, while `disown`ed jobs
  and `nohup`'d processes started from an agent tab keep running. Quitting
  sweeps every terminal within the 3 s quit window.
- **Edits are saved, not dropped, on unmount and quit (#353, #361).**
  Scratchpad, meeting sources, Studio, graph layout, and the Today brain dump
  save a pending edit when their view closes or the app quits, and all but the
  brain dump also when the workspace switches (#369 tracks the brain dump).
  Quit waits up to 3 s for those saves and shows "saving" after 300 ms.
- **A save that fails on close or quit leaves a recovery copy and says so
  (#353, #361).** The unsaved content is written under `.maru/recovery/`, a
  notification names the file and the reason with "Open recovery copy", and a
  failed or timed-out quit keeps Maru open with Retry, Quit anyway, and
  Cancel.
- **Cmd+Q and the close button share one guard, including the skill editor
  (#353, #361).** Cmd+Q is now Maru's own menu item: it asks an open skill
  editor about unsaved changes with one native dialog at a time, then applies
  main's own guard, and quits from either window. The quit dialogs now show
  above Settings, and the main window's close button now actually closes it in
  shipped builds (a missing window permission had blocked it).
- **The Scratchpad folder tree no longer covers the memo list (#365).** With a
  terminal docked on the right, the tree, list, and editor stay side by side
  instead of the tree opening as a drawer over the list.
- **HWPX export, fields, fill, and PDF run on the released `hwp` (#359, #360,
  #362, #363).** HWPX export and legacy `hwpx_skill` templates route to native
  `hwp`, and workspace `.hwpx` field scans, fills, and PDF conversion use the
  same released binary. Without it, export and fill fail closed with a named
  reason, field scans fall back to the built-in scanner with a warning, and PDF
  conversion falls back to pandoc.
- **The context hint writes `AGENTS.md` only (#355, #356).** Writing the hint
  no longer creates `CLAUDE.md`, and removing it deletes a `CLAUDE.md` it left
  empty. The bundled skills environment's instruction file is `AGENTS.md` too
  (#354).
- **The bundled skills snapshot is refreshed (#357, #358).** Fresh and offline
  installs get the current skills bundle: `yunmun`, `linkedin-manager`, and
  `ship` are added, and the retired `hwpx` skill is removed in favor of the
  released `hwp` (see the HWPX entry above). The bundle now carries 39 skills.

## v1.1.11 - 2026-09-25 - Lighter Start

- **Startup warms only the modes that need it (#340, #341).** The idle-time
  preload now warms just Today, Tasks, Meetings, Drafts, Gap, and Agents, the
  modes whose styles moved out of the startup stylesheet in v1.1.10. Studio,
  Graph, Diagram, and the other modes load when first opened, so a session
  that never uses them no longer evaluates Studio's rich-text editor (about
  1.3 MB) or the Graph renderer (about 335 KB) at launch. Every mode still
  opens fully styled.

## v1.1.10 - 2026-09-25 - Tighter Bundle

- **v1.1.10 ships the v1.1.9 changes (#338).** The v1.1.9 release was tagged
  but published no installers: its Windows build stopped at the mode CSS
  ownership guard, which compared Windows-style paths against `/`-separated
  ones. The guard now compares POSIX paths, so the stricter CSP and the
  per-mode lazy stylesheets below reach every platform in this release.

## v1.1.9 - 2026-09-25 - Tighter Bundle

- **The shipped CSP no longer lets scripts load from `blob:` URLs (#334,
  #335).** `script-src` is now `'self'` only, so content injected into the
  webview cannot mint executable script URLs; `worker-src` keeps `blob:` for
  the graph layout worker. The build fails if a Tauri config, the bundle, or
  the compiled binary would bring `script-src blob:` back.
- **Each mode's styles load with that mode (#334, #335).** Today, Tasks,
  Calendar, Meetings, Drafts, Gap, and Agents CSS moved out of the startup
  stylesheet into their lazy chunks, cutting the initial CSS to about 45 KiB
  gzip against the 70 KiB budget. Mode chunks are warmed one at a time in idle
  time after launch, and shared chrome such as task dialogs stays in the
  startup stylesheet so it is styled before any mode loads.

## v1.1.8 - 2026-09-25 - Reference Walk

- **The KG reference walk highlights the citing paragraph as each leg plays
  (#314, #328).** The full citing paragraph is highlighted in both the source
  document and the preview while a walk leg is active, and the highlight holds
  through prev, next, and pause so the citation never flickers mid-walk.
  Reduced-motion preferences are respected, so the walk plays without
  animation for users who ask for it.
- **Managed vault writes can no longer bypass the schema gate (#323, #328).**
  The gate now normalizes absolute, case-variant, and dot-segment paths
  before matching, so disguised writes to managed roots are rejected. The
  file queue (managed roots are read-only in Files), drafts promote, memo
  save, protected agent writes, and studio body apply all route through it.
- **Scheduled job PATHs expand every tilde segment (#295).** Environment
  values on scheduled jobs now expand `~` in every `:`-separated segment, not
  just the first, so PATH entries appended after the first resolve to real
  home-relative directories.
- **The vault graph builder reports what it actually did (#326).**
  `build-graph.py` names the partitioner it used along with any fallback
  reason, prints the true cross-community edge count with the display cap
  labeled, and caps god-node domination of surprising connections at 2 per
  node by default (`--surprise-cap 0` restores the old behavior).
- **Test suites no longer flake under parallel runs (#328, #329).** The
  web_actions and approval tests were isolated from environment and
  async-observation races, so CI runs are stable under parallelism.

## v1.1.7 - 2026-09-13 - External Notes

- **External meeting note intake is generic and instant (#321).** Plaud-specific
  branding is gone from the review workbench, and both New note buttons create
  a blank note immediately instead of stalling on the current view or a failed
  draft flush. Paste and file import remain for the zero-session state.
- **Review sessions can be deleted.** Each in-review row carries a confirmed
  delete affordance backed by a new `delete_meeting_source_session` command
  that removes the session directory behind the shared workspace write gate.
- **Confirmation requires real content.** Blank drafts stay saveable, but
  confirming a review with no source text now fails in both the Rust and
  browser-fallback paths, so meeting generation never runs on an empty note.
- **Draft saving is explicit.** Save draft stays clickable on a clean draft
  and confirms with a visible Saved state; the 700 ms autosave is unchanged.

## v1.1.6 - 2026-09-13 - Reviewed Sources

- **Plaud and external meeting notes are reviewed before generation (#319).**
  Originals and corrections remain side by side, with aligned changes,
  synchronized editor scrolling, paged comparisons, and immutable versions.
- **Participant context and corrections are traceable.** Confirm identities
  and meeting roles, retain explicit uncertainties, record revision reasons,
  and reuse only explicitly approved correction examples.
- **AI corrections are suggestions only.** A dedicated source-review agent
  proposes evidence-backed changes; Rust rejects stale edits and pins final
  note generation and application to the confirmed source version.
- **Meeting intake preserves files and instructions.** User-selected UTF-8
  TXT/Markdown files can come from outside the workspace. All sources are
  validated before one session is created, including file-only prompt context.
- **The matching correction skill ships through the signed OTA channel**, with
  Maru 1.1.6 as the minimum compatible app version.

## v1.1.5 - 2026-09-08 - Scheduled Control

- **Settings > Jobs now manages the machine's own scheduled work (#315).** A
  new System agents section lists user LaunchAgents with loaded/enabled/
  last-exit state, enable/disable and run-now controls behind a dedicated
  label guard, plus crontab listing with per-entry removal verified against
  the confirmed entry text. Maru-managed `com.maru.job.*` jobs stay in the
  existing section.
- **Workspace sync works with dot CLI v2.70.** The status parser accepted
  only schema 1 and failed closed with `dot_status_schema_unsupported`;
  schemas 1-2 are now accepted for both mirror status and the nested peer
  profile, and newer schemas report the observed version.
- **Documents list entries can be trashed individually.** The context menu
  gains Move to Trash, wired to the recoverable `.maru/trash/documents`
  flow with delete-permission gating and open-tab cleanup.
- **Carried-over tasks show their real titles again.** Prepare > Review
  yesterday rendered every row as "Untitled task" because rollover
  snapshots seed titles from the plan outcome, which is null for
  deterministic plans; the screen now resolves titles from the live task
  scan and no longer stamps empty outcomes into the plan.

## v1.1.4 - 2026-09-06 - Off the Main Thread

- **All 365 production commands now run off the UI/shared async worker thread
  (#311).** 356 commands are ISOLATED behind awaited `spawn_blocking` workers
  and 9 stay UI-bound as native-window commands, with zero unowned rows. Wire
  names, permission checks, and synchronous Rust callers are preserved, and a
  `make verify` gate rejects regressions.
- **Every filesystem mutation now passes shared hierarchical path-transaction
  admission before taking domain locks.** `PathTransactionRequest/Lease`
  ordering, alias-ancestor parent pinning, and error/unwind paths that release
  admission before retry are enforced across all domains.
- **The skills registry lock no longer spans the network round-trip.** A skill
  source removed mid-sync is never resurrected, with regression tests at all
  three sync edges.
- **Native responsiveness is proven by a load test, not by absence of
  freezes.** The harness saturates the real WKWebView bridge: the negative
  control violates the bound (p95 4789ms) while isolated runs keep the loaded
  p95 at 2ms with max stall under 9ms.
- **Frontend processing flows publish exactly one classified terminal
  notice**, and provider reconciliation markers disable ordinary retry without
  verified IDs.

## v1.1.3 - 2026-08-31 - Semantic Titles

- **Documents now use YAML frontmatter titles when no usable H1 exists
  (#307).** Markdown and HTML H1 values remain authoritative, followed by a
  trimmed non-empty string `title`, then the filename stem. Vault scans and
  opened documents share the same resolver, including markup-only H1 fallback.
- **Workspace title caches now rebuild as schema v4.** Older v2/v3 indexes are
  ignored so unchanged documents receive fresh semantic titles, and the KG
  cache documentation now points at the active v4 identity source.

## v1.1.2 - 2026-08-30 - Truthful Retry

- **Made Today Sync Retry single-flight and truthful (#305).** A repaired,
  blocked web-action row now sends one exact requeue request, one drain, and
  reloads the authoritative outbox state. Rapid repeat clicks cannot create a
  second provider attempt, and rejected IPC calls now remain visible instead
  of looking like a successful no-op.

## v1.1.1 - 2026-08-30 - Guarded Link Repair

- **Repaired one safely-scoped web-task recovery path (#303).** Today can now
  repair an invalid task-list link for one exact `authBlocked` web upsert,
  with receipt, note, provider-ID, and optimistic-revision guards. The repair
  is local-only; the existing Retry control remains the only Google actuator.

## v1.1.0 - 2026-08-30 - Aligned Numbering

- **Release versions now follow the planning milestone.** Milestone `vN.M` owns
  the release major and minor and releases own the patch, so the open milestone
  v1.1 ships as 1.1.x. This is why the version jumps from 0.6.1 to 1.1.0 rather
  than to 0.6.2. Milestone v1.1 already shipped v0.6.0 and v0.6.1 before the
  alignment; those keep their numbers. The rule is documented in README's
  Release Process section.
- **The `v1.0` milestone tag was deleted.** Milestone tags and release tags
  shared the `v*` namespace, and `v1.0` sorted above every real release under
  version sort. Anyone with an existing clone can drop the stale tag with
  `git fetch --prune --prune-tags origin`. The v1.0 milestone archive is
  unaffected and remains under `.planning/milestones/`.
- **Fixed the Homebrew tap audit, which had failed on four consecutive
  releases (#298).** Both the cask and the CLI formula now pin
  `livecheck strategy :github_latest`, so the tap reads the latest GitHub
  release instead of scanning git tags. The formula also drops its explicit
  `version`, which recent Homebrew rejects as redundant with the version
  scanned from the URL.

## v0.6.1 - 2026-08-30 - Submodule Scope

- **The Documents pane can now scope itself by git submodule (#297).** A
  Submodules section in the sidebar lists every submodule with its document
  count and toggles which ones feed the list, tree, counts, type chips, and
  the command palette; the scope persists per workspace. A tri-state header
  checkbox covers check-all, root-only, and partial selection, and the
  prefix matching normalizes Windows path separators.
- Wikilinks into a hidden submodule still resolve, because only the index is
  scoped while the raw entries stay intact.

## v0.6.0 - 2026-08-30 - Native Proof

- **A native end-to-end runner now proves the real app instead of a mock
  (#293, #294, #296).** A build-gated WebDriverIO runner launches the actual
  Tauri app on macOS, with dual PTY assertions against a real shell, living
  specs for the IME and menu-command surfaces, and a terminal text-mirror
  bridge for reading rendered output.
- **Native e2e code is structurally kept out of production bundles (#296).**
  An artifact-level ship-isolation guard scans the built frontend, and the
  e2e-native tree is registered in the `tsc -b` and ESLint gates.
- **The runner is gated in CI without running the suite per PR (#294, #296).**
  A hosted-macOS spike settled the ci-viable verdict with a full-suite run,
  and a blocking compile check keeps the native-e2e feature building on every
  full CI run.

## v0.5.0 - 2026-08-28 - A Stronger Foundation

- **The v1.0 Structural Debt Paydown milestone is complete.** Five phases and
  32 plans established trustworthy verification, shared scanner and path
  invariants, typed IPC errors, store-backed editor surfaces, and an 18-mode
  lazy application shell. All 24 milestone requirements passed verification;
  the GSD milestone archive remains tagged separately as `v1.0`.
- **Conflict codes now survive every command boundary (#283).**
  `today_apply_plan_result`, `task_calendar_set_sync`, and
  `update_frontmatter_field` return structured `IpcError` values instead of
  flattening reserved codes into strings. A recursive source guard covers every
  Rust module, a red probe proves that a new unregistered caller is caught, and
  the frontend normalizer preserves both typed conflicts and legacy messages.

## v0.4.64 - 2026-08-28 - A Lighter Shell, Native Templates

- **The application shell is decomposed without changing visible behavior
  (#282).** Outline, Editor, Documents, and Terminal now read keyed module-store
  state through small facades, while all 18 app modes load through typed lazy
  registry adapters. `MainApp` is held to 15 state hooks and 24 effects, pane
  updates no longer fan out into unrelated surfaces, and a production drill
  proves a new mode or pane-local state can be added without editing `App.tsx`.
- **Studio can publish Hub templates through the native HWP skill (#284,
  #285).** Six released Korean aliases now route through `hwp new --template`,
  bounded scan/fill/validate, and atomic HWPX publication. Native replacement
  totals and warnings reach Studio, while malformed, inconsistent, unmatched,
  or failed validation reports stop before publication.
- **Native HWP execution now enforces the supported binary floor consistently
  (#286, #288).** Studio requires hwp 0.12.1 or newer for native templates, and
  an explicit `MARU_HWP_BIN` override can no longer bypass that policy.
- **macOS cross-target release builds use the repository-pinned Rust toolchain
  (#281).** Intel and Apple Silicon targets are installed into the same pinned
  toolchain Cargo resolves, preventing a tag from entering the release pipeline
  with no buildable macOS matrix.

## v0.4.63 - 2026-08-24 - Evidence Binder, Fixed and Fast

- **Evidence Binder mutations reach the backend again (#279).** Linking,
  unlinking, editing targets, notes, local-verified, and include-in-submission
  were all rejected at the IPC bridge: the mutation payload is camelCase, but
  the Rust enum only renamed its variants and still expected snake_case fields,
  so every change failed before it did anything. Every mutation shape now has a
  regression test pinning the wire contract.
- **Opening a document with evidence candidates no longer freezes the app
  (#279).** Candidate discovery deep-inspected every match on the UI thread,
  opening Office archives and scanning HWPX members before applying any limit.
  On a 64,744-file workspace that pinned the main thread above 98% CPU for over
  40 seconds. Discovery now stays metadata-only until it has selected the newest
  bounded set, runs that set off the UI thread in parallel, skips a redundant
  HWPX pass after a failed validation, and caches inspections by path, size, and
  mtime. The same load finishes in about 4 seconds and the window stays
  responsive.
- **HWP/HWPX documents can be read, rendered, edited, and validated through the
  hwp-editor engine (#277).** Six commands bridge to the `hwp` binary
  (hwp-cli 0.8.7 or newer) behind the editor's engine contract. This is a
  backend capability only; no Maru surface uses it yet.

## v0.4.62 - 2026-08-22 - One Document, Three Views

- **Scratchpad now navigates folders, files, and content side by side (#273).**
  Its main workbench adds a resizable virtual folder tree ahead of the file
  list and editor. Markdown memos switch between Rich, Source, and Preview,
  while autosave, recovery drafts, revision conflicts, and temporary-file
  cleanup retain their existing safety behavior.
- **Files edits documents without leaving the workspace (#273).** Markdown and
  HTML files use the same Rich/Visual, Source, and Preview surfaces as Docs,
  share in-memory drafts across both workspaces, and save explicitly with
  conflict recovery and read-only enforcement. Binary previews are unchanged.

## v0.4.61 - 2026-08-21 - Scratchpad Gets Room to Work

- **Scratchpad is now a full workspace (#271).** The memo and temporary-result
  editor has moved from the narrow Docs utility pane into its own left-rail
  mode. A resizable navigator now sits beside the full-size editor, with a
  stacked compact layout for narrow windows. Autosave, recovery, revision
  conflicts, migration, and temporary-file cleanup keep their existing safety
  behavior, while legacy right-pane settings migrate back to Workspace.

## v0.4.60 - 2026-08-20 - No More Half-Empty Rows

- **Every dashboard card has a row-mate (#269).** The two-column grid ordered
  its cards today, projects, attention, inbox, recents, and the projects card
  spans both columns. That band stranded Today alone in the row above it and
  Recent documents alone in the row below, two half-empty rows of dead space.
  Recents now rides beside Today: "now" on top, the portfolio band as a
  divider, the two queue cards below. An e2e geometry test pins the pairing.

## v0.4.59 - 2026-08-20 - A Dashboard That Scrolls

- **The dashboard scrolls again (#267).** The workbench layout pins every pane
  to `overflow: hidden` because the other panes scroll an inner container, and
  that pin out-specified the dashboard pane's own `overflow-y: auto`. The
  dashboard is the only pane whose root element is the scroller, so a
  dashboard taller than the window was clipped with no way to reach the lower
  cards. An override that matches the pin's specificity restores the scroll,
  and an e2e regression test drives the pane in a short viewport so the pin
  cannot silently win again.

## v0.4.58 - 2026-08-20 - Preview Highlights That Stay Put

- **Search and reference highlights no longer vanish from the preview (#263).**
  React reassigns `dangerouslySetInnerHTML` whenever the prop value is not
  identity-equal, and the preview passed a fresh object literal on every render,
  so the container was rewritten every time and the marks applied to it were
  discarded. Toggling the outline, resizing a pane or switching language with a
  search open was enough: the highlights disappeared for good while the find bar
  went on counting matches. The markup object is memoized on the HTML string, so
  identical HTML now writes nothing.
- **The marks are part of the rendered preview (#263).** Reference marks, find
  marks and the unresolved-wikilink styling used to be three effects mutating a
  container React owns. They are folded into the HTML React renders, so a
  re-render restores them along with everything else. This retires the repair
  passes added in v0.4.57 and removes the mark churn that made reference marks
  hard to click while a document was being edited. A note that opens with a raw
  `<style>` block keeps it.

## v0.4.57 - 2026-08-20 - Project Portfolio and Find in Document

- **The dashboard names your projects (#256).** The registry carries 60+
  projects and nothing on the pane mentioned a single one. A new portfolio card
  lists the ones asking for a human: overdue work, or open work on a project
  nothing has touched in two weeks. Sub-projects fold into their parent on the
  card and split apart in the drilldown, where category chips filter the full
  set. A footer counts open tasks that belong to no registered project, so the
  per-project numbers are not read as the whole workload. Task matching reuses
  the resolver Tasks mode uses, so the two screens cannot disagree. A new
  `scan_project_activity` command supplies the last meeting day and the newest
  file activity per project.
- **Three widgets show what they were already loading (#256).** Today reports
  carryover as a count, plus free and busy minutes, an over-capacity flag,
  unconfirmed content, and stale sources. Inbox splits the pending queue into
  automated and hand-staged. The agents tile breaks out status tiers, which had
  been hiding failures behind an otherwise quiet "Running N".
- **Catalog scans honour `force_refresh` (#256).** The parameter was bound and
  ignored, so every call re-walked `projects/`, `admin/`, `meetings/`, `tasks/`
  and `inbox/` and rewrote a cache only queries ever read. A cache under five
  minutes old now serves passive reads; the notify watcher and the dashboard
  Refresh button force a rescan.
- **Find in document on Cmd+F (#257).** Cmd+F searches the document body in
  both source and preview, and Cmd+A is scoped to the body rather than the
  whole window.
- **Preview search highlights survive a reference rewrap (#260).** The
  knowledge-graph highlight pass unwraps and re-wraps its ranges whenever it
  re-runs, which destroyed any search highlights sharing the preview. Reference
  maps load asynchronously, so they routinely arrived after a search was already
  active: the highlights vanished for good while the find bar kept counting
  matches. Both passes now share the dependencies that trigger a rewrap. A
  related case where the highlights are cleared right after being re-applied is
  open as #261.
- **Inbox pending can be filtered by intake mode (#254).** Items carry whether
  they arrived automatically or were staged by hand, and the pending list
  filters and counts on it. The dashboard uses the same split.
- **Web-action imports fill the configured top lane (#253).** Reconciling a
  web-rewritten `## Top` section used to truncate at three regardless of
  `tasks.today.topLaneSize`, without saying so. It now fills to the configured
  size and reports what it dropped.
- **Codex skill installs stay on their recorded root (#255).** An install
  pinned to one root could be silently retargeted; it now refuses instead.

## v0.4.56 - 2026-08-18 - Configurable Dashboard Rows and Top Lane

- **Dashboard list length is a setting (#249).** Each list used to stop at a
  hardcoded limit, and the three disagreed: inbox 5, recent documents 5,
  agenda 4. They now share `ui.dashboardListRows`, default 10, adjustable
  between 3 and 50 under Settings > Appearance. The recent-documents source
  and its stored history were raised to match, so the card can actually reach
  the configured count.
- **The Today top lane is a setting (#249).** The lane held exactly three
  items, enforced by the planner, by promotion in Prepare and Execute, and by
  yesterday-routing. It is now `tasks.today.topLaneSize`, default 3,
  adjustable between 1 and 10 under Settings > Tasks, and applies to all of
  those paths plus the dashboard. Labels that named a fixed quantity read
  neutrally now, and the capacity warning states the configured number.
  Web-action imports still fill to three (#250).

## v0.4.55 - 2026-08-18 - Readable Inbox, Fewer Dashboard Cards

- **Dashboard lists no longer paint outside their cards (#247).** The widget
  lists sized their grid track to the label, so an inbox slug with no break
  opportunity ran straight through the card border and past the pane. The
  effect was WebKit-only, because the Korean `word-break: keep-all` rule is
  stricter about break opportunities there than in Chromium.
- **The inbox shows mail subjects instead of item slugs (#247).** A pending
  item's title came from its manifest `id`, which is the directory name; it
  now comes from the manifest's recorded original name and falls back to the
  id. `received_at` likewise comes from the manifest rather than the file
  mtime, so the "latest" list is ordered by when items arrived rather than by
  when their manifests were last written.
- **The dashboard overview regroups into a status strip and four cards
  (#247).** Agents, drafts, git and sync are a count or a pill each and now
  read as a strip above the content. Schedule folded into Today, and the task
  chips merged with the catalog signals, which had been restating the inbox
  badge and the task counts beside them closely enough that a stale scan could
  contradict them on screen. Two drilldown views that nothing could navigate to
  were removed.
- **The bundled skills environment moves to graphifyy 0.9.45 (#246).**

## v0.4.54 - 2026-08-16 - Today/Tasks Split and Dashboard Mode

- **The combined Tasks mode is now three independent modes (#245).** The
  activity rail opens with a new **Dashboard** mode: an at-a-glance workspace
  overview with ten widgets (today summary, task counts, schedule, catalog
  signals, inbox, agents, drafts, git, recents, sync) built entirely on
  existing commands. Simple details open as in-mode drilldown views, while
  deep work deep-links into the owning mode. **Today** keeps the
  prepare/execute/review planner and calendar sync; **Tasks** is now the
  standalone task and schedule manager with the full list, month/week/day
  calendar, detail drawer, and AI runs panel, reachable via Cmd+Shift+T.
- **Boot auto-open now honors the launch-route decision mode.** The planner
  auto-open no longer lands on the task list, and the settings-load effect no
  longer clobbers the auto-opened mode with the persisted one.
- **The standalone Tasks pane keeps its responsive layout.** The `todaytasks`
  container context moved from the retired Today "all" wrapper onto the
  workbench surfaces, preserving the calendar and detail-drawer compaction.

## v0.4.53 - 2026-08-16 - Geometric Maru Seal

- **Maru now carries a modern Korean seal across every surface (#243).** The
  selected diagonal `마루` composition uses larger, heavier, modular letter
  geometry for a fuller seal impression while preserving even breathing room
  at favicon scale. One canonical vector system now supplies micro, maskable,
  monochrome, web, macOS, Windows, Linux, iOS, and Android variants;
  deterministic generation and CI checks prevent platform icons from drifting.
  The in-app top bar and browser metadata use the same mark, with responsive
  regression coverage for the restored Tasks calendar layouts.

## v0.4.52 - 2026-08-16 - Task Sync and Responsive Calendar Hotfix

- **Web task action receipts now complete the desktop sync loop (#236).** Maru
  consumes validated `maru.web-task-action.v1` receipts, applies task
  transitions safely, records application state for replay recovery, and keeps
  the result visible until normal Git sync carries the working-tree changes.
- **Web upsert receipts now create or update provider tasks through the outbox
  (#240).** Upsert payloads snapshot the task title, notes, and due date, use
  the configured task list and `gws` binary, write returned provider IDs back to
  note frontmatter before marking records synced, and converge after retries.
- **The Tasks calendar responsive layout is restored (#239).** Agenda overlay
  mode fills the available pane with a right-docked Graph and detail view;
  accessible agenda toggle state plus regression coverage protect compact
  sizing, overflow, Graph, and detail interactions.
- **Web-selected Top 3 changes now import into the day snapshot (#238).** The
  sync panel surfaces Top-only changes even without action receipts, and its
  explicit apply action reconciles the web-updated `## Top` lane through the
  snapshot's optimistic revision check. Existing plan metadata is preserved,
  displaced items move to Flexible, and invalid, duplicate, or conflicting
  changes are skipped instead of overwriting the local plan.
- **Upsert recovery remains visible until provider IDs reach the note (#241).**
  A provider success followed by a failed local write-back stays retryable with
  the normal backoff, while the stored provider ID makes the retry patch rather
  than insert a duplicate. Successful patches also fill a missing resolved list
  ID, and a relinked note is reported as a conflict without clobbering its newer
  linkage.

## v0.4.51 - 2026-08-16 - Hanji, Ink, Seal

- **Maru now has a Korean editorial identity.** Warm hanji-paper surfaces,
  ink-black neutrals, and seal-vermilion accents replace the previous
  Apple-like palette across the shell, graph, and Diagram mode. Color tokens
  now have one source of truth, preventing older blue and slate values from
  leaking into otherwise themed surfaces.
- **Reading and display surfaces use a bundled Korean serif.** Noto Serif KR
  loads as a split asset for headings, pane titles, empty states, and editorial
  quotations while keeping the initial CSS bundle within budget. Diagram
  chrome, canvas, selection states, and status chips follow the same warm
  palette without changing node-kind semantics.
- **Accent choices are easier to apply and remain accessible.** Appearance
  settings include seal, ink, celadon, and ochre presets; the ink preset was
  raised to remain visible in dark mode. Existing saved accent choices remain
  unchanged, while new settings default to seal vermilion.

## v0.4.50 - 2026-08-14 - Window Lifecycle

- **macOS reduces the risk of a blank WebView after inactivity.** The main
  WebView uses `backgroundThrottling: "throttle"` to avoid WebKit's full
  suspend/unload path for an inactive view.
- **Ideation left-list sizing is persistent and responsive.** Drag or use the
  keyboard resize controls to adjust its width; narrow layouts stack cleanly.
- **Settings saves and splitters are hardened.** A queued saver merges
  leaf-level changes from concurrent updates, while resize lifecycle cleanup
  handles interrupted or unmounted interactions safely.

## v0.4.49 - 2026-08-09 - Sandboxed Tests, Quieter Builds

- **Unit tests keep out of the real workspace registry (#225).** The vault scan
  test resolved the registry through the production config directory, so every
  `cargo test` run appended a temp-path "Nested" workspace to
  `workspaces.json` and made it the active one. Registry path resolution now
  honors a test-only config directory override, and the test sandboxes itself
  with a guard that restores prior state even on panic.
- **Release builds skip unused Node cache discovery (#224).** The bundle and
  manifest jobs set `package-manager-cache: false`, so `setup-node` no longer
  probes for a lockfile it never restores.

## v0.4.48 - 2026-08-09 - Lean Builds, Safer Releases

- **CI validates each source tree once (#222).** Documentation-only changes do
  not start CI, exact PR trees skip repeated validation after squash merge, and
  version-changing PRs run the additional CLI and native release checks before
  merge. Stable per-PR run names keep that deduplication correct even when the
  GitHub Actions API omits pull-request associations.
- **Release publishing is parallel and race-free (#222).** macOS ARM, macOS
  Intel, Linux, and Windows build concurrently; each platform uploads only its
  own assets, then one finalizer verifies the complete 20-asset set, publishes
  the signed 11-platform updater manifest, and updates Homebrew.

## v0.4.47 - 2026-08-08 - Measured Performance, Safer Drafts, Connected Graphs

- **Skills state tracks bundle rotation (#194).** Builtin rescans rebaseline
  their saved hashes against the active pristine bundle, so clean skills no
  longer appear dirty after an OTA rotation while local edits remain visible
  and discard restores the active bundle.
- **The performance program is verified end to end (#201).** Low-risk polling,
  IPC, watcher, render, and App.tsx store changes are complete, with measured
  browser-startup and bundle improvements documented. The native scan benchmark
  now records a stable ~11.45 MB payload for 10,701 entries, while median scan
  time is effectively unchanged.
- **Missing promoted documents can be recovered (#202).** Gap Analysis now
  surfaces missing targets, supports validated relinking without rewriting the
  frozen baseline, and protects promoted targets from Trash.
- **Drafts is now the Ideation hub (#203).** Ideas can be created, edited, and
  moved through their revision-checked lifecycle; Scratchpad focuses on memos
  and temporary results, and `scratchpad.drafts_subdir` is configurable.
- **Promotion suggestions are configurable (#204).** `drafts.promote_dir`
  defaults to `_incoming`, accepts only safe workspace-relative paths outside
  managed roots, and falls back safely; explicit promotion targets remain
  supported.
- **Draft and gap relationships can overlay the graph (#205).** Existing
  workspace nodes gain source-owned relation chips and graph focus without
  promoting draft or idea files into graph nodes.

## v0.4.46 - 2026-08-08 - Faster Paint, Calmer Idle

- **Startup and idle are measurably lighter.** The ko/en dictionaries (~400 KB
  raw, the largest entry-bundle item) load as lazy chunks, cutting entry JS 25%
  (379 -> 285 KiB gzip, budget tightened 500 -> 320) and entry-to-mounted from
  ~130 ms to ~25 ms in the browser shell. Native idle CPU fell from 0.9-1.5%
  to 0.0-0.1%: mission rows share one 1 Hz elapsed clock, hidden panels skip
  their polls, 58 heavy-IO commands moved off the WebView main thread, and the
  inbox watcher coalesces fs events into one batched emit per 150 ms window.
- **App.tsx is decomposing into external stores.** Editor tabs, workspace
  entries, and overlay/dialog state now live in their own unit-tested stores
  with identity-preserving transitions; vault watcher deltas apply
  incrementally against the workspace store instead of forcing a full rescan
  per change.
- **Adversarial-review hardening along the way.** A watcher delta arriving
  during the first full scan can no longer cancel it and publish a partial
  index; a failed locale-chunk load is retryable instead of leaving the window
  blank; rapid locale toggles settle on the last choice; an inbox refresh
  tracks workspace switches mid-scan instead of replaying stale results; a
  webview reload no longer replays mission-completion side effects for the
  whole tracked list; repeat window-close requests cannot slip past the
  dirty-draft guard.
- **The bundled skills env pins graphifyy >=0.9.31**, so re-provisioning can
  no longer silently downgrade the workspace runtime below the version the
  Graphify integration was verified against.

## v0.4.45 - 2026-08-05 - Visible Status, Quieter Lists

- **The status bar is visible again.** `grid-area: status` was cancelled by two
  `auto` overrides on the next lines, so the bar auto-placed into the 48px
  activity column: every chip overflowed a 48px box unseen and only a sliver of
  the first one reached the screen. Placement is restored, the bar sizes its own
  refresh control instead of inheriting a 30px toolbar button, and the status row
  grows rather than clipping. Layout tests now assert the bar's geometry in every
  primary mode.
- **The status bar degrades in place instead of disappearing.** An agent whose
  CLI is missing or whose backend exposes no usage API keeps a dimmed chip that
  says which, carrying the backend's own explanation as its tooltip; a failed
  usage load reports itself; the workspace chip falls back to the workspace path
  and to the document count when the file scan is off; and the skills chip stays
  as a placeholder until its version resolves.
- **Files can be hidden from the document list.** The scanner always honoured
  `.maruignore`, but nothing in the app could read or write it. Settings now has
  an Ignore list tab, and Documents, Files and the Explorer tree can hide an
  entry from their context menus. Patterns support `*` and `?`, maru's own
  entries are shown read-only and survive a save, and a legacy `.anchorignore`
  workspace has its patterns migrated instead of shadowed.

## v0.4.44 - 2026-08-04 - Trusted From App to Disk

- **macOS disk images now carry their own notarization ticket.** Release builds
  submit each Developer ID-signed DMG after Tauri finishes the already notarized
  app bundle, staple and validate the container ticket, run Gatekeeper's
  primary-signature check, and only then upload the public release asset.
  Homebrew publication stays blocked until both architectures pass.

## v0.4.43 - 2026-08-04 - Four Backends, One Conversation

- **All four agent backends now tell the same operational truth.** Claude,
  Codex, Kimi and Kiro share explicit capability gates, preserve their required
  launch arguments and permission modes, classify authentication consistently,
  and can be checked against the installed CLIs with the new integration smoke
  target. Browser development also uses the complete builtin agent inventory.
- **Agent conversations stay inside Maru.** The selected agent now has a native
  chat tab with stoppable missions, durable transcript replay, bounded prompt
  history and the resolved binary path in view. Completed turns can become a
  task or memo, or enter the existing approval gate as a proposal, while
  cancellation, remount and incomplete-turn races fail safely.

## v0.4.42 - 2026-08-04 - Two Macs, One Rhythm

- **Dot sync is visible and manageable from System.** Maru now reads the
  versioned status API from dotfiles v2.63.0, shows the mirror and peer state,
  manages their scheduled jobs, and runs push, pull or peer sync without
  leaving the app. Peer deletion remains bounded by the recorded baseline,
  quarantine and per-profile deletion cap rather than becoming a second
  unrestricted file manager.
- **Disabled sync jobs stay disabled and the right CLI wins.** Reopening and
  saving a peer job preserves an explicit zero interval. Maru prefers the
  unambiguous `dotfiles` executable, validates every candidate in order, and
  skips Graphviz or stale binaries before falling back to a valid `dot` CLI.

## v0.4.41 - 2026-08-03 - Everything Beside You

- **The right rail is now a real Explorer.** Browse the workspace as a
  virtualized tree, filter by name, or search inside files with include and
  exclude globs, case and whole-word controls, regex support, highlighted
  UTF-16-safe matches and line-aware opening. Git status letters travel with
  files, while expansion state stays shared with the full Files workbench.
- **Workbench surfaces can sit beside the document.** Sites, Files, Tasks,
  Diagram, Graph, Drafts and the other primary tools can open on the right;
  Markdown source and preview can share the editor at the same time. The
  layout now keeps every surface usable with a right-docked terminal, down to
  the compact 720px matrix that previously clipped or collapsed controls.
- **The bottom edge carries ambient state.** The status bar remains present
  without quota data and shows running missions, the active workspace and
  file count, and the installed skills bundle. Isolated Codex profiles now
  resolve skill inventory and installs from `CODEX_HOME` before falling back
  to the normal dot-codex directory.
- **Sites gains a fail-closed macOS passkey path.** Normal builds keep their
  existing signature and Safari fallback. A separate provisioned build can
  request browser passkey access only after Apple grants the managed
  entitlement for Developer ID distribution; it launches into Sites, handles
  HTTP and HTTPS opens directly, notarizes before distribution, and collapses
  unsupported status after one brief notice.

## v0.4.40 - 2026-08-03 - Where Things Come From

- **The graph tells your workspace and your knowledge apart.** A workspace
  graph has always held both, your work tree plus the vault notes nested
  inside it, but everything drew in the same grey, so the boundary between
  them (and the links that cross it) was invisible. Nodes are now colored by
  origin: workspace blue, knowledge green. Edges follow the pair they connect,
  so workspace-to-workspace and knowledge-to-knowledge lines carry their own
  side's hue while boundary-crossing links stand out in amber. Origin is the
  default color mode, the legend keys the colors and filters by them on click,
  and it stays out of the way when a graph holds only one kind (a vault-only
  view, or a workspace with no vault). Ghost nodes are unchanged: an
  unresolved link is not evidence of a crossing, so its edge keeps the color
  of the side that does exist.
- **Two edge-color fixes ride along.** Switching color modes used to leave
  every edge painted for the previous mode until something else forced a
  rebuild, and in the static fallback renderer (the one that takes over when
  WebGL fails) a stylesheet rule silently overrode per-edge colors, so
  relation coloring never appeared there at all.

## v0.4.39 - 2026-08-02 - Agents You Can Point Somewhere

- **Every AI feature is now a named agent with its own backend.** Maru's
  thirteen AI call sites each used to resolve a skill, read the global
  default runtime, probe availability and dispatch on their own; they now
  run through one agent record that binds a skill to Claude Code, Codex,
  Kimi or Kiro. Choosing a backend is a per-feature decision instead of one
  global switch, and every feature inherits the cross-runtime fallback that
  only Tasks had — a missing CLI degrades instead of failing the run. Ten
  agents ship: inbox triage and classification, meeting notes, task
  extraction, ideation drafts, commit messages, plus four recurring ones for
  knowledge-graph integrity, graph sync proposals, a daily briefing and git
  sync. The last two ship switched off because they send and push.
- **A new Agents mode shows what the AI is actually doing.** One place for
  status, live log tail, run history, run and stop, backend and permission
  mode, prompt, and schedules — including agents you create yourself from
  any installed skill. Read-only and proposal-only agents ship enabled, but
  nothing fires on a timer until you attach a schedule, which still passes
  through the approval dialog. The Drafts Automation section is gone; its
  schedules moved here, and the Settings tab that used to be called Agents
  is now AI Runtimes, since it is about CLI accounts rather than your
  agents.
- **Scheduled runs stopped ignoring your AI settings.** A timed dispatch
  passed no command override, so a runtime installed outside PATH failed on
  a schedule while the same skill succeeded from the UI, and its runs
  rendered as raw ids because the metadata carried no skill name or
  workspace. Both are fixed. Unattended runs now also stay at permission
  mode `plan` unless an agent explicitly asks for more, rather than
  inheriting whatever the global setting is, and switching an agent off
  stops its schedules instead of quietly running the configuration it had
  when the schedule was attached.

## v0.4.38 - 2026-08-02 - Settings Moves In

- **Settings lives in the main window now.** The separate 980x720 settings
  window is gone. Cmd+, opens a full-screen overlay above the workbench —
  grouped sidebar with search and "Back to app", Escape to return with
  editor tabs, terminal, and scroll position untouched. One window, one
  settings state, and every existing deep link (pane gear buttons, the
  agent usage footer, the skills-update toast) lands on the right tab.
- **All sixteen settings tabs were rebuilt on one visual language.** Card
  sections with label-and-description rows on the left and the control on
  the right; booleans are real switches, selects are segmented or compact.
  Preferences split into General, Appearance, and Terminal, and the raw
  JSON terminal editor is now actual controls. Rules, templates, secrets,
  and skills keep their master/detail and table layouts inside the new
  frame.
- **The agent usage footer survives bad luck.** Usage probes used to hang
  forever in dev builds — the status commands ran a blocking HTTP client
  on an async runtime worker, which deadlocks. They now run where blocking
  work belongs, so the footer (and the Agents settings tab) loads
  everywhere. And when usage data is unavailable, the bar no longer
  vanishes: it shows the active skills bundle version at the right end,
  with an update dot and a click-through to the Skills tab.

## v0.4.37 - 2026-08-01 - References You Can Touch

- **KG reference marks reach rich mode.** Referenced ranges are now marked
  in the BlockNote editor, not just in source and preview, and the toolbar
  toggle works there. Clicking a mark in rich mode — or clicking inside a
  span in the source editor — focuses the node in the graph, so every editor
  mode can answer "where does this come from" the same way.
- **The preview stops re-wrapping on every keystroke.** Editing in a split
  source-and-preview view rebuilt the entire preview DOM per keystroke.
  The preview now renders on a short debounce, so layout settles instead of
  churning while you type.

## v0.4.36 - 2026-08-01 - The Loop Learns

- **The feedback digest is fresh at every dispatch.** Scheduled inbox
  extractions used to replay the edit-tendencies snapshot baked in when the
  schedule was created — a schedule from weeks ago taught today's run
  nothing. The scheduler now strips any stored snapshot and rebuilds the
  digest from the current gap log at dispatch time, so drafters learn from
  edits made the same morning. New schedules store a bare prompt; the dialog
  keeps a read-only preview.
- **App-driven runs no longer duplicate the pipeline's drafts.** The
  ingestion dedupe compared exact titles, but extraction rewords a title
  every run, so one run-now created seven drafts where six were reworded
  copies of ones the headless pipeline had already written. Candidates are
  now deduped the way the pipeline driver does it: shared source plus real
  title overlap, with short titles exempt so a shared subject word cannot
  suppress a distinct follow-up.
- **Drafts can start from a person, not just a pipeline.** A New draft
  dialog in the Drafts pane (kind, title, importance, body) creates a
  manual draft and opens it — the typed path that voice intake will build
  on later.
- **The graph stops rebuilding itself during a scan.** A fresh empty array
  every render re-keyed the graph model, tore down the canvas, and
  restarted layout mid-flight — the root of a camera-centering flake in CI
  and of visible graph churn. The empty fallback now keeps a stable
  identity.

## v0.4.35 - 2026-08-01 - Skills Get Their Own Repo

- **Skills ship from their own repository now.** The skill tree and its whole
  publish pipeline moved to
  [`STAIxBWLB/skills`](https://github.com/STAIxBWLB/skills), history intact,
  and bundles publish to that repo's `skills-channel` on every skill change —
  same signing key, same immutable asset naming, revisions keep climbing. A
  skill edit reaches every running app without an app release, and cutting an
  app release no longer touches skills at all.
- **A pending skills update no longer hides.** The app re-checks the channel
  every 6 hours, not just once at launch, and an update it cannot apply by
  itself (runtime env changed, local skill edits, app too old) raises a
  notification with a jump to the skills settings instead of waiting silently
  for you to open the pane. Updates it can apply cleanly still land on their
  own, now with the revision in the toast.
- **The embedded skill snapshot refreshes with one command.**
  `make skills-bootstrap-refresh` downloads the newest signed bundle, verifies
  both signatures and every file hash, and replaces the offline first-run
  snapshot — a step that used to be a manual, unverified copy.

## v0.4.34 - 2026-08-01 - The Desk Runs Itself

- **The whole desk pipeline runs unattended, and still lands nothing.** The new
  `draft-writer` skill turns task candidates into reviewable drafts, so a
  scheduled run can go from staged mail to a draft without the app being open.
  It writes files rather than emitting an artifact, and Maru adopts any markdown
  dropped into `scratchpad/drafts/` on the next listing, reading title, kind,
  importance, confidence, runtime, and provenance from the file's own
  frontmatter. `promoted_to` is never adopted: only a promote sets it. A
  malformed drop degrades to a plain idea instead of wedging the list.
- **Drafts you did not create in the app are no longer invisible.** `drafts_list`
  adopts orphan bodies in the collection, which is what connects an unattended
  pipeline to the review gate without a new command.
- **The gap log answers questions now.** Clicking a type in the distribution
  filters the log to entries containing it, a date range narrows by day, and a
  log entry selects the draft it names. Entries also carry the baseline size,
  the draft kind, and the runtime that wrote it, so churn can be read against
  the document it belongs to instead of as a bare line count.
- **Saving the same analysis twice no longer double-counts it.** `Save to log`
  could be pressed repeatedly and each press appended a row, doubling that
  document's weight in every aggregate and in the feedback digest sent to the
  next drafting run.
- **The reference animation walks the document.** Instead of lighting every
  referenced node at once, the graph steps through one paragraph at a time in
  document order, with play, pause, and per-step controls. The per-span
  paragraph index had been computed since the feature shipped and never read.

### Fixed

- Skills bundle repair no longer hangs when Maru runs it without a terminal,
  which had left every user's OTA skill updates stalled.
- A task-lifecycle test asserted against a hardcoded month and began failing on
  the 1st of every month.

## v0.4.33 - 2026-07-30 - Nothing Lands Unconfirmed

- **Drafts mode holds AI output until you confirm it.** A new activity-rail mode
  collects task, idea, and implementation drafts with an importance and
  confidence rating. Bodies live under `scratchpad/drafts/` with metadata in
  `<work>/.maru/drafts/`, strictly outside vault data, so nothing in flight
  reaches documents, the knowledge graph, or search. Accepting a draft promotes
  it into a document or task through the approval gate and freezes a baseline
  copy of exactly what Maru wrote; a discarded draft stays discarded.
- **Recurring skill missions run themselves.** The Drafts Automation section
  schedules skill runs (`<work>/.maru/schedules.json`, a 60-second ticker,
  catch-up at launch) driving the new `extract-tasks` mode of the
  `inbox-process` skill. Extracted candidates arrive as drafts with title dedupe
  and an importance floor you set in the same section, so a scheduled run cannot
  bury the list in low-value items.
- **Scratchpad ideas become implementation drafts.** The new `ideation-drafts`
  skill turns an ideation note into an implementation draft, and the
  idea -> draft -> promoted lineage stays visible in the Drafts pane.
- **Gap analysis shows what you had to fix.** Gap mode diffs each promoted
  document against its frozen baseline, classifies every hunk (external
  information, direct edit, cross-document reference, formatting) with the
  evidence behind the call, and shows the result in a two-column viewer. Runs
  append to `<work>/.maru/gap-log.jsonl` with a type distribution and trend, and
  a digest of recent entries is attached to new extract-tasks schedule prompts,
  so the next batch of drafts needs fewer edits.
- **Documents show which vault notes they reference.** A per-document map of
  wikilinks and title or alias mentions is computed on demand and cached under
  `<work>/.maru/kg-cache/`. The editor highlights referenced titles in source
  and preview modes, and the graph converges on the referenced neighborhood with
  the rest dimmed, honoring reduced motion.
- **KakaoTalk joins Messages as a real channel.** Maru reads the
  maru-kakao-relay sync bus and shows relay liveness (ok, paused, stale,
  unreachable), a read-only room viewer, and a confirmation-gated composer that
  queues through `kakao-send/v1` and polls for the delivery result. Process-now
  previews a dry run, waits for approval, and only then stages envelopes and
  media into `inbox/drop/kakao` for the existing inbox-process pipeline;
  approval is enforced in the backend, not only in the interface.
- **Hardening from adversarial review of both features.** A Korean wikilink such
  as `[[이영준]]` no longer panics the reference map, which previously killed the
  feature on first use in any vault with Korean attendee links. Schedule
  next-run times are walked over civil dates, so a daylight-saving fold can no
  longer read as due and re-dispatch every minute, and persist failures surface
  instead of being swallowed. Accepting a draft flushes the editor first, so a
  last-second edit is what gets promoted and frozen, and promote-to-task
  compares against the note it actually wrote. Revisiting the Drafts pane no
  longer re-ingests completed runs or brings back discarded drafts. The
  reference map moved off the IPC thread, editing an unrelated note no longer
  invalidates every document's map, the graph convergence animation actually
  moves on screen, and reference focus resolves against a nested `vault/`
  layout. Promotion, draft reads, the draft index, and the gap log all gained
  the guards the rest of the app already used.
- **Font sizes cannot drift out of the type scale.** `make verify` gained
  `check-type-tokens`, which fails on a raw px `font-size` in `src/styles.css`.

## v0.4.32 - 2026-07-30 - Messages Keep Moving

- **Messages stays responsive when provider sessions expire.** Gmail, Outlook,
  and Telegram readiness checks and operations now run away from the UI thread
  with bounded deadlines, capped and redacted output, and descendant-process
  cleanup, so a hung CLI or M365 device-code prompt cannot freeze the app.
- **M365 reauthentication uses the right workspace identity.** Maru validates
  the active app and tenant before mailbox access, presents a direct
  reauthentication path when the session expires, and keeps mailbox actions
  disabled until the workspace configuration is ready.
- **Outlook does less work without losing messages.** Inbox reads use bounded
  Graph pages and follow pagination within the remaining deadline, while bulk
  decisions receive independent time budgets and retain category and approval
  safety checks.
- **Opening Messages avoids repeated history scans.** Processed-item history and
  channel counts share one lazily hydrated snapshot with stale-request guards,
  reducing startup disk and mailbox work.
- **Korean official-document formatting follows one converter contract.** The
  `gaejosik`, `md2docx`, and HWPX guidance now share the `□ -> ○ -> - -> ·`
  ladder and Markdown line-break rules; `md2docx --gaejosik` emits the matching
  indentation and bullet structure, and HWPX guidance reflects verified marker
  behavior and noun-ending rules.
- **Styled HWPX documents use the released native presets.** The `hwpx styled`
  command delegates new `gian` and `report` documents to hwp-cli v0.4.1 while
  preserving the `gongmun` and `bogoseo` compatibility names, explicit
  `HWP_CLI` pins, and the existing reference-template path.

## v0.4.31 - 2026-07-29 - A Lighter Glance

- **Agent status no longer freezes the app.** Account and usage probes run off
  the main thread with an 8 second timeout per CLI, so a slow or hung agent
  binary can't stall the interface on every focus or poll.
- **Codex usage reads stay cheap.** Maru now scans only the newest session day
  and the tail of the newest rollout instead of walking the entire
  `~/.codex/sessions` tree, and the usage bar debounces focus-triggered
  refreshes.
- **Kimi is found where it is actually installed.** `~/.kimi-code/bin` joins
  the CLI search path, so the Kimi runtime works without an absolute-path
  override.
- **`kiro-cli --v3` works as a launcher extra arg.** Top-level kiro-cli flags
  are placed before the `chat` subcommand instead of after it.

## v0.4.30 - 2026-07-29 - Agents at a Glance

- **Claude Code, Codex, Kimi, and Kiro now share one settings home.** Each
  runtime has its own account status, version and provider details, login
  action, editable launch command, and usage view. One agent failing to report
  no longer blocks the others.
- **Quota windows stay visible while you work.** The new footer shows usage and
  reset timing for every installed runtime that exposes quota data, refreshes
  on a short interval and when Maru regains focus, and opens the relevant agent
  settings when clicked.
- **Kimi and Kiro are first-class terminal and headless runtimes.** Maru now
  understands their launch commands, permission modes, account probes, and
  runtime status. Kimi sessions also retain the native session id needed to
  resume after a terminal tab is restored.
- **Agent credentials stay behind the backend boundary.** Account and usage
  probes return only normalized display data; tokens are neither logged nor
  returned to the frontend. Unsupported usage providers degrade independently
  instead of breaking the status bar.

## v0.4.29 - 2026-07-28 - The Graph Finds Its Vault

- **Community colors work again.** Graph mode showed "No communities - run the
  graph build skill" no matter how recently you had run it. The overlay was
  being read from whichever workspace is marked public, which has nothing to do
  with the workspace the graph is drawn from, and then looked for the report one
  directory above where it actually lives. Maru now finds the report whether
  your vault is the workspace root or a `vault/` folder inside it.
- **The Knowledge graph source is no longer empty.** It pointed at the same
  wrong workspace, so switching the source away from Workspace rendered nothing
  at all. It now scans the real vault.
- **A graph that came up blank stayed blank.** The workspace scan cancelled its
  own result and then refused to retry, so the notes it had just finished
  reading were thrown away. This only ever showed up for a folder nothing else
  in the app scans, which the vault is.

## v0.4.28 - 2026-07-28 - One Type Scale

- **Text no longer jumps a size for no reason.** The app has always defined a
  type scale, but nothing applied a base size, so anything without an explicit
  rule fell back to the browser's 16px right next to labels set at 12px. That is
  why the sort control in v0.4.27 opened an oversized system menu and why the
  Telegram polling status towered over the buttons beside it. Both are fixed at
  the source.
- **Page titles are the same size in every mode.** Documents, Tasks, Meetings,
  Studio, Catalog, and Today were each rendering their heading at a different
  size, so the title resized as you moved between them. They now share one.
- **Sorting is a toggle, not a dropdown.** Picking a sort order in Documents or
  Scratchpad no longer opens a system menu that spills outside the pane. One
  click, applied immediately, and the labels shrink to icons when the pane is
  narrow.
- **Dropdowns look like the rest of the app.** Every dropdown had been left in
  its raw system appearance, each pane inventing its own height and border, and
  two of them reserved space for an arrow they never drew. They now share one
  style throughout.
- **Documents keep their own reading size.** Note text is sized independently of
  the surrounding interface, so tuning the dense chrome can never resize your
  prose, and a heading inside a document can no longer come out smaller than the
  one below it.
- **The Operations Catalog lost its gray border.** The three columns were framed
  in a band of divider colour left over from an earlier layout.
- **Settings no longer shows an Import tab.** The `_sys/` importer is gone, along
  with the empty-state hints that pointed at it.

## v0.4.27 - 2026-07-27 - Scratchpad Leaves the Documents List

- **Scratchpad notes no longer clutter Documents.** Everything under
  `scratchpad/` (ideation, memos, and the agent runtime files that pile up in
  `temp/`) was indexed like any other folder, so the document list filled with
  scratch work. It is now excluded from the workspace scan and browsed in the
  Scratchpad pane on the right, where it belongs. A public workspace that
  happens to have a `scratchpad/` folder is unaffected. The tradeoff is
  deliberate: wikilinks, backlinks, graph nodes, and command palette hits for
  scratchpad notes go away, and `.html` files kept there are no longer listed
  anywhere, since the Scratchpad pane reads Markdown and text only. The Files
  workbench still shows the whole tree.
- **Documents can be sorted by time.** A sort control sits above the list:
  by name, newest first, or oldest first. The Today / This week / Earlier
  headings now appear only under newest-first, where they mean something.
  In tree view the sort reorders files inside each folder while the folders
  themselves stay alphabetical.
- **The Scratchpad file list and editor can be resized.** The split was pinned
  at a fixed height. It now drags, remembers the size across restarts, moves
  with the arrow keys, and snaps back on a double-click.
- **Scratchpad can be sorted by time too.** The list groups by collection and
  stage, which means each group restarts its own timeline and the file you
  touched a minute ago can sit anywhere. Choosing a time sort drops the grouping
  and puts the whole scratchpad in one list, most recent first.

## v0.4.26 - 2026-07-27 - Select-All Correctness

- **Cmd+A no longer highlights the whole window.** v0.4.25 scoped it, but when
  the keystroke was handed to a surface that then declined it, nothing blocked
  the browser's own select-all and the entire window lit up again. The default
  is now blocked before any hand-off, except in a real text field where the
  native behavior is the right one.
- **Cmd+A in Files selects every file.** It was bound to the file list, and
  clicking a row never moved focus there, so most of the time it did nothing at
  all. It now works from the list, the folder tree, the path bar, and the
  toolbar; the search box still selects its own text and the preview its own
  text. Clicking a row also focuses the list, so copy, cut, paste, duplicate,
  and delete are reachable from the keyboard.
- **Navigation is not content.** The document sidebar and the tab strips are no
  longer selectable, so Cmd+A stops returning a wall of highlighted list rows.
- **The panel header no longer shows a stray "Panel theme" label.** The label is
  meant to be read only by screen readers, but the rule that hides it shipped in
  the graph stylesheet, which loads lazily; until Graph mode had been opened
  once, the text simply rendered.
- **Diagram shortcuts stay in the diagram.** v0.4.25 fixed the destructive ones.
  Paste and arrow-key nudge were still reachable from a dialog button or the top
  bar, and both change the document. Every diagram shortcut now shares one
  ownership rule.

## v0.4.25 - 2026-07-26 - Narrow Panes and Scoped Select-All

- **Files chrome survives a narrow pane.** The path bar no longer draws its
  crumbs on top of each other; they truncate cleanly and shed ancestors as the
  pane narrows, keeping the current folder readable. The preview header shows
  the file name over its path instead of running both past the pane edge, the
  FOLDERS actions settle into a tidy grid before falling back to icons, and the
  search row, action strip, filter drawer, and list columns all narrow with the
  pane. Previously every one of these responded to the window width, so a
  narrow pane in a wide window got no adaptation at all.
- **The command palette opens centered.** It was drawing half its own height
  above the top of the window, putting the search field out of reach. Its ~40
  commands are also grouped into Navigate, Create, Document, Layout, Agent,
  Workspace, and Skills rather than one flat list.
- **Cmd+A selects what you are looking at.** It used to highlight the entire
  window: top bar, activity rail, every pane, and the terminal. It now scopes
  to the surface you are in, leaves text fields to the browser, and defers to
  surfaces that define their own select-all, such as the Files list and the
  diagram canvas. In a dialog it selects the dialog, not the pane hidden
  behind it.
- **Diagram shortcuts stay in the diagram.** Undo, redo, find, duplicate,
  select-all, delete, and table cell editing are bound to the whole window, so
  they previously fired from anywhere. Ctrl+Z typed into the terminal rolled
  back diagram history, and Delete or any printable key pressed with a top-bar
  button focused edited the selected table cells. Save remains global.

## v0.4.24 - 2026-07-26 - Apple-Inspired Interface

- **A single design foundation.** Typography, spacing, color, materials, and
  motion now come from one shared token set instead of per-mode values, and
  Catalog, Studio, Today, Tasks, Sites, Inbox, and Skills share the same mode
  chrome and dialog surfaces. The 44px top bar, 48px activity rail, navigation
  model, terminal behavior, and data contracts are unchanged.
- **Light and dark behave properly.** System appearance changes propagate, and
  a dark-mode user no longer gets a flash of the light palette on every cold
  start. Reduced-motion, reduced-transparency, and increased-contrast settings
  are honored across the app, including the graph chrome.
- **Reordering follows the pointer.** Today's Top 3 and the Sites sidebar
  replace browser drag-and-drop with pointer-captured dragging: the row lifts
  only once the gesture passes a threshold, so a plain click no longer flashes
  it, and Escape abandons a drag in flight. Keyboard reordering and live rank
  announcements are unchanged.
- **The tool panel is readable and reachable when docked right.** Its header
  stacks into rows instead of clipping controls off the panel edge, keeps the
  surface tabs beside the theme and window buttons, and sheds launcher labels
  and the working directory as the dock narrows. Collapsed to a rail, the
  surface tabs and window buttons run down it instead of hiding.
- **Korean text wraps at word boundaries.** Labels like the terminal and graph
  tabs no longer break mid-word, and Korean prose throughout the app breaks
  between words rather than between characters.
- **The workspace switcher leads the top bar.** The Maru mark and wordmark are
  gone; the window opens straight onto the workspace you are in.

## v0.4.23 - 2026-07-25 - Sites Reliability and Files Reveal

- **Embedded Sites loads again.** The browser layout now reserves separate
  rows for tabs, the address toolbar, and the native webview surface. The
  address bar stays at the top, and first navigation waits for a valid surface
  size instead of silently skipping webview creation.
- **Close Sites tabs from the keyboard.** Cmd+W and the native Close Active
  menu command close the current browser tab, including when remote content
  has focus.
- **Jump from Documents to Files.** Document context menus now include
  "Reveal in Files". Maru opens the containing folder, clears filters that
  could hide the target, selects the file, scrolls it into view, and focuses
  the row.

## v0.4.22 - 2026-07-25 - Tabbed Browser and URL Bookmarks

- **Sites is a browser now.** The address is an editable bar: type any
  http(s) URL and press Enter, or a bare host and it resolves to https.
  Escape reverts to the loaded page. Only http and https are accepted, the
  same restriction the embedded view already enforced.
- **Tabs.** Each tab is its own native child webview, so switching keeps that
  tab's scroll position, forms, and page state rather than reloading it. Only
  the active tab is shown, the tab count is capped because each one is a real
  webview, and closing a tab destroys it. Remote content still has no IPC
  surface.
- **Bookmark the page you are on.** A star in the address bar saves the
  current page, seeding the label from the page title; starring a page that
  is already bookmarked opens it for editing instead of duplicating it.
  Bookmarks can be dragged to reorder, and dragging one into another group
  moves it to that category.
- **Right-click a bookmark.** Open it here, open it in a new tab, open it in
  the default browser, copy its address, edit, or delete. Files also gains an
  explicit open-in-browser action for HTML files.

## v0.4.21 - 2026-07-25 - Files Tree Control and Responsiveness

- **The Files folder tree can be driven.** Expand all, collapse all, expand
  current, and collapse current sit in the tree header; revealing a file now
  opens that file's folder chain exclusively instead of leaving it hidden
  under collapsed ancestors, and ordinary navigation opens the current chain
  without closing anything else. The tree also starts fully collapsed: the
  persisted setting has always held the *expanded* folder set, but the
  standalone workspace read it as the collapsed set, so trees have been
  showing inverted state since v0.4.17.
- **The preview pane is no longer capped at 720px.** It is limited by a share
  of the window instead, so it follows the viewport. The file list keeps a
  360px floor in every layout, which previously existed only when both side
  panes were open - without it a wide preview could squeeze the list to zero
  and push its own resizer out of reach.
- **Files stays responsive on large trees.** The list is virtualized, so a
  folder with thousands of files no longer mounts every row; selection no
  longer rebuilds a map of the whole workspace on each click; typing in the
  search box paints immediately while the list updates from a deferred query;
  and the workspace scan fans its per-file work across cores instead of
  reading every file single-threaded.
- **Files styling follows the app again.** Around 310 lines of dead
  Files-list CSS are gone, literals were replaced with the shared radius,
  shadow, focus-ring, and surface tokens (the raw shadows never adapted to
  dark mode), the list header is sticky inside the scroller so it stops
  desyncing from its columns on horizontal scroll, and metadata columns are
  sized to their content with truncation instead of wrapping.

## v0.4.20 - 2026-07-25 - Evidence Binder V2

- **Evidence bindings are explicit, durable, and conflict-safe.** Binder data
  now uses a versioned local schema with full-file SHA-256 identity,
  revision-guarded mutations, atomic writes, deterministic migration from v1,
  and rejection of unsupported future schemas. Linking, unlinking, target
  edits, notes, local verification, and submission selection no longer rely on
  replacing the complete state.
- **Binder review becomes an intentional workflow.** Evidence can be bound to
  free-form draft sections, KPIs, and submission checklist items, with live
  suggestions from the current draft and HWP labels. Local verification and
  submission inclusion are separate actions, the last reversible change can
  be undone, and orphaned bindings remain visible and removable.
- **Discovery and file operations preserve evidence integrity.** Candidate
  discovery is scoped to the active business unit, sidecar metadata is typed
  and independently validated, and Maru-owned moves or renames rekey
  path-derived bindings with rollback on partial failure while stable
  frontmatter document IDs remain unchanged.

## v0.4.19 — 2026-07-25 — Today & Messages Hardening

- **Atomic, crash-safe Today setup finalization.** Finish setup and Quick
  skip now run as one journaled backend command: capture task notes
  materialize deterministically (replaying the same request returns the
  original receipt instead of duplicating notes), the plan, capture
  decisions, and unresolved carryovers commit together, and crash recovery
  rolls back only files the transaction created and the user never touched.
  A failed attempt no longer blocks a corrected retry, terminal journals are
  pruned after 30 days, and finalize failures surface as a visible alert in
  the Today header.
- **Durable capture and carryover decisions.** Deferred and dismissed
  captures persist in the day snapshot and survive rollover — deferred
  captures resurface when their target date arrives. Carryovers gain a
  "Keep for later" resolution plus search, filtering, paging, and bulk
  actions; unresolved items are kept for a later decision (with a preflight
  dialog) instead of being silently dropped, and auto-plan no longer pulls
  pending carryovers back into the day.
- **Readable task titles and refresh states across Today.** Completed-task
  history records a display title so legacy path-only events render as
  humanized names, calendar loading/error states are shown instead of
  silently clearing commitments, and a header Refresh re-opens the day with
  race-safe last-good semantics.
- **Messages dashboard hardening.** Processed results filter by channel,
  search, and status on the backend (no more client-side truncation
  artifacts), refreshes keep the last good list with a non-destructive
  refreshing state, provider auth readiness shows per-source, terminal
  mission history stays reviewable with a dismiss control, and the legacy
  Telegram monitor migration uses an accessible in-app confirm dialog with
  per-item failure reporting. Filter and search changes no longer
  re-subscribe event listeners or re-run provider auth checks.

## v0.4.18 — 2026-07-24 — Files Scan Freeze Hotfix

- **Files no longer freezes the app on symlinked cloud trees.** Opening the
  new Files mode could hard-freeze the app (macOS "Not Responding") on
  workspaces that symlink into cloud-streamed trees (Dropbox, Google Drive
  File Stream): the entries scan followed symlinks and binary-sniffed every
  file, turning the walk into an unbounded network fetch, and it ran as a
  synchronous Tauri command on the main thread. The scanner no longer
  follows symlinks — links stay listed with their target kind but are never
  traversed, and symlinked folders open in Finder instead of navigating to
  an empty listing. The scan and bulk mutation commands (duplicate, paste,
  trash, queue apply) now run off the main thread, so long IO shows the
  loading skeleton instead of freezing the window.

## v0.4.17 — 2026-07-24 — Standalone Files Workspace

- **Files becomes a standalone app mode.** Files splits out of the combined
  Documents/Files explorer pane into its own activity-rail entry with a
  Finder/Explorer-style three-pane workspace: folder tree with favorites, a
  direct-child list with breadcrumbs and back/forward/up navigation, and a
  resizable preview pane. Markdown, HTML, image, PDF/Office, and binary
  previews reuse the existing preview stack; double-clicking a document opens
  it in the editor while other files open in their OS default app. Legacy
  Files-pane settings migrate to the standalone mode, and the surface is
  lazy-loaded to keep the initial bundle within budget.
- **Full file management with safety rails.** Multi-selection with keyboard
  navigation, drag and drop onto folders or the tree, internal cut/copy/paste,
  duplicate, rename, new folder, and OS-Trash deletion — all capability-gated
  (managed workspaces stay read-only in both UI and backend), with dirty open
  documents blocked from Trash, collision-safe targets, and a crash-safe
  rename journal recovered on the next scan. Open editor tabs follow moved or
  renamed files, and tabs of trashed files close automatically.
- **Filesystem-faithful scanning.** The workspace scanner now reports
  directories, empty directories, and symlinks (with their target kind) as
  first-class entries, so the Files tree mirrors the real filesystem instead
  of only files.
- **Adversarial-review fixes for the Files workspace.** The new-folder input
  no longer leaks Enter/Cmd+A/Delete into list shortcuts, the restored folder
  location survives the first scan, the context menu closes on outside
  click/Escape with viewport clamping and keyboard navigation, case-only
  renames work on case-insensitive filesystems, broken symlinks stay visible
  so they can be trashed, unique-name generation no longer overwrites broken
  symlinks, and the rename journal moved under the per-workspace `.maru`
  directory.

## v0.4.16 — 2026-07-24 — Graph Tool Panel & Terminal Themes

- **Graph moves into the right tool panel; terminal themes.** The embedded
  graph now lives in the shared right tool panel as a switchable surface
  beside the terminal (replacing the short-lived right editor split home;
  legacy split settings migrate to a right-docked panel), with keep-alive
  across surface toggles, focus handoff so graph shortcuts work immediately,
  and a per-panel graph theme select. The terminal gains dark/light/solarized
  themes with full ANSI palettes, live repaint of running sessions, and a
  Settings picker. PTY lifecycle keys to actual terminal visibility so hidden
  splits never spawn and a hidden terminal never steals focus.
- **Canvas-first Graph redesign with a right-split Graph surface.** Graph
  becomes a canvas-first workspace with compact floating controls, one
  progressive tools drawer, dense-graph visual LOD, and saved-view/profile
  persistence migrated to settings schema V3 (customized profiles and saved
  views survive; migrated graphs keep following the app theme, fresh installs
  default to the new dark canvas). The embedded Graph surface opens from the
  editor toolbar or command palette (hosted in the tool panel per the entry
  above), while document opens keep routing to the left editor pane.
- **Per-pane editor view modes and surface-aware close shortcuts.** Rich,
  Source, and Preview persist independently for the left and right editor
  panes (the legacy single mode mirrors the left pane for downgrade
  compatibility). Cmd/Ctrl+W closes the focused terminal tab, right split, or
  active document; Cmd/Ctrl+Shift+W closes the window. Native menu items are
  macOS-accelerated only, so Ctrl+W keeps deleting words in Windows/Linux
  shells; menu commands now act on the focused window only, and the Settings
  and Skill Editor windows both honor Close Active/Close Window with their
  dirty guards.
- **Adversarial-review fixes for the Graph shell.** App-theme edge colors no
  longer collapse to opaque black (unevaluated `color-mix()` tokens fall back
  to concrete colors), forced dark/light graph themes remap the app palette so
  drawer text stays readable under any app theme, graph shortcuts (Cmd/Ctrl+F,
  Escape, zoom keys) only fire when the graph surface owns focus, Escape is
  consumed only when the graph actually closes something, renderer re-inits
  keep the configured label density, and the graph mount no longer builds the
  renderer twice.

## v0.4.15 — 2026-07-23 — Today Workspace & Calendar Sync

- **Today workspace resizing, readable task metadata, and calendar safety.**
  Today navigation, task filters, calendar agenda, and task details can be
  resized with pointer or keyboard and persist per workspace, with compact
  overlays preventing nested panes from crushing the calendar. Task notes now
  expose a human display title and resolve raw project IDs/wiki links to
  readable labels. Today mutations are serialized with conflict recovery, the
  03:30 logical-day rollover refreshes visible state, Calendar Sync is a real
  explicit-select/publish surface, and stored per-item calendar destinations
  take precedence when publishing.
- **Terminal right-click exemption now survives the instance chrome.** The
  focus-fixup cancel added for in-app clicks exempted right-clicks at the
  view level (canceling the press suppresses the `contextmenu` event the
  terminal's custom menu opens from), but the instance chrome's handler
  canceled the same bubbling press unconditionally, overriding the
  exemption. Both handlers now route through one shared guard. (Merged
  after the v0.4.14 tag; first shipped in this release.)

## v0.4.14 — 2026-07-23 — In-App Terminal Refocus

- **In-app terminal refocus fix (field-traced).** Clicking back into the
  terminal after focusing the editor left it key-dead: the pointerdown
  handler focused the hidden textarea, but WebKit's default mousedown
  focus-fixup then blurred it again (a press on non-focusable canvas
  content), so keystrokes went to the document body. Terminal presses now
  cancel that default (right-clicks exempt so the context menu keeps
  working), and the native window `setFocus` call (whose resolution itself
  blurs the webview's focused element) no longer runs on in-app clicks and
  re-asserts DOM focus after it settles on the activation path.
- **Native responder re-arm replaces the blur→focus cycle.** v0.4.13's
  synthetic blur→focus repair could leave WKWebView's key first responder
  detached, so refocusing the terminal after an in-app focus change (editor,
  search) went key-dead. The DOM cycle is removed; instead the panel asks the
  native window to re-assert focus (`setFocus`) on the activation repair,
  which re-arms the responder at the AppKit level while DOM focus stays a
  plain `focus()`.

## v0.4.13 — 2026-07-23 — First-Click Terminal Input

- **First-click terminal input fix.** On macOS the window-activating
  first-mouse click DOM-focused the terminal textarea, but WKWebView never
  attached the native key first responder, so the terminal looked focused yet
  dropped every keystroke until a second focus cycle. The focus handle now
  supports a reattach mode that cycles blur→focus to re-arm the responder
  (never mid-IME, deferred past an active pointer gesture), and window
  activation repairs a click-focused terminal even on the first-ever
  activation instead of bailing on unseeded restore state. Also fixed: first
  clicks on terminal chrome are no longer swallowed while the app is inactive,
  the post-activation TUI mouse grace ends with the activating gesture instead
  of eating fast double-clicks, and a failed visibility send no longer caches
  as delivered (which could freeze a session's output until refocus).
- **Activation repair fixes from adversarial review.** The reattach cycle's
  synthetic blur no longer resets the click chain (double-click word selection
  after an activating click survives), one activation runs the repair exactly
  once (the view-level net yields to the panel), the repair targets the pane
  the click actually landed on instead of a stale focused-tab ref, a late
  native activation no longer re-arms the TUI mouse grace after the activating
  gesture ended, and failed visibility sends retry on a paced nonce instead of
  waiting for the next layout change.

## v0.4.12 — 2026-07-23 — Graph Workbench V5

- **Adaptive graph workspace.** The graph shell measures its own width and
  switches tiers: wide (≥1280, Filters + Workbench docked with drag-resize),
  standard (920–1279, Filters as overlay), compact (<920, mutually exclusive
  overlays). Docked visibility and widths persist in `MaruSettings.graph.panels`.
- **Settings V2 with a single derive pipeline.** `GraphSettingsV2` adds
  per-source filter profiles (domains/types/relations/community, generated/
  unresolved visibility, min-visible-neighbors k-core pruning — replacing the
  old scope toggle and min-degree), display settings (arrows, label density,
  node/edge scale), panel state, and working saved views, with V1→V2
  migration. `src/lib/graph/derive.ts` is the one pure pipeline behind the
  canvas, insights, pathfinding, and export, with paused-filter reporting so
  stale persisted selections never silently blank the graph.
- **Untyped notes are authored content.** Notes without a frontmatter `type`
  stay visible by default; only configured `generatedPatterns` paths count as
  generated.
- **Hardened renderer.** Explicit state machine
  (loading / layout-running / ready / gpu-recovery / fallback / fatal),
  zero-size mount gating, ResizeObserver-driven resize without camera moves,
  camera-fit rules, pins synced to ForceAtlas2's native `fixed` attribute,
  layout-worker error isolation, and disk-cache position validation.
- **Canonical Local navigation and truthful visibility.** Neighborhood handoff
  now carries source + workspace owner + relative path instead of a
  collision-prone filename stem. Local focus survives facet, relation,
  neighbor, and search filtering; every canvas edge, Inspector view, insight,
  path, and export consumes the same derived visibility contract.
- **Workbench, combobox, display controls.** Radix-tabbed Insights/Details
  workbench with 6-row previews and via/score evidence on hidden-link
  candidates; a ranked search combobox over the filtered graph;
  arrows/label-density/scale controls hot-applied without rebuilds;
  per-relation edge colors; production ★ favorite markers; and saved-view
  create/apply/delete controls for source, mode, Local target, filters, and
  display settings.
- **Real-Sigma e2e.** The fake DOM test overlay is replaced by a dev-only
  `window.__maruGraph` bridge driving the actual WebGL renderer
  (`e2e/graph.spec.ts`), plus a shell-geometry regression suite
  (`e2e/graph-shell.spec.ts`) covering the right-docked-terminal zero-size
  canvas bug. `pnpm test:e2e:graph` and `pnpm bench:graph` scripts added.

- **Graph fixes from adversarial review.** Path-highlight reducers precompute
  their overlay sets once per highlight change instead of rebuilding a
  path-sized set per node on every Sigma refresh (seconds of frozen canvas on
  long paths at 10k nodes); canonical Local targets with an unknown owner
  match on relative path alone, so "View in graph" resolves against
  owner-stamped scanner entries; the derivation pipeline splits into a stable
  analysis stage and a transient search stage, so typing in search no longer
  restarts the insights worker with a full graph clone per keystroke; the
  filtered-empty "Reset filters" action also clears the search query; and the
  insights worker logs failures instead of silently showing empty sections.

## v0.4.11 — 2026-07-23 — Terminal Hardening + Scheduled Jobs

- **Scheduled jobs registry (launchd).** Jobs are declared as data in
  `<work>/.maru/jobs.json` and managed by Maru: per-workspace launchd labels
  (`com.maru.job.<id>.<hash>`), hand-rendered plists with safety gates, a
  System → Jobs tab, and a `maru jobs` CLI. First consumer is the daily mail
  digest, replacing its script-owned LaunchAgent.
- **Jobs launchd-semantics fixes from adversarial review.** Stop now boots the
  service out as well as disabling it, so a stopped schedule actually stops
  firing; Start re-bootstraps after enabling instead of only flipping the
  disabled flag; Install enables before bootstrap so reinstalling a previously
  stopped job no longer fails, and installing a disabled job no longer leaves
  its schedule loaded. `StartInterval` is omitted when no recovery interval is
  declared (launchd rejects 0), flag and URL arguments pass through without
  workspace-path mangling, and jobs.json now rejects duplicate ids and
  out-of-range schedules.
- **cmux-class terminal interaction hardening.** The integrated terminal now
  accepts the first macOS click, mounts before launch requests, restores actual
  textarea focus across pane/app transitions, and queues early input without
  dropping the first keystroke. PTY output moved from global events and React
  frame state to ordered per-session Channels with generation/sequence guards,
  two-frame credit, hidden-session suspension, compact palette frames, and
  imperative canvas patches. Alacritty now owns scrollback-aware selection and
  copy semantics for soft wraps and wide CJK cells; drag selection is
  animation-frame coalesced, supports edge auto-scroll, and exposes a terminal
  Copy/Paste/Select All/Find/Clear menu.
- **Terminal streaming and lifecycle fixes from adversarial review.** The frame
  emitter no longer loses a condvar wakeup, which could park an idle session
  and leave the last chunk of output unrendered (or strand the pump thread on
  shutdown); pending damage now drains past the credit window when a session
  stops, so the tail of a command's output survives. Sessions unregister on
  kill and on child exit without waiting for a PTY reader that a surviving
  grandchild holds open. PTY and model resize are atomic against the parser,
  bracketed-paste payloads can no longer smuggle their own terminator, the
  input pump fails closed instead of delivering later batches past a dropped
  one, buffered frames are acknowledged so backpressure cannot deadlock,
  unapplied frames force a real resync, launch no longer steals focus from a
  rename or search field, and clipboard copies respect soft wraps.
## v0.4.10 — 2026-07-22 — Unified Scratchpad

- **One Scratchpad pane for memos, ideation, and AI temp files.** The right
  pane replaces the legacy memo tool with a unified view over Git-tracked
  `scratchpad/ideation/` and `scratchpad/memos/` plus ignored
  `scratchpad/temp/` AI artifacts, grouped by collection, ideation stage, and
  temp provider, with search, Markdown preview, autosave, and localStorage
  draft recovery.
- **Contained, revision-checked storage.** Every Scratchpad command validates
  the primary private workspace, rejects traversal and symlinks, publishes
  through canonicalized parents pinned immediately before atomic writes
  (`persist_noclobber` for creates), and requires the current content hash
  for saves, renames, stage transitions, deletes, and temp cleanup; deletes
  and cleanup go through the system Trash.
- **Ideation lifecycle.** Seed → developing → proposal → archive transitions
  (with archive → seed revival) move single files or whole slug directories
  without overwriting, verifying every published asset before removing the
  source.
- **Legacy memo migration.** `.maru/memos/` migrates into
  `scratchpad/memos/` by claiming each file into a per-run staging directory
  first, hash-verifying the copy, and leaving concurrent recreations
  untouched; failures keep their recovery copy and are reported.
- **AI runtime routing.** Maru terminal, agent, and skill subprocesses now
  receive `MARU_SCRATCHPAD`, `MARU_TEMP`, and `CLAUDE_CODE_TMPDIR` resolved
  from the owning private workspace; routing fails closed when the workspace
  registry is unreadable and requires the active private workspace to be
  registered as private.
- **Graph/catalog hygiene.** Ideation stays graph-visible while scratchpad
  memos and temp are excluded from the workspace catalog and graph scans,
  honoring relocated roots and renamed collections from
  `workspace.config.yaml` (skills-bootstrap copy included).
- **Watcher-driven refresh.** A generation-tokened filesystem watcher
  debounces Scratchpad changes into UI refreshes that never clobber in-flight
  edits: stale async reads, out-of-order refreshes, and dirty buffers all
  surface a conflict banner (reload / overwrite / save-copy) instead of
  silently replacing content.

## v0.4.9 — 2026-07-22 — Report Pattern Studio

- **Diagram mode becomes a data-driven report editor.** A new schema v8 adds
  typed `ReportDataset` variants (matrix, hierarchy, timeline, flow, network,
  scorecard) with `PatternView` projections where the dataset is
  authoritative; v7 documents migrate forward on read, with a one-time v7
  backup (`.maru/diagrams/backups/`) taken before the first v8 save and
  unknown future versions rejected rather than down-converted.
- **Typed tables on canvas.** A matrix model with stable row/column/cell ids,
  row/col spans, multi-level headers, group/subtotal rows, per-cell styles,
  and semantic column tags. Fast editing: double-click/F2, Enter/Escape, Tab
  and arrow navigation, range selection, drag resize, merge/split, row/column
  insert/delete with confirmation, one undo entry per gesture, Korean IME
  guards, and free/A4/16:9 page frames (limits: 200 rows / 50 cols / 5,000
  rendered cells).
- **Pattern library + workspace presets.** A searchable Pattern Gallery (16
  report patterns plus the 11 classic templates) with new-document / insert /
  convert-selected flows, favorites and recents, and data-only presets under
  `.maru/diagram-patterns/`. Same-family conversions switch live-linked views
  without copying the dataset; cross-family conversions use a semantic
  field-mapping preview and never mutate the source.
- **Codecs + import/export.** A codec registry with declared fidelity
  (lossless / structural / visual) drives clipboard import (HTML table → TSV →
  Markdown, the Excel/Word/HWP paste path), file import (csv/tsv/md/html/json/
  cmd.json/mmd and Maru-SVG with embedded canonical JSON), structured export,
  and Copy PNG/SVG/table/Markdown.
- **Insert/Update in report.** Renders a hash-named SVG + 2x PNG into
  `attachments/diagrams/<doc-id>/` (guarded atomic Rust command) and splices a
  managed `<!-- maru-diagram:v1 -->` block through the revision-checked
  document save; idempotent updates, conflicts leave the previous asset and
  document untouched. Also fixes pre-existing defects: `body`/`bullets` now
  render (KPI values, SWOT bullets, Kanban items were invisible), exports no
  longer leak selection chrome or drop off-viewport nodes, and the
  auto-snapshot debounce works. Post-review hardening: report-asset paths are
  Windows-safe and ASCII-allowlisted, exported SVG colors are whitelisted
  against markup injection, managed-block JSON escapes the comment terminator,
  hostile paste spans are clamped, a failed v7 backup aborts the save, and
  copy/paste/duplicate of a linked table clones its dataset instead of
  aliasing the original.

## v0.4.8 — 2026-07-22 — Today surface + HTML editing

- **Today: a daily operating surface.** The Tasks mode is now presented as
  **Today** (the existing list/calendar lives on under **All Tasks**) with
  three stages: Prepare (Yesterday Review, Brain Dump, normalized captures,
  Top 3, capacity/sleep cards), Execute (Top 3, flexible queue, fixed
  events, always-visible Done Today), and Review. A Rust logical-day model
  (03:30 boundary, tz-aware capacity with a 480-minute focus cap and 21:30
  sleep guard) drives atomic per-day state with revisions/Undo, a daily
  journal projection that preserves hand-written text, and idempotent
  rollover that seeds Yesterday Review without touching task status. AI may
  plan and replan (validated, reversible) but completion, cancellation,
  deletion, Google Task creation, and calendar publication stay explicit
  user actions, with a durable crash-safe Google Tasks outbox. Post-review
  hardening: crash-safe completion ordering, multi-day-gap rollover,
  logical-day event attribution, per-workspace write locks, and calendar
  publish that cannot clobber concurrent edits.
- **Safe WYSIWYG HTML editing.** `.html`/`.htm` documents open in a Visual
  (sandboxed-iframe contenteditable), Source, or Preview mode, routed away
  from the Markdown pipeline. The document shell, frontmatter, and head are
  preserved byte-for-byte; opening Visual without editing leaves the source
  identical. Scripts never execute (sandbox without `allow-scripts`, plus
  script/handler stripping and an injected CSP). Post-review hardening:
  documents with unpreservable body markup redirect to Source instead of
  silently dropping it, pasted HTML is sanitized, relative asset URLs are
  confined to the document directory, the asset-loading IPC refuses to
  expose the workspace root or `.maru` secrets and re-asserts symlink
  containment, rename preserves the HTML extension, and save returns a
  revision conflict instead of recreating an externally deleted file.

## v0.4.7 — 2026-07-18 — completeness hardening

- **Update + close safety.** The startup update check no longer downloads,
  installs, and relaunches on its own: updates surface as an actionable
  toast (install → "Relaunch now"), and relaunch/window close now confirm
  before discarding unsaved editor drafts. The Rust `CloseRequested`
  handler that force-destroyed windows ahead of the JS close guards was
  removed, so the settings-flush and dirty-draft guards actually run.
- **ko/en parity restored + enforced.** Catalog, Inbox, Settings
  (secrets/migration/inbox channels), approval dialog + prompts, git
  badge, calendar, and editor/graph/diagram strings moved into the central
  dictionary (~200 new keys per locale). Template-based new documents no
  longer bake a Korean placeholder into the body under the en locale. New
  `scripts/lint-i18n.mjs` (`pnpm lint:i18n`, wired into `make verify` and
  CI) fails on key-parity drift and hardcoded UI strings in `src/**/*.tsx`.
- **Hub submit queue is real.** `hub_submit_gate` now POSTs immediately
  when the Hub is enabled (durable-queue fallback on failure), the new
  `hub_queue_drain` command retries queued submits FIFO with
  `retry_count`/`last_error` tracking, and the Catalog footer surfaces
  queue depth with a retry action. Public-mode submits additionally run
  the real-name blocklist.
- **Marketplace manifest enforcement.** Cloned skill sources carrying a
  `maru.source.json` manifest are schema-validated on install and rolled
  back on failure. The `signed` flag remains a metadata check (non-empty
  signature string), not cryptographic verification.
- **Dead surface cleanup.** Wired the Korean date parser into Tasks
  natural scheduling (live parse preview in the dialog + authoritative
  RFC3339 datetime in the skill prompt); removed `default_vault_path`,
  `save_maru_skills`, the manual `export_record_*`/`export_manifest_load`
  commands (superseded by `export_dispatch`), the never-consumed
  `tasks.hooks.autoVaultExtract` setting, and dead TS wrappers.
- Tests: hub queue/drain, marketplace manifest rollback, ops_catalog
  query/drilldown unit tests, CatalogPane component test.

## v0.4.6 — 2026-07-13 — OTA skills bundle channel

- Skills now deploy independently of app releases: merging `skills/**` to
  main publishes a signed immutable bundle (minisign, Tauri updater key) to
  the fixed `skills-channel` prerelease, and the app verifies and applies it
  atomically at launch when local skills are clean and runtime-compatible.
  Editing skills no longer rebuilds or re-releases the binary.
- New bundle machinery in `skill_host`: durable bundle state with pristine
  baselines (`~/.maru/skills/_bundles/`), transaction-journaled swap with
  crash recovery and rollback, downgrade blocking, dirty-edit gate, env-hash
  gate with `--repair-env`, and removed-skill cleanup limited to provably
  Maru-owned symlinks. Builtin dirty detection and reconcile `--discard` now
  baseline against the active bundle instead of the embedded snapshot.
- New surfaces: `maru skills update --check|--apply [--repair-env] [--json]`,
  Skills pane bundle status/actions, launch auto-update with security-error
  surfacing, `skills://updated` live refresh.
- Packaging/CI: `make skills-verify` / `make skills-package`,
  `release-skills.yml` (main-only, step-scoped secrets, immutable assets,
  metadata-last upload), app release workflow gated to `v*` tags, and CI
  change classification so skill-only pushes skip the app toolchain.
- Hardened per two Codex cross-review rounds + adversarial pass: concurrent
  apply race, zip traversal/symlink/decompression-budget/unlisted-file
  rejection, case-fold and NFC filename collisions, Windows reserved names,
  archive-name/revision binding, fresh-install registry seeding.
- Share-outbox skill: staged files can auto-send via Telegram (#79).

## v0.4.5 — 2026-07-12 — App-wide CSS repair

- Fixed elements rendering at browser defaults because their classes had no
  CSS rule: the graph relation dialog's rows and buttons (renamed onto the
  shared dialog/button system), the app-wide `.muted` utility (~28 uses),
  the lazy-mode and editor Suspense fallbacks, writing-guideline spacing,
  and run-log long-token wrapping.
- Settings window repairs (found by an independent Codex audit): the
  secret-editor dialog title rendered at browser-default 24px; the
  no-workspace empty states (settings and tasks) were unstyled; the Tasks
  display settings lacked their 3-column grid; an inert inline-heading grid
  rule; and three undefined CSS variables silently dropping declarations
  (`--panel-muted`, `--success`, inline `--maru-muted`), which had left
  Telegram panels transparent and secrets ok-states colorless.
- Diagram status/export chips now theme correctly in dark mode via
  `--maru-ok/warn/danger-*` tokens.
- Cross-review regressions fixed: checkbox rows no longer stack (selector
  precedence), heading guards use zero-specificity `:where()`, and the
  terminal's intentionally fixed dark palette is documented.

## v0.4.4 — 2026-07-12 — Graph noise filter

- Auto-generated files (lint reports, work logs, summaries) no longer clutter
  the graph: notes without a frontmatter `type` and notes matching the
  configurable `noisePatterns` list (default `reports/`, `log.md`) are hidden
  by default, restorable via a new "show generated/untyped notes" toggle. The
  hidden `unknown` type chip and stale type selections are handled so the
  graph never silently empties.
- The minimum-connections control moved to the top of the filter panel and
  gained a direct number input alongside the slider; its default threshold
  rose to 1 (stored settings keep their value).
- Node sizes shrank (radius cap 20 to 12) for denser, Obsidian-like reading.
- Cross-reviewed with Codex; focus-target visibility, stale type selections,
  and number-input clearing were fixed from its findings.

## v0.4.3 — 2026-07-12 — Toolbar hotfix

- Fixed the graph toolbar's scope toggle (전체/연결됨) overflowing its box:
  the text button reused the 26px icon-button square, so CJK labels wrapped
  one character per line and broke the toolbar layout. The button now sizes
  to its text and never wraps; the source dropdown is pinned against flex
  collapse at narrow widths.

## v0.4.2 — 2026-07-12 — Graph UI refresh (Obsidian-benchmark) + business-unit lifecycle Tree C

**Graph UI refresh**, benchmarking Obsidian's graph view:

- All canvas colors (labels, node borders, edges, dim states, ghost fill,
  export backgrounds) now derive from the app's theme tokens; the graph
  follows dark mode live, including the legend/filter/inspector swatches.
- Added two 12-color, CVD-validated community palettes (light/dark, stable
  slot order across themes).
- Replaced binary label-threshold popping with a zoom-linked fade (custom
  Sigma drawers) and added a hover-grow affordance.
- Removed community hulls entirely (`feat!`); communities are now
  Obsidian-style color groups keyed by the legend. Stored `showHulls`
  settings are silently dropped.
- Quieter, theme-derived edge weights.
- Unified panel/toolbar typography on one type scale with tabular numerals.
- Fixed a pre-existing accessibility bug where the graph's screen-reader
  selection live region had no CSS rule and rendered visibly over the canvas.

**Business-unit lifecycle (Tree C alignment):**

- Aligned the `business-unit-lifecycle` skill template with the workspace
  Tree C grammar: proposal-first scaffold (dropped empty 01-05 scaffolds),
  `_inbox` renamed to `_incoming`, added a bare `06-proposal` README.
- Single-sourced `YEAR_LEAVES` and fixed two contract mismatches
  (`external-dispatch` -> `official-documents`; dropped stray
  `02-admin-approvals` leaves).
- `new_business_unit.py` gained `--with <category>` activation and
  `--profile cycle`; added `graduate_unit.py`, emitting a
  `migrate_tree.py`-compatible manifest for cycle -> L3 graduation.

## v0.4.1 — 2026-07-11 — Graph V4 hotfix

- Fixed the Sigma node/edge reducers to merge over the incoming display data
  instead of replacing it. The bare-patch returns dropped node `x`/`y`, so the
  Sigma constructor threw on every mount and v0.4.0 silently fell back to the
  static renderer; the WebGL pipeline, ForceAtlas2 layout (community hulls),
  and PNG/SVG export never initialized.
- Renderer init failures are now logged and the container is cleared, so a
  failed constructor can't leave dead canvases stacked above the fallback
  swallowing pointer events.
- e2e hardening: the DOM overlay is the only `.graph-node` surface while
  active, stretches to the full canvas, and settings fallbacks write to the
  workPath-namespaced key; the multi-select Files drag uses synthesized drag
  events so virtualized row recycling can't shift the drag source mid-gesture.

## v0.4.0 — 2026-07-11 — Graph V4 (WebGL) + skills sync

- Replaced the SVG/d3-force hot path with lazy-loaded Sigma WebGL,
  Graphology `MultiDirectedGraph`, and a Barnes-Hut ForceAtlas2 worker.
- Filters and search now use visibility reducers without topology rebuilds or
  relayout; knowledge/workspace/all-file sources, connected/all scopes, and
  local depth/direction controls were added.
- Added layout cache v2, fingerprinted workspace cache v3, workspace watcher
  refresh, nested-workspace ownership enforcement, revision conflicts, atomic
  writes, and unique managed snapshots.
- Moved graph insight computation to a worker and added weighted hidden-link
  recommendations with reviewed typed/reciprocal relationship writes.
- Split non-default modes and BlockNote into lazy chunks, reduced initial JS
  from about 1,051KB to about 311KB gzip, deferred editor statistics, and
  hydrated only the visible startup tabs.
- Fixed native graph/comms/tasks settings persistence and the multi-selection
  drag payload race. Removed an embedded NUL byte from this changelog.
- Added `maru skills sync --check|--apply --tools claude,codex`, five source
  ownership classes (bundled, owned catalog, imported, external-managed,
  tool-native; the last two inventory-only), and a strictly read-only `maru
  doctor`; hardened manifest/import path traversal and symlink handling.

## v0.3.3 — 2026-07-09

**Graph mode V3** — visualization, speed, usability, connectivity, utility:

- Performance: imperative rendering pipeline — React owns structure, the DOM
  owns geometry (node transforms + edge endpoints written via `setAttribute`
  from worker frames, rAF-coalesced). Hover is O(neighbors) via a container
  class + `classList` (no reconciliation); child subtrees memoized so pan/zoom
  touches only the container transform; `buildAdjacency` memoized per model.
- Usability: persisted graph settings (`MaruSettings.graph` — view / filters /
  search-mode / hulls), search-as-filter toggle, node right-click context menu,
  and an `open-graph` command-palette action.
- Connectivity: Favorites integration (★ marker + context-menu / inspector
  toggle, shared with the Explorer) and insight → action (copy `[[wikilink]]` /
  open source note on hidden-link rows).
- Visualization: collapsible color legend (doubles as a filter) and translucent
  per-community convex-hull areas.
- Utility: PNG / SVG export of the current view (computed-style inlining +
  `getBBox` viewBox), with a Tauri save dialog and browser-download fallback.

## v0.3.2 — 2026-07-08

**Graph mode V2** (PR #67) — reworked for speed, a refined UI, and ideation:

- Performance: one reused layout worker (was terminate + recreate + full
  relayout on every filter change), per-id warm-start, epoch-gated frames, and
  a disk layout cache (`.maru/cache/graph-layout.json`). Memoized SVG
  node/edge children so pan/zoom only updates the container transform.
- UI: real design-token toolbar / filter panel / right-pane inspector + insight
  tabs; click selects, double-click opens, ctrl/⌘-wheel zooms.
- Insight/ideation (`src/lib/graph/insights.ts`): hidden-link candidates,
  surprising cross-community connections, community bridges, orphan/stale
  notes, and shortest-path finding.

**Explorer Favorites** (PR #68) — pin files and folders from the Documents /
Files context menus. Stored per-workspace in `.maru/workspace-state.json` with
path-safe normalization; missing-target handling and ko/en labels.

## v0.3.1 — 2026-07-08

- CI: `make verify` (typecheck + vitest + cargo test + build) now runs on every
  pull request and push to `main`.
- fix(vault): coerce non-string YAML frontmatter keys to JSON-safe strings so
  the document list no longer renders empty on template-placeholder frontmatter.
- docs: README rebuilt for the v0.3.0 state (Phase 8, 11 modes, rename); new
  graph/diagram/studio mode references and this changelog.

## v0.3.0 — 2026-07-08

**M0: Anchor → Maru full rename** (`feat!`). App id `com.anchor.app → com.maru.app`
(bundle `kr.maru.desktop`), dirs `~/.anchor → ~/.maru`, CLI `anchor → maru`,
Homebrew tap tokens. One-time on-disk migration with a back-compat symlink;
`.maruignore` preferred with `.anchorignore` read fallback. All three version
manifests (`package.json`, `tauri.conf.json`, `Cargo.toml`) → 0.3.0.

**Phase 8 — Vault knowledge graph** (shipped ahead of the linear W-plan):

- **8a — read-only graph mode** (PR #61): new `graph` mode, dual-source
  GraphModel (live `VaultEntry.links` + `<vault>/reports/vault-graph.json`
  community overlay, graceful degrade), `vault_graph_read` command, d3-force
  layout worker, GraphCanvas with viewport culling, filter/search/hover, and a
  NeighborhoodPane "그래프에서 보기" button.
- **8b — managed vault writes** (PR #62): `write_policy: "managed"`,
  `vault_guard` schema gate (`validate_managed_write` + `vault_validate_note`),
  EditorPane validation strip + OutlinePane frontmatter form, snapshot-before-write.
- **8c — graph-driven authoring** (PR #63): NewDocumentDialog neighbor panel,
  unresolved-wikilink → create-note, decision-chain timeline lanes.
- Fix: `model.ts` literal NUL byte → `` escape (PR #64).

**Skills / knowledge graph**:

- `build-graph.py --work-root` — 2-layer workspace knowledge graph builder.
- `md2docx`: Mermaid flowchart → native docx diagram + per-list numbering instances.
- Align `vault-lint` / `inbox-intake` / `inbox-process` with the English naming policy.

## v0.2.36–v0.2.40 — 2026-06-28 → 07-02 · HWP engine migration

- **Migrate HWP tooling from `hwp-toolkit` (Python) to `hwp-cli` (Rust).** Drop
  the bundled Java/JRE — HWPX generation is delegated to `hwp-cli` (#57).
- `md2docx` skill (markdown → docx) added alongside the hwp-cli engine (#56).
- HWPX `add-rows` / `fill-table` verbs for form table growth (#58).
- Templateless HWPX generation applies a default public-document (table-centric)
  style; reconcile the skill to the upstream hwp-cli interface.
- Fix: meetings display English `YYMMDD-meeting-<slug>` notes; align writer template.
- Folder-placement routing + `business-unit-lifecycle` Tree B (v2).

## v0.2.25–v0.2.35 — 2026-06-01 → 06-12 · Sites, terminal, comms

- **Sites mode** — left-rail site switcher with an embedded native browser pane (#55).
- **Terminal**: Rust-native `alacritty_terminal` renderer (#48); direct paste,
  focus restore, warp-level selection, ⌘K clear (#54); multi-task sidebar +
  active-item context for CLI agents (#47).
- **Comms**: multichannel comms-processing settings (#49).
- **Tasks**: edit task details, preserve provider PATH (#53).
- **Inbox**: batch review & confirm flow for `inbox-process` (#46).
- **Meetings**: transcript & auto-summary intake for the `meeting-notes` skill (#45).
- **Outline**: compact outline, vault backlinks, scoped ⌘A (#44).
- **Skills**: symlink/copy install choice, sync-all, install-mode UI (#43); manage
  workspace secrets under the app dir.
- Fix: prune oversized Tauri debug artifacts; file context-menu viewport/portal fixes.

## v0.2.13–v0.2.24 — 2026-05-24 → 05-31 · Diagram, HWPX engine, Codex peer

- **Diagram mode** scaffold — concept-map editor Phase 0 (#32), later hardened
  through Phase 7 (see [docs/diagram.md](docs/diagram.md)).
- **HWPX**: robust lxml editing engine + reference-form workflow, with section
  property guards and engine-review hardening.
- **Agents**: Codex as a first-class headless peer + revived 5-role loop (#40).
- **Context enrichment** (Phase 2): bidirectional linkage across `meeting-notes`
  / `task-management` / `inbox-process` / `vault-*` (#39).
- **Files**: in-app binary viewer tab (#34); Files list view with mtime sort +
  right-pane filter (#33).
- Layout: move document-types pane to the right; fix card title clip (#31).
- Fix: terminal hover-selection regression (#37), suppress mouse tracking (#35).

## v0.2.0–v0.2.11 — 2026-05-04 → 05-15 · Phase 3–4 backbone, shell

- **Phase 3 (M1 Operations Catalog + M7 Hub read)**: `ops_catalog` + `hub_client`
  scaffolds → real indexing + Catalog mode (W3), fs watcher + Hub HTTP fetch +
  drilldown (W4), Hub Library client + template-aware new doc (W5), Writing
  Guideline sidebar (W6).
- **Phase 4 (M4 Export + M2 Studio)**: export pipeline W8 scaffold → W9 manifest
  transitions + validate → W10 run-bundles-from-manifest dispatch; Hub frontmatter
  prefill in `create_document` (W7); Document Studio multi-step wizard (W11, #24);
  HWP field map + 개조식 inline lint (W12, #25).
- **Skills SSOT**: `skill_host` tier enforcement; `business-unit-lifecycle` skill (#19);
  expose Node runtime to skill runs.
- **Shell**: split panes + side utilities, resizable panes, file context menu,
  memo autosave; native update checks; Meetings app mode + skill review workbench.
- Fixes: macOS bundle signing / notarization gating, terminal launch + window
  close, file-queue drag drops, DMG detach before bundling.

## v0.1.0 — 2026-05-04 · Phases 0–2 foundation (as Anchor)

- **Phase 0 — Hardening**: frontmatter byte-identity safety, multi-vault registry,
  ko/en i18n.
- **Phase 0.5 — UI polish**: topbar, outline, command palette, real markdown preview.
- **Phase 1A — Killer-feature MVP**: wikilink autocomplete + navigation,
  neighborhood pane, frontmatter inspector; robust doc-row selection.
- **Phase 1B — Rich editor / git**: git status badge + commit-from-app (changed
  files, per-file diff, syntax color, focus auto-refresh); multi-tab keybinds
  (⌘1..⌘8, ⌘W). Symlink lexical containment; active-vault desync recovery.
- **Phase 2 — Inbox + AI**: backend-first inbox (polling, watcher, Korean date
  parser, Claude CLI bridge, tolerant-JSON classifier); InboxPane wired to the
  watcher + classifier; Gmail section via the `gws` CLI; workspace system mode;
  configurable inbox path + source filter; workspace switching.
