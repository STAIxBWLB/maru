# Maru

Maru is a local-first desktop workspace for Korean knowledge and document
operations. It combines a React 19 and TypeScript interface with a Tauri 2 Rust
core, and treats the filesystem as the source of truth.

The current product release is **v1.1.41, Right Note**. Releases
before v0.3.0 shipped under the name Anchor; v0.3.0 completed the application
identifier and on-disk migration to Maru.

## Current Status

| Area | State | Evidence |
|------|-------|----------|
| Product release | v1.1.41 | Signed desktop bundles for macOS, Windows, and Linux; the standalone CLI ships for macOS only |
| Planning milestone | v1.1 Felt Quality and Native Proof, closed | Closed 2026-09-27: phases 6-11 (56 plans), audit `tech_debt` with the debt accepted |
| Application shell | Complete | 16 production modes; 19 lazy mode adapters including supporting and flag-gated surfaces; `MainApp` held to 15 `useState` and 24 `useEffect` calls |
| Verification | Passing | Typecheck, ESLint, unit tests, Rust fmt/clippy, E2E, build, and bundle budgets |
| Typed IPC | ERR-06 closed | Every conflict-emitting command preserves `{ code, message }`; recursive source guard active |
| Main-thread isolation | PERF-01/02 closed | Phase 08 baseline classified 388 production commands: 379 isolated off the UI thread, 9 kept on it for main-thread affinity; Phase 08 baseline native load proof keeps loaded p95 at 2ms with the negative control at 4789ms |
| Delivery tracking | agent-hub | Spec issues, hub board tasks and release trains since 2026-11-13 (#598); GSD milestones v1.0 and v1.1 are archived |

The GSD milestone archive, audit, retrospective, and summary stay read-only under
`.planning/milestones/`, `.planning/RETROSPECTIVE.md`, and
`.planning/reports/`.

## Core Principles

- **Filesystem authoritative:** notes, tasks, drafts, evidence, and diagrams
  remain usable without Maru. Caches are disposable.
- **Local-first writes:** ordinary editing happens inside user-owned workspace
  folders. Cloud or Hub writes require an explicit supported path and approval.
- **Byte-stable documents:** a frontmatter field edit preserves unrelated keys,
  comments, order, quoting, and document body bytes.
- **Fail-closed mutation:** revision checks, workspace ownership, write policy,
  path containment, and managed-write validation run again in Rust.
- **Inspectable automation:** AI work is suggestion-first. Protected writes use
  approval staging and durable audit events.
- **Korean document fidelity:** HWPX, DOCX, PDF, Korean filenames, Korean IME,
  and public-document writing workflows are first-class concerns.

Rule SSOTs for the working environment live at:

```text
~/workspace/work/_meta/rules/
  frontmatter-schema.md
  document-lifecycle.md
  hub-contract.md
  evidence-policy.md
```

## Work Surfaces

Settings opens as an overlay and is not counted as an app mode. Diagram and
Graph are enabled by default; E2E Flow is flag-gated.

The rail opens six workspaces and the App Hub. Multi-mode workspaces show tabs
and remember the last selected member. Saved start modes and existing mode
shortcuts still address the same mode ids. Use the rail’s right-pane controls
or Alt-click a mode tab to open it in the right workbench.

| Workspace | Mode | Korean label | Purpose |
|-----------|------|--------------|---------|
| Today · 오늘 | `review` | 검토 대기 | Open pending Inbox items, drafts, meeting sources, and failed jobs or runs |
| Today · 오늘 | `today` | 오늘 | Prepare, execute, review, capacity, calendar selection, and explicit sync with attention counts and recent documents |
| Intake · 수신 | `inbox` | 인박스 | Drop, pending, processed, provider, classification, approval, and processing flows |
| Intake · 수신 | `meetings` | 회의록 | Plaud and external meeting-note review, transcript references, meeting review, and follow-through |
| Intake · 수신 | `comms` | 메시지 | Per-channel ingestion console for Gmail, Outlook, Telegram, and KakaoTalk |
| Work · 업무 | `tasks` | 태스크 | File-backed task list, calendar, detail editing, status changes, and AI runs |
| Work · 업무 | `catalog` | 프로젝트 | Project tasks, deadlines, meetings, documents, and local approval and evidence signals |
| Documents · 문서 | `pkm` | 문서 | Markdown and HTML document tree, multi-tab editor, outline, references, and utility rail |
| Documents · 문서 | `files` | 파일 | Finder-style folders, direct children, previews, editing, and safe file operations |
| Documents · 문서 | `scratchpad` | 스크래치패드 | Durable memos and disposable result files with Rich, Source, and Preview editing |
| Documents · 문서 | `drafts` | 아이디어 | Idea lifecycle, implementation drafts, promotion, and recurring automation |
| Official Documents · 공문서 | `studio` | 스튜디오 | Seven-step document authoring, template, guideline, HWP field, export, and package flow |
| Knowledge · 지식 | `graph` | 그래프 | WebGL vault/workspace graph, neighborhoods, saved views, and read-only relationship browsing |
| Knowledge · 지식 | `diagram` | 다이어그램 | Concept maps, report patterns, templates, history, and managed report assets |
| App Hub · 앱 허브 | `sites` | 사이트 | Site switcher and embedded native browser surface |
| Development | `e2e` | E2E 플로우 | Hidden end-to-end flow console for development and verification |

## Install

The desktop application and standalone CLI are separate artifacts. The desktop
application ships signed bundles for macOS, Windows, and Linux; the published
standalone CLI artifact is macOS-only, and the commands below install it from
the macOS Homebrew tap.

```bash
# Desktop application only
brew install --cask staixbwlb/cask/maru-workspace

# Standalone CLI only; installs the executable as `maru`
brew install staixbwlb/cask/maru-cli

maru --version
```

Homebrew 6 refuses short names from an untrusted tap; installing by the full
name trusts that item. The cask installs `Maru.app` and does not create a CLI symlink. The desktop app
uses signed Tauri updater metadata from GitHub Releases. Homebrew installations
can also be upgraded explicitly:

```bash
brew upgrade --cask maru-workspace
brew upgrade maru-cli
```

## Architecture

```text
+---------------------------------------------------------------+
| Tauri WebView: React 19 + TypeScript                          |
|                                                               |
| 16 production modes + supporting lazy surfaces                |
| BlockNote / CodeMirror / DOMPurify / Radix UI                 |
| Sigma WebGL / Graphology / diagram canvas / terminal canvas   |
+-------------------------------+-------------------------------+
                                | Tauri IPC
+-------------------------------v-------------------------------+
| Rust core                                                     |
|                                                               |
| workspace scan + cache       document + frontmatter           |
| inbox + provider bridges     today + tasks + launchd jobs        |
| terminal PTY + screen model  graph + diagram + Studio         |
| skill host + agent host      Hub client + export pipeline     |
| write policy + approval      atomic files + revision guards   |
| worker-isolated commands     path-transaction admission       |
+---------------+-------------------------------+---------------+
                | stdio                         | fixed argv
+---------------v--------------+  +-------------v---------------+
| Local MCP sidecar (Node)     |  | External CLIs and askill skills |
| Read-first workspace tools   |  | Claude/Codex/Kimi/Kiro/hwp  |
+------------------------------+  +-----------------------------+
```

### Module Boundaries

- Rust owns workspace filesystem access, cache, git operations, frontmatter,
  provider bridges, terminal sessions, Office AI workflow orchestration, agent execution,
  catalog, Studio, export, Diagram, Graph storage, and write enforcement.
- `src/lib/` owns frontend domain logic and module stores.
- React components own rendering, editors, user interaction, graph layout, and
  diagram canvas behavior. They do not bypass Rust write guards.
- `src/lib/` does not import components, except for documented type-only legacy
  boundaries. Nothing imports `src/App.tsx`.
- Shared UI state follows keyed module-store plus `useSyncExternalStore`
  patterns. No additional global state library or provider tree is used.
- Production commands never block the UI/shared async worker thread:
  ISOLATED commands run on awaited `spawn_blocking` workers and
  native-window commands stay UI-bound, and every filesystem mutation passes
  shared path-transaction admission before taking domain locks. The
  363-command inventory, worker-boundary, and admission evidence are gated by
  `check-command-isolation` in `make verify`.
- Diagram's File > Renders keeps immutable engine HTML plus receipts in the
  workspace, verifies artifact hashes before exact-file grants, and uses an
  opaque-origin sandbox for the viewer. Static SVG/PNG remain export copies.

## Capability Highlights

### Documents and Files

- Markdown uses Rich, Source, and sanitized Preview modes.
- HTML uses Visual, Source, and sandboxed Preview modes. Scripts, event
  handlers, forms, frames, meta refresh, network resources, and paths outside
  the owning workspace are blocked in the runtime clone and never written back.
- Documents support read, save, create, version, rename, move, duplicate, and
  system-Trash operations with optimistic concurrency.
- Deleting a document opens a review of every file it would move to the system
  Trash: the source, plus, when chosen, derived files (export bundle, version
  snapshots, Studio outputs) and Maru metadata (Binder, Studio, kg-cache) that
  record a link to it. A plan that changed since review deletes nothing.
- Files presents folders, direct children, search, binary previews, shared
  document drafts, multi-selection, keyboard control, and collision-safe file
  operations.
- Rename and move use `.maru/rename-txn/` staging with recovery on the next
  scan. Operations never overwrite an existing target.

### Korean Document Operations

- Document Studio guides source selection, template and guideline choice,
  section editing, HWP fields, export, and package freeze.
- HWP fields, form fill, the inline HWPX preview, and HWPX structure checks
  run through released `hwp` 1.3.0 or newer. Native template publication
  fails closed on malformed fill reports, unmatched fields, or validation
  failure.
- The lower-level `hwped_*` engine bridge supports read, render, edit, compose,
  validate, and capabilities with `hwp` 0.8.7 or newer. Newer engines also
  support [Paper inspection, figure builds, blind review and PDF/HWP export](docs/hwp-editor.md#paper-and-export).
- Export manifests bind source hashes to DOCX, HWPX, and PDF outputs and record
  partial failures instead of reporting silent success.
- The gaejosik linter supports Korean public-document style during authoring.

### Evidence, Drafts, and Knowledge

- Plaud and other externally generated meeting notes enter a mandatory source
  review before meeting-note generation. The review preserves the imported
  original, supports participant and meeting-context correction, shows a
  side-by-side original-versus-corrected diff with aligned rows and shared scrolling, and records explicit version reasons and
  acknowledged uncertainties. A transcript is optional evidence, read-only by default;
  Maru does not connect to the Plaud API in this workflow.

- Evidence Binder stores schema-v2 state under
  `<workspace>/.maru/binder/<doc-id>.json`, uses full binary SHA-256 identity,
  revision-checked atomic mutations, explicit targets, local verification, and
  submission selection.
- Drafts use `$MARU_DRAFTS` plus `.maru/drafts/index.json`; promotion is
  approval-gated and freezes a baseline for Gap analysis.
- Diagram documents live at `diagrams/*.cmd.json`; report assets live under
  `attachments/diagrams/<docId>/`; pattern presets live in
  `.maru/diagram-patterns/`.
- Graph uses the shared vault-mem-ui client. Registered vaults load paged
  vmem snapshots and confirm links through the vmem worker. Workspace and
  offline graphs use read-only scanner projections. See [Graph](docs/graph.md).

### Sites and Local Agent Console

Sites loads ordinary HTTP(S) entries in native top-level child webviews, with
no remote IPC grants. Application command dispatch centrally requires both
the first-party `main` label and an allowed current native webview URL:
`tauri://localhost` or `http://tauri.localhost`, or the configured development
server origin in debug builds only. Other callers receive the same refusal.
Caller-supplied headers are not authentication. This checks the current top-level
webview document, not requesting subframe origins. Tauri 2.12.5 requests
main-frame-only IPC initialization on macOS/WKWebView and Linux/WebKitGTK;
Windows/WebView2 applies initialization scripts to every frame
([platform notes](https://docs.rs/tauri/2.12.5/tauri/webview/struct.WebviewWindowBuilder.html#method.initialization_script)). Maru keeps
configurable HTTP(S) content outside the main webview: the Kakao relay console
opens explicitly in the system browser with its initial theme query, browser
cookies and independent window lifetime. Live theme postMessages are not used.
Plugin permissions normally use Tauri capabilities and origin checks, with
Tauri's internal channel-fetch path exempt from that gate; its pending data is
scoped to the owning webview in the upgraded framework.
JavaScript-bound application channel payloads, including terminal frames, use a
recipient-bound inline callback/index envelope. Each payload rechecks the bound
view's first-party label and native URL. Formatting or dispatch failures are
consumed with content-free diagnostics, without selecting the fallback transport.
Channel ordering and end notifications retain their framework contract. Other
framework-managed command-response paths remain separate from this channel policy.
H1/H2 URL entries and manual URL opening need no launcher. Sites refuses
Tauri-localhost subdomains and the configured app development origin in debug
builds, while ordinary localhost/loopback sites remain available.
The `~/.maru/sites.json` v2 registry stores static URL, resident loopback and
managed launcher connections. The two legacy Agent Console launch spellings
migrate to a resident entry when loaded. Saving and refreshing the registry
never starts or installs a tool.

Import external UIs to preview family tools and scan workspace sites and
companions. Re-importing a provider updates the existing entry. Pin entries
to open them from the command palette, use Prod/Dev to switch a site with
both URLs, and choose Maru, the system browser, or Safari for direct URLs.

Agent Console checks the resident `http://127.0.0.1:8790/healthz` endpoint with
a 300 ms deadline and no redirects or proxies. A 204 opens the panel directly.
If the resident server is unavailable, Maru starts its own console and reuses
that origin across panels once the browser has exchanged its one-time ticket.
Maru retires the cached origin 59 minutes after launch, ahead of the one-hour
session expiry. A failed exchange also retires the cached origin. A subsequent
open starts a new console and leaves the previous process to its idle shutdown.
The fixed launcher presets also cover Agent Hub in all-workspace or selected
workspace mode and the standalone Vault Memory UI. Inventory and launch verify
package and executable identity through the owning dot-family, ahub-upgrade
or Bun-global installation before executing fixed arguments.

Owned servers report one bounded JSON readiness line with the child PID.
Agent Hub reports a bounded JSON ticket and exits successfully. Maru probes
the literal-loopback origin without following redirects or consuming the ticket.
Launcher-resolved single-use URLs stay in browser state and are not automatically
written to Sites; bookmark and Copy URL actions also refuse launcher-derived URLs
even after their bookmark association is detached. New tabs carry that privacy
flag from creation. Open completion is tracked with the webview session so a
pane remounted after a mode switch receives the result; failed relaunches
restore the previous page using the current visibility intent.
The launched server owns its normal idle shutdown. Closing its tab does not stop
a successfully launched server; on Unix it may also outlive Maru until its idle
shutdown. Failed or cancelled startup terminates only its owned child tree, and
tab cancellation fences stale opens.
Maru does not change console plugin grants, note writers or task policy.

### Family tool inventory

Family tools inventory covers ahub, amem, vmem, vmem-ui, acon, ares, adec,
arev, atex and askill. Refresh reads bounded npm metadata, checks the active
tool's package identity and reads `manifest --json` where the tool publishes
that contract. The inventory reports resident Agent Console availability and
proposes panel shortcuts from bounded, permission-checked plugin manifests.
Discovery reads the API version and tool ID without loading plugin code.
Absent, installed, stale and unavailable states are distinct. An offline registry
leaves a verified tool installed with a latest-version-unknown detail; it does
not mark the executable broken. Shadowed Bun duplicates are reported separately.
External installs are labelled
and never executed or overwritten by this inventory.

Installation/update ownership remains with dotfiles or the existing installer
(`docs/BOUNDARIES.md`). `dot ai family install <id> --version <version>` and
`ahub upgrade --to <version>` lines are terminal handoffs,
not executable UI actions. Refresh and selection never install, deploy, restart
hubs/MCP sessions, change grants/frozen tasks or write notes. Rollback belongs to
[dotfiles#319](https://github.com/STAIxBWLB/dotfiles/issues/319) and the owning
installer. A verified dot-family previous-version link enables the owning
`dot ai rollback <id>` handoff. Maru provides command handoffs only and makes no rollback or
package/data/settings restoration claim. Installation failure recovery belongs
to that installer.

An explicit Agent Console action can enqueue the Sites launcher.
Native integration fixtures cover selection and that handoff with a synthetic
console; compiling them is separate from executing WKWebView/Origin/CSP/session
checks. The inventory is portable Rust/TypeScript; native runtime proof and
platform-specific package/runtime availability must be verified separately on
macOS, Linux and Windows. No local native build is implied by a passing web test.

### Terminal and AI Runtimes

- The terminal uses `portable-pty` and `alacritty_terminal`, streams ordered
  generation-tagged frames, limits frames in flight, and requires a current
  generation-bearing handle for every session command.
- Terminal and Graph share a persistent bottom/right panel with independent
  themes and remembered layout.
- Claude Code, Codex, Kimi, and Kiro are first-class runtimes. Each named agent
  binds a skill, runtime, permission mode, and optional schedule.
- Maru shares the **atask 0.3.0** workspace lock for task edits. Unix writers
  lock the existing `.maru/` directory. Other platforms open `.maru/atask.lock`
  for reading and writing without truncating or replacing it. Use an initialized
  workspace with a real state directory and a filesystem that supports local
  locks. Synced copies on different machines do not share a lock.
  The lock covers the default and configured Tasks roots even before any
  completion policy is recorded. Renaming, moving or trashing a folder
  that contains a task root in Files also takes the lock.
  Writers compare the displayed note's whole-file SHA-256 under the lock.
  When another task already uses a bucket filename, the row records the
  next free name, such as `task-2.md`. A changed, moved or deleted note
  or a destination that changed after the scan returns `task_conflict`.
  Refresh Tasks, check the current note and make a new edit.
  Completing a note that is done and in the archive, or undoing one that is
  neither done nor cancelled, returns `task_state_conflict` and writes nothing.
  Completing a note whose completion from the web still waits for **Apply web
  changes** returns `task_web_change_waiting`, so its time from the web stays;
  `task_web_change_unreadable` says that a change from the web cannot be read. It
  may be such a completion, also when it seems to name another task, so it has to
  be repaired or removed first.
  A completion that stopped before the move can run again, and so can an undo of
  an archived note; if the undo of a note in another folder stops there, move the
  note in its details. An archived active note that still has `done` or
  `completedAt` is not a stopped undo. A web
  receipt is exempt, because the web has already marked its note as done.
  A pending edit never acquires a newer revision automatically.
  Provider calls run outside the lock. Write-back takes it again and checks
  the record, path and note before attaching provider IDs. Maru alone handles
  web receipts and human approval of protected completions.
  Task and calendar write-back preserve unrelated edits made during a provider call. A changed
  task identity, status or provider binding requires reconciliation.
  - If Google may have created a task or event but Maru cannot tell, it holds
    the outbox row and never sends the insert again. A request counts as not
    created only with proof: gws could not start, there was no connection, or
    Google answered with a structured 4xx other than 408. Look for the item in
    Google Tasks or Calendar, and create it there if it is missing. Then write
    its ID into the note as `googleTaskId` or `calendarEventId` (or
    `calendar_event_id`), beside the `googleTaskInsert` or `calendarEventInsert`
    line of that request, and choose **Refresh all** in **Today > Sync status**.
    The ID alone does not end the hold. If
    the line is gone, copy it from the message of the held request into that one
    note. Later requests for the note wait.
    Before each insert Maru writes the ID of the outbox record into the note as
    `googleTaskInsert` or `calendarEventInsert`, so the hold follows a note that
    is renamed, moved or copied within `tasks/`, `calendar/` or the top folder of
    an insert record. Maru removes the line once the item is made, or once the
    request ends without one. If a note that may have the line cannot be read
    then, the request stays, names it and tries again. After Google refused an
    insert, the line stays, and the request is sent again only from the note with
    that line. If no note has it, a task request waits until you put it back; an
    event request ends, and the next calendar sync plans the event again.
    A task request that was never sent waits when the note at its path has another
    title: add its line to the note it belongs to, or remove the record it names.
    If Maru cannot write the line, it sends nothing and names the note.
  - Before each call Maru reads the notes in `tasks/` and `calendar/` again. An
    update sends the text or event that the note has now, and a completion, reopen,
    update or delete that the note no longer asks for ends without a call. A
    completion or reopen that the note still asks for is sent even when Google may
    already have it; a second one changes nothing there. An undo queues a reopen
    when the completion was sent, is being sent, or may be in a file of
    `.maru/today/outbox/` that cannot be read. A request whose note is
    unreadable or ambiguous waits, names the note and says what to do; so does a
    task request whose note is missing. A delete whose note is gone is sent. A
    delete waits while its note has the request line of an event insert with an
    unknown result. While a file in `.maru/today/outbox/`
    cannot be read, a new item, an event delete and a request whose note has an ID
    but no list or calendar wait and name that file. **Today > Sync status**
    names each such file with the reason and the next step.
    An event insert or update whose note is gone ends
    without a call, and the next calendar sync plans what is left. Two notes with the same ID or request line are ambiguous,
    also when they say the same: remove it from the copy. Maru does not change a
    note in the trash, so a request line there waits for you as well. A new ID and its list or calendar go only into the
    note with the request line, also when that note moved during the call. If
    Google does not have the item of an update (404 or 410), the update waits,
    the note stays as it is and Maru makes no new item. If the item is in another
    list or calendar, write that one into the note as `googleTaskListId` or
    `calendarId`. If it is gone and you want a new one, take `googleTaskId` or
    `calendarEventId` out of the note: a later calendar sync makes the event, and
    a task needs to be saved again. Then retry the request if it is held. A failed insert from an older
    version that may have reached Google is held as well.
  - A calendar sync shows each note that waits for an earlier request and each
    request that failed or was held in this run, with the reason. It sends
    calendar requests only. A task request, its first try as well as a later one,
    waits in **Today > Sync status** until you send it there.
    `maru calendar-sync` exits with 1 when a request failed or was held in this
    run, and when an error such as a missing gws stopped the sending, with and
    without `--json`. Once the sending starts, the JSON result is printed in every
    such case; an error before that prints no result. The error is
    on standard error. The JSON no longer has `taskFailed` and `taskBlocked`,
    because a calendar sync sends no task request. A request held since an earlier run does not
    change the exit code; a note that waits for one counts as pending.
  - Today asks Rust which note each item in the plan, in the list from yesterday
    and under completed today means, and shows the title of that note before you
    complete it or undo it. When the note is missing or not certain, the item says
    why and its button is off: put the note back, change a `taskId` that two notes
    share, or open the note in **Tasks**. In the list from yesterday you can still
    keep such an item for later, and take one whose note is missing off the list.
    One whose note is not certain gets no place in the plan, which may have it already,
    and Top 3 offers no task whose `taskId` another note has too.
    One decision runs there at a time, and a new automatic plan keeps what you
    put into Top 3 or the flexible queue.
    When the notes cannot be read, the last answer stays with the reason and a
    button to read again.
  - Each control in **Today > Sync status** sends only its own requests.
    **Retry** sends the request on that row. **Refresh all** first lists every
    waiting request and what will happen to it. It sends nothing until you
    confirm, and then only what it listed. **Apply web changes** puts the web
    changes into the notes and the plan, then lists the requests of these
    changes and asks in the same way. If you cancel, the changes stay and the
    requests wait for **Refresh all**. A change that was applied before sends
    nothing again. A request that may already be in
    Google stays held and does not stop the others. A request that Maru holds
    before the call keeps its record, and only the listed requests are checked
    for an interrupted send. Opening Today or a sync checks all of them, and so
    does **Apply web changes** when it changes the plan, because it opens Today
    again. If gws is missing, a request that needs it keeps its state; one that
    its note already settles is finished without it. The section shows why each
    request was not sent or failed, also when an error stopped the run. It keeps
    that answer for the workspace until its next run, also when you leave Today
    or change the workspace, and says so when it cannot read the requests. Only
    one run at a time goes out for a workspace.
  - Another Maru process, such as `maru calendar-sync` beside the app, leaves a
    request alone while it is being sent. For this, each process locks a file in
    `~/.maru/send-locks/`, one per workspace. If Maru cannot use that file, it
    sends nothing and leaves an interrupted request as it is, and says why.
    Today shows that reason as well when you open it.
    Run each process with the same home folder (`HOME` on macOS and Linux, your
    user profile on Windows), and do not rename or move the workspace folder
    while a request is being sent: a process with another home or folder name
    locks another file and does not see that request.
  - An event published from the day plan does not use this lock. It is not sent
    again either while its result is unknown. Maru records it
    in `.maru/today/<day>.inserts.json` before the call. The plan item shows
    "Check Google Calendar" until you press "I checked, clear this". Taking the
    item out of the queue does not remove what Maru recorded. An event
    whose item left the plan is listed with the same button. If that file is
    unreadable, publishing stops and names it. Check Google Calendar before
    you delete it.
- Maru shares the **achan filing lock** for inbox items and receipt rows
  (`docs/filing-lock.md` in agent-channels). Accept, reject and trash take
  `achan.lock` in the state directory of the inbox with `inbox/filing_lock.rs`:
  inside the path transaction that reserves it, before the first read that a
  decision uses, until the last write is synced. A busy lock changes nothing and
  returns `inbox_busy`. The Files pane and the document editor do not take it.
  A folder of items that overlaps the state directory or the ledger is refused
  (`filing_lock::apart`): call it for every folder that items are listed in or
  moved between, and never sort single state files out of a list.
- Web actions are applied explicitly on one desktop per workspace. Each receipt
  ID is bound to its contents, excluding the local retry marker. Before changing
  a note or queuing an operation, Maru writes the expected note revisions,
  destination and outbox fingerprint under `.maru/today/web-actions/`. A matching
  result can finish acknowledgement in `applied.jsonl` without repeating the
  effect. If the first atomic write fails, Maru clears its unchanged intent
  so the receipt can be retried. The outbox cannot send a web operation until
  it is acknowledged. A ledger read error blocks only dependent operations.
  The drain reports the reason by outbox ID in `unfinished`.
  An older ledger row needs its matching archived receipt to prove a
  replay. For each new receipt, Maru scans every archived receipt under
  `shared/web/task-actions/applied/` while holding the workspace lock. Larger
  archives can make CLI writers wait longer. One unreadable archived receipt
  holds all subsequent new web actions in that workspace, even for unrelated
  IDs. Restore or repair the damaged receipt before retrying.
  - After a failed note save, use **Today > Sync status > Apply web changes**
    again. If the original note is unchanged, the destination is clear and
    the matching outbox row is provably unsent, Maru replaces the unfinished
    attempt under the workspace lock. Normal desktop approval still applies.
    This also handles older pending receipts without an intent. An exact
    queued upsert or a proven archived completion needs only acknowledgement.
    Recovery works from local evidence.
  - For a remaining hold, find the receipt ID and blocking evidence in the
    apply result. Compare `shared/web/task-actions/pending/` and `applied/`
    with the source note, archive destination, `.maru/today/outbox/` and
    `.maru/today/web-actions/`. Preserve a copy of any newer work. Restore
    missing or damaged evidence from a verified backup or Git history only
    after confirming it belongs to that receipt, then apply again. Resolve
    outstanding task claims and approvals through the desktop. If delivery
    or the correct version is still uncertain, keep the hold and ask the
    workspace owner to reconcile it. Never delete a row or intent, clear the
    ledger or change the expected blob to force a retry.
- Task execution ownership is opt-in on existing CLI/structured invocation metadata:
  `taskExecution: {requestId, taskPath, sourceRevision, tasksRoot?}`. The revision is
  the task document revision read before admission; `tasksRoot` defaults to `tasks`.
  Admission assigns a stable `taskId` through managed frontmatter and records a
  generation-bound run receipt under `.maru/task-execution/`. Reusing a request ID
  returns its recorded run without spawning again. A bounded history retains 100
  earlier requests; reaching the bound refuses another generation instead of
  forgetting an old request and spawning it again. Results validate the current
  source revision; claim updates and release require the full task/run/generation
  token. Completion never marks the Markdown task Done automatically. Task moves
  retain the ID, and renamed files are resolved by that ID. Source changes and terminal/archived
  tasks prevent result adoption. Recovery holds live or unverified native owners
  for review, never elapsed-time takeover.
  Task details can additionally require completion evidence (#429). Only the
  person's main app window changes `maruCompletionRequired` and its policy
  revision through managed frontmatter. An opted task uses Background or
  Structured execution, explicitly applies its artifact proposal, then requests
  an independent review and a fresh person confirmation before Done/Archive.
  Review never finalizes automatically, and acceptance cannot be remembered.
  `.maru/task-completion/` retains the exact claim generation, source/artifact
  hashes, apply readback, reviewer verdict and consumed acceptance. Drift requires
  a new review. Restart repairs only effects already proven on disk; it never
  replays an approval or provider call. If accepted Done bytes remain at the
  original path before Archive publication, readback offers an explicit finish
  action only after verifying the consumed approval and unchanged intent,
  evidence and destination. It resumes that fixed move without another task
  write, snapshot or confirmation; reading evidence does not move the note.
  Admission and recovery use the same complete-apply and current-review
  eligibility; a finished creator's exit result remains in the receipt.
  The current identity boundary is the
  effective CLI provider recorded by the backend, not a caller's actor/name or
  an attestation of a model account. Every provider used by the creator is
  excluded from independent review, including a new run under that provider.
  Tasks without this requirement retain ordinary manual Done behavior.
  Policy scope retains its recorded/claim tasks root, otherwise `tasks`; the
  opt-in operation accepts `tasksRoot` for an explicit custom root. Guards use
  the Tasks parser and bucket defaults, including Markdown case and physical
  aliases. Disable the requirement before moving a bound task out of its task
  buckets. A private append-only scope index is published before policy effects;
  directory moves unrelated to task scopes or staying in a bucket avoid a tree
  scan, while affected moves check opted-in notes before moving any sibling.
  A Markdown format exit cannot detach reserved policy or a known policy
  identity. Completion approval decisions also require the native main webview
  and window; ordinary approval kinds retain their existing window behavior.
  The Tasks UI forwards its configured root to policy and tracked execution.
  Ordinary invocations and task mutations do not create task identities, claim
  layouts or per-task claim locks. Request IDs are scoped to each task.
  Source-independent cleanup/reviewed release remains available after a legacy
  writer overwrites or moves the note. For a recovered task mission, an
  explicit `stop_ai_mission` performs reviewed conditional release after positive
  native death proof. It never signals recovered PIDs or releases uncertain
  ownership. Exact request replay remains read-only after edits or completion.
  Cross-process document/frontmatter, task-field, Today and web-action writers to
  an opted-in note take that task's existing claim lock before their path lease,
  in the order workspace lock, claim lock, path lease, Today work lock,
  event append lock. The
  web-actions batch locks the claims its pending receipts touch in ascending task
  id before its lease, and a claim it cannot lock rejects only that receipt, with
  its cause and next step, while the rest of the batch applies. A guarded write
  that changes the note's revision, task identity, archive state or terminal
  status moves an Active claim to NeedsReview, so a source edit between the final
  check and a process spawn no longer races. Trashing a note (`trash_document`)
  still takes only its path lease and consults no claim; that limit remains
  outside this contract.
- Adaptive runtime policy is opt-in under Settings > AI (`ai.adaptivePolicy`).
  Each invocation asks `dot ai policy resolve --json` for an eligible runtime,
  model, reasoning effort, and native automatic-review permission. Missing or
  invalid policy fails visibly; it never falls back to permission bypass.
  Claude and Codex with verified subscription authentication can execute this
  policy; DGX execution is excluded until endpoint and auth binding is verified.
  Kimi and Kiro remain available for
  existing manually configured runs. Legacy schedules and the commit-message
  API retain their selected runtime and do not inherit adaptive policy automatically. Explicit plan mode
  retains native restrictions on task-file writes; it is not a blanket guarantee
  that every remote MCP operation is read-only. The authorized memory/vault
  lookup and record exceptions receive exact no-confirmation rules, subject to
  higher-level native mode restrictions and explicit deny rules. No other remote
  write permission is added.
  Runtime decisions are reported in invocation metadata and chat diagnostics.
  Structured roles freeze the complete initial configuration and stop on drift.
  Chat permits at most two configuration changes per task, then stops on another
  change; explicit selections freeze the recorded configuration. New turns resolve
  again using capped transcript replay, not native session resume. Maru does
  not automatically replay failed actions or change providers after a rejection.
  Explicitly authorized amem and vmem lookup/record tools receive
  exact native approval rules from resolved `knowledge_approvals`: amem is the
  plain `amem` MCP server and vmem the plain `vmem` server. Their grant lists
  come from the installed release's `manifest --json` (read once per process)
  under the dotfiles rule: a published name is granted only if the frozen list
  (nine `amem_*` tools, 21 `vmem_*` tools from vmem 0.1.0) has it, or the
  manifest marks it `readOnly: true` and its name has no delete, forget, move,
  purge or remove verb. Without a manifest the frozen list applies. Unknown
  servers, tools, deletion, and move grants are rejected. claude-mem and
  obsidian (mcpvault) grants were retired: old server/tool names are rejected
  with a reason naming the replacement (amem or vmem), never silently mapped,
  and a frozen task that recorded one is refused the same way. Knowledge approval
  scope is part of the frozen task fingerprint. A runtime switch must retain
  every previously available memory/vault tool or stop before launch, even when
  switch budget remains. Vault writes remain vmem-owned; Maru managed writes still use `vault_guard`.
  Native configuration remains owned by dotfiles; Maru only constructs argv.
- Provider probes and real integrations have bounded output, timeout,
  cancellation, and stale-request handling. The real-binary integration smoke
  remains separate from hermetic `make verify`.

### Skills and Workspace Sync

- Proposal apply approvals bind the canonical workspace target, proposal payload,
  source run, file revisions, and workspace policy revision. Rust recomputes the
  binding inside the write transaction; drift needs a new approval. Bound grants
  are single-use, terminal decisions are immutable, and remembered grants match
  the complete binding. Request, decision, consume, and effect outcome records
  live under `~/.maru/approvals/<canonical-workspace-sha256>/` as application-owned
  private metadata, independently of provider document capabilities. Restarting
  restores readable history without
  restoring authority. Failed durable consume blocks writes. An outcome audit
  failure after an effect reports uncertainty and must not cause automatic retry.

- Agent Skills owns skill installation and the shared helper environment. Maru
  resolves active skills read-only or runs a bounded `askill resolve` lookup.
- Settings > Jobs manages the external `dot` workspace sync service through its
  versioned JSON API. Maru uses fixed arguments, serializes mutations, and
  confirms destructive or secret-expanding actions.
- Workspace calendar jobs use local time. A missing or empty `daysOfWeek`
  keeps the daily schedule and its single launchd `StartCalendarInterval`
  dictionary. For weekly schedules, set `schema` to `2` in
  `.maru/jobs.json` and list unique `daysOfWeek` values from 0 (Sunday) to
  6 (Saturday). Launchd receives one `StartCalendarInterval` array entry per
  weekday.
  `recoveryMode: "repeat"` keeps the legacy `StartInterval` behavior;
  `recoveryMode: "missedFire"` keeps the calendar cadence and adds an interval
  guard that runs only when neither a successful run nor the install baseline
  covers the latest scheduled fire. For a weekly job, recovery looks back
  to the most recent scheduled weekday and skips nonexistent local times. The baseline is stored before launchd loads the
  jobs, and run state (including the effective Jobs > Start/Stop state) is kept
  under `.maru/jobs-state/`. Install sets the initial enabled state and Start
  or Stop changes it under a short state lock, separate from the lock held
  across a running child. Run now queues a one-shot request and returns after
  launchd kickstart; launchd retains control of stopping the child. Run now
  requires the installed service to be loaded and enabled, and bypasses scheduled
  fire dedup for that one request. The ledger attributes each success to the
  scheduled fire frozen at logical run admission, so a long run crossing
  the next scheduled fire cannot suppress it. Calendar and recovery
  invocations share a run lock and success ledger, so a recovered fire is not
  run again if launchd later coalesces its calendar event.
- Settings > Office AI & Automation uses launchd for agent schedules on macOS.
  Adding one requires `scheduler.add` approval. The job dispatches
  `maru agent run <agent-id> --work <path>` while the desktop app is closed.
  Legacy in-app schedules are migrated to jobs and kept in
  `.maru/schedules.json.migrated`. Scheduling requires macOS.
- Every installed job runs through the CLI wrapper, including Repeat jobs, with
  its existing schedule preserved. The wrapper durably records admission before
  spawning and records native owner/child creation identities and process exit
  separately from the success-fire ledger. Jobs shows the latest 100 receipts;
  recovery skips, deduplicated fires, and manual requests remain distinguishable.
  No verifier is configured by this feature, so verification is `notRequested`,
  including for exit 0. Interrupted runs with uncertain child ownership block
  another effect attempt; history reconciliation never replays a provider.

## Storage and Configuration

[`MARU_LAYOUT`](src-tauri/src/maru_dir.rs) lists the entries and ownership
for `~/.maru/` and `<workspace>/.maru/`. The workspace registry lives in the
application configuration directory. The generated workspace ignore block
tracks configuration and the two Markdown logs.

`<workspace>/.maru/settings.json` is a legacy migration input. Current
workspaces use global settings plus `workspace-state.json`.

Scratchpad structure:

```text
<work>/scratchpad/
  ideation/{seeds,developing,proposals,_archive}/
  memos/
  drafts/
  temp/{claude,codex,kimi,kiro,runtime}/
```

Only `temp/` is disposable. Ideation, memos, and drafts are durable and may be
Git-tracked. Cleanup is explicit and moves selected files to system Trash.

Public workspace configuration is registry-only in v1.1.0. Provider metadata
is non-secret, manually entered roles map to coarse capabilities, and filesystem
writability is probed again before granting direct writes. OAuth and live cloud
role checks are not implied by this metadata.

Meeting source review accepts pasted UTF-8 text and TXT/Markdown imports up to
2 MiB per source. Imported bytes are retained as immutable originals before any
editing; unsupported or undecodable files are rejected without lossy conversion.

## Safety Contracts

- `src-tauri/src/frontmatter/ops.rs` is the only allowed frontmatter write path.
  It refuses (`header_unsafe`) to change a header that is not valid YAML, or a
  property whose change would alter another one. Correct the header by hand first.
- `resolve_inside_vault` and shared containment helpers stay lexical. Deliberate
  symlinks inside a workspace remain supported.
- Managed writes pass `vault_guard::validate_managed_write`, create a snapshot,
  and use revision-checked atomic replacement. Note deletion remains MCP-only.
- Every conflict code the frontend can consume crosses as structured
  `IpcError`. New Rust modules are covered automatically by the ERR-06 guard.
- Error normalization accepts only known contract codes. Unknown or forged
  codes degrade to a plain `Error` and never satisfy recovery branches.
- Provider and subprocess commands use fixed argv rather than a shell whenever
  input can cross a trust boundary.
- The application has no default telemetry, Maru account, cloud-sync engine,
  multi-user CRDT, or autonomous-write default. Maru stores local surface-open
  counts in `<workspace>/.maru/usage/YYYY-MM.json`. Each file contains dates,
  surface IDs and counts. The usage directory excludes its files from Git
  by default. Maru does not send these counts over the network.
- Signed update metadata is mandatory. Unsigned or ad-hoc updater feeds are not
  accepted.

## Development

Requirements:

- Node.js 22 or newer
- pnpm 12.18 or newer
- Rust MSRV 1.90.0; `rust-toolchain.toml` pins the repository verification
  toolchain and the `wasm32-unknown-unknown` target used by semantic diagrams
- Platform libraries required by Tauri 2

Node is a development requirement only. The installed app runs diagram
validation, layout and SVG/PNG rendering on the built-in diagram engine, so
users need no `node` binary for diagram features.

Browser development, frontend builds and unit tests generate the ignored diagram
WASM assets through `pnpm engine:assets` before loading them. The first run
therefore requires the pinned Rust toolchain as well as Node; native outline
fonts and PNG rendering stay outside these browser assets.

Common commands:

```bash
pnpm install

# Browser development with mocked Tauri IPC
pnpm dev

# Native development
pnpm tauri:dev

# Focused frontend gates
pnpm typecheck
pnpm lint
pnpm lint:i18n
pnpm test
pnpm test:e2e
pnpm build

# Rust gates
make test-rust
make fmt-check
make clippy

# Complete hermetic verification
make verify

# Phase 08 evidence closure gate alone (363 production commands, PERF-01/PERF-02)
node scripts/check-command-isolation.mjs --all --expected-count 363

# Full verify plus release-only CLI and debug Tauri checks
make release-checks

# Complete local release gate
make release-preflight

# Real installed runtime smoke; not hermetic
make verify-integration
MARU_CLI_SMOKE_ROUNDTRIP=1 make verify-integration

# TypeScript + Rust coverage report; non-gating, not part of verify, needs
# cargo-llvm-cov and llvm-tools installed locally
make coverage

# Local MCP sidecar smoke
MARU_MCP_WORKSPACE="$PWD" node sidecars/maru-mcp/index.mjs
```

Office AI readiness:

```bash
cargo run --manifest-path src-tauri/Cargo.toml -p maru-cli --bin maru-cli -- --version
cargo run --manifest-path src-tauri/Cargo.toml -p maru-cli --bin maru-cli -- doctor --json
```

Agent Skills (`askill`) owns the generic skill catalog, selected skill
deployment, and shared helper environment. Maru's Agent Console · Skills is a
local read-only catalog view and dispatch surface. Maru resolves skills and the
helper environment read-only (or performs a bounded `askill resolve` lookup),
then applies workspace runtime policy and approval gates for Office AI runs.
Office workflows own prompt construction, review, and document effects. Drafts
promotion and Gap analysis remain Maru workspace features.

## Verification and CI

`make verify` checks that the documented atask release matches the lock
implementation even without a binary. To also test the real CLI, set
`ATASK_BIN` to the release executable after checking its artifact checksum.
From `src-tauri/`, run
`cargo test --lib atask_lock -- --nocapture --test-threads=2`. The test
checks the exact name and version from `atask manifest --json` and runs
both writer orders in disposable workspaces. Without `ATASK_BIN`, it reports
a skip for the release binary. The independent child-process tests still run.

`make verify` covers:

- four TypeScript projects: application, Node config, E2E, and scripts
- ESLint correctness rules with zero warnings
- release-version synchronization and static architecture guards
- shell size ceilings for `src/App.tsx` and `src/styles.css` (`make check-shell-size`);
  when a file shrinks, lower its ceiling in the same change
- main iframe sources restricted to srcDoc previews or traced local asset URLs
- frontend tests and Rust library tests
- rustfmt and clippy with warnings denied
- production frontend build and gzip bundle budgets, including the native-e2e
  ship-isolation scan of the produced bundle (D-10)
- the Phase 08 evidence closure gate (`check-command-isolation`): every
  registered production command carries final justified worker-boundary,
  mutation-admission and processing-caller evidence against the 363-command
  inventory (`node scripts/check-command-isolation.mjs --all --expected-count 363`).
  The current source manifest records 355 app handlers
  plus eight production plugin commands. Historical Phase 08 behavior evidence
  remains archival for retired entries; plugin invocation and compiled-capability
  MockRuntime results are recorded separately and do not certify native WebView transport.

The iframe source guard prevents accidental reintroduction, rather than
analyzing adversarial JavaScript. Its regressions cover factory aliases,
indirect calls and lexical asset bindings; computed or obfuscated access is
outside its guarantee. The relay's browser UI no longer needs an app-side
reachability probe, so its former event listener and outbound HTTP path are
removed.

On Windows, run Make with Git for Windows' Bash and Unix tools on `PATH`,
alongside Node, pnpm, and Cargo. For a native Windows GNU Make installation,
use `make verify "SHELL=C:/Program Files/Git/bin/bash.exe"` (and the same
override for `make test-e2e`). Tracked text checks out with LF via
`.gitattributes`; this preserves vendored pin hashes and Node shebang imports.
The Windows unit and browser test runners default to two workers to reduce
startup contention on hosts with many logical CPUs. Vitest's explicit
`--maxWorkers` and Playwright's `--workers` options still override that default.

Use workspace-relative paths such as `task_management.root: tasks` in shared
`workspace.config.yaml` files. A home-relative or absolute path from another
machine can resolve outside the selected workspace and is correctly rejected
by the containment guard.

Every pull request reports `ci-ok`, including docs-only changes. A lightweight
path/label decision selects verify and Playwright; native fixtures, IPC,
window/menu/webview, PTY and runtime/config changes (listed in
`native-e2e.yml`) or the `native-e2e` label additionally select the full native
suite through a reusable workflow. Other code PRs keep native compile coverage;
selected native PRs do not compile twice. `ci-ok` requires every selected job,
including the suite, and rejects failures, cancellations and unplanned skips.
SDK/toolchain/geometry-harness changes also select the reusable Linux/macOS/Windows
scene determinism matrix, required by `ci-ok`. It compares whole-scene geometry
and refusal diagnostics across Linux, macOS, Windows and the Linux WASM build,
including an unchanged re-layout check for every parity-corpus record and
three seeded 200-node stress scenes. The E3 SVG slice also compares both theme
hashes and artifact gates for all retained scenes, including refused layouts. Renderer
constraint parity and layout performance are separate E2 gates.
macOS PR jobs run only on ready PRs (#625): on a draft, the policy keeps the same
selection but marks it `macos_deferred`, so the native suite, the native compile
check and the macOS determinism legs (with the cross-platform comparisons that
need their receipts) are skipped while Linux, Windows and WASM legs still run, and
`ci-ok` fails with "macOS deferred". `gh pr ready` (the `ready_for_review` event)
starts a run with them; the `native-e2e` label overrides draft, and an unknown
draft state counts as ready. A deferred `ci-ok` never succeeds, so neither the
main-push dedup nor the release lookup, which both require a successful
conclusion, can reuse it. `main` and tag pushes always run macOS.
Version-changing PRs use `make release-checks`. Docs-only and `.planning/**`
changes skip builds; performance evidence JSON remains validation input. Native
label changes may reuse successful CI for the same SHA and tree, while unrelated labels
cannot replace or cancel the required check. Browser E2E runs on PRs and explicit manual CI dispatches, not main pushes.

A push to `main` may reuse the exact PR tree only when the successful PR run is
for the identical head SHA. Direct pushes, merge-tree differences, missing
checks, and API failures run the full suite.

CI E2E runs Chromium against Vite with mocked IPC. It does not prove WKWebView,
the native PTY, Korean IME behavior, macOS menus, signing, or notarization.
macOS-affecting changes require a real-app or release-artifact check.

Native fixture lifecycle and terminal readiness are documented in
[`docs/native-e2e.md`](docs/native-e2e.md#fixture-lifecycle-and-terminal-readiness).
Spec-owned roots/profiles are isolated at the launcher boundary; actual Mocha
setup hooks and final completion gates propagate fixture failures.

Coverage is measured by `make coverage` locally and by the `coverage` workflow
on every push to `main`. It never runs for pull requests and is not a required
check. Both HTML reports upload as the `coverage-report` artifact with 30-day
retention, and the per-language and per-crate totals table appears in the
run's Job Summary. There is no threshold, so a lower number never fails
anything.

`platform-build.yml` runs daily at 19:23 UTC and supports manual dispatch.
It builds production Tauri bundles on Windows (`windows-latest`) and macOS
(`macos-26`), one platform at a time, without signing, notarization or updater
artifacts. Scheduled runs build main's SHA from the schedule event and skip
packaging when that SHA is still main and already has a successful run of
this workflow. Manual dispatches validate the selected branch SHA; only
dispatches at the current main SHA reuse its successful receipt. A PR runs
these builds only when it changes `.github/workflows/platform-build.yml`,
building its head SHA. PRs cancel superseded runs in their own group;
scheduled/manual runs share a non-cancelling group. Bundles are discarded;
only failure logs upload, with three-day retention. This checks packaging
before release day and does not publish assets or replace signed release
validation.

The compiled CSP gate invokes the built host-native desktop binary with
`--print-compiled-csp`. This headless diagnostic reports the runtime-effective
CSP from the same generated Tauri Context used by startup (including `devCsp`
fallback when applicable), before plugins, services, or windows initialize.
The guard rejects absent or malformed policies, unsafe script directive
fallbacks, execution failures, and timeouts. Binary string layout and embedded
source JSON are not evidence of the effective policy.

Generated Rust executable test fixtures use
`src-tauri/src/test_support.rs::write_executable_fixture`, including rewrites,
with the existing script bytes and permission mode. On Unix the helper waits
for all inherited writable file descriptors to close before direct execution.
Linux can otherwise return `ETXTBSY` even after `fs::write` closes its own file:
a concurrent fork can retain a writable descriptor until exec. The test-only
lock handoff addresses fixture publication without changing production spawn
behavior or test assertions. Windows cannot execute a `#!` script, so the
helper also places a `<path>.exe` launcher beside it, which `Command::new(path)`
and PATH lookup resolve first. The launcher runs the script under its shebang
interpreter (Git for Windows `sh`/`bash`, or `node`), quotes every argument for
MSYS, and passes `\\?\C:\` paths in their equivalent `C:\` form. It is built once
per run with the toolchain's `rustc`. Fixtures that run a shell line directly
use `test_support::posix_shell()`, and fixture Git remotes and paths given to
Git use `test_support::git_local_path()`, because Git reads a verbatim path as
an SSH remote.

React dialog fixtures use `src/lib/testing/unmountReactRoot.ts` before removing
their fixture containers. Radix FocusScope defers disposal to a timer; awaiting
it inside the fixture's React act keeps CustomEvent construction in the same
jsdom realm. Closing that realm first can leak an invalid Event into the next
test file even when all assertions passed.

The command-isolation source guard also checks the production app-command and
channel-delivery routing hooks. Its mutation regressions cover removing either
hook. Native PTY output logs full-frame channel JSON parse and receiver-callback
timings, with payload size and dimensions; these samples exclude Rust preparation,
native dispatch, generated-script compilation and asynchronous paint.

## Release Process

Each minor release must state N-1 compatibility for wire, files, CLI and MCP
surfaces in its release notes and test against the latest published patch of
the previous minor line. Patch releases preserve that compatibility and do not
add an N-1 release-note line.

Skill catalog and helper environment releases are owned by `askill`.

Releases only increment the patch. The major and minor change only when the
owner opens a new release line, which is planned as an agent-hub release train;
until then releases stay on 1.1.x. There is one tag namespace and it belongs to
releases.

Version sources must remain synchronized:

```text
package.json
src-tauri/tauri.conf.json
src-tauri/Cargo.toml
src-tauri/maru-cli/Cargo.toml
src-tauri/Cargo.lock (maru and maru-cli package entries)
```

Release sequence:

1. Merge a version PR after release checks and Playwright E2E pass.
2. Verify exact-tree `main` CI.
3. Verify that CI and the `native-e2e` real-app suite passed on the release
   commit. Release Bundles enforces this in `prepare`: it admits the draft's
   immutable target SHA (the pending tag need not exist yet)
   and requires each workflow's latest eligible run (main/tag push or manual
   dispatch on that SHA) to be completed and successful. Eligible queued or
   running receipts are polled every 60 seconds for up to 50 minutes (the
   native job's 45-minute timeout plus queue/startup margin); prepare allows
   60 minutes overall. Missing receipts fail immediately, as does a workflow's
   latest non-success receipt when none of its eligible runs remain in flight.
   A wait deadline also blocks with the run URL. No older success or PR-only
   run can substitute. Checkouts are pinned to the verified SHA throughout the
   bundle pipeline. A successful CI decision that intentionally skipped
   duplicate full verification counts. Run the missing workflow on a branch
   or tag at that SHA, wait for success, then retry Release Bundles. An
   intentional native skip states its cause in the spec and links an upstream
   issue when applicable; opt-in environment-gated checks count as intentional
   skips.
4. Dispatch and pass Release Preflight.
5. Create an unpublished GitHub Release draft with pending tag exactly
   `v<package version>` and `--target` set to the full verified 40-character
   commit SHA: `gh release create "$TAG" --draft --target "$SHA"` (add title
   and release notes). Branch-name targets are refused. Do not publish it
   manually; the pending tag may not exist until finalization.
6. Dispatch `release-bundles.yml` with `tag=$TAG`. `prepare` finds the release
   through the paginated release list, pins its ID and target SHA, and applies
   the CI/native admission and five-surface version checks. macOS ARM, macOS
   Intel, Linux and Windows upload to that draft. Re-running the same draft
   replaces only matching asset names. No `release: published` trigger exists,
   so a manual publication cannot start a second build.
7. The single finalizer uploads `latest.json`, re-reads the draft by ID and
   verifies all 21 non-empty assets, SHA-256 metadata and the exact 11-platform
   manifest against its signatures. Only then does it publish the draft at
   the admitted target (creating the tag), then push the Homebrew update.
   Verify public installers, updater manifest/signatures and the tap; the tap
   lands after its own audit on `publish/maru-<tag>`.

The release workflow produces 20 platform assets, then a single finalizer
publishes `latest.json` for 11 updater platforms and updates Homebrew. A complete
release therefore has 21 non-empty assets. Platform jobs never race to write
the manifest. Metadata, signature reads and uploads use the admitted release
and asset IDs, so a tag lookup cannot select a different draft or public release.
Draft manifest dates use its creation time and remain stable across retries.

The Tauri action builds only, without a release ID or tag/upload target. Its
reported production bundle/signature paths are mapped to the existing release
names and sent through the checked draft uploader after the build. Each file
gets a fresh draft-ID/target assertion immediately before replacement/upload;
if the release became public during the build, that leg uploads nothing.
Missing pairs, duplicates, unknown file names and build-version mismatches
fail before the upload batch. The raw macOS `.app` directory is excluded only
when the complete signed archive pair is present. Finalize's 21-asset and
11-platform manifest contract remains the same.

For a private rehearsal, dispatch with `dry_run=true` against a throwaway
prerelease draft. Admission, version checks, builds, signing, upload and asset
verification still run; publication and every tap step are skipped. The draft
must never be published, even as a prerelease. Inspect the receipts and delete
the throwaway draft afterward, leaving public releases, tags and tap untouched.
A prerelease draft cannot enter the normal stable-publication path.

Published releases cannot be rebuilt through this workflow. If publication
succeeded but the tap push failed, recover only the tap using
`make homebrew-update-push RELEASE_TAG="$TAG" HOMEBREW_TAP_DIR="$TAP_DIR"`
against a clean tap checkout. The tap script refuses drafts/prereleases and
does not create an empty commit when its two rendered files already match.

Useful local checks:

```bash
make release-version-check
node scripts/check-release-version.mjs --tag v$(node -p "require('./package.json').version")
make macos-distribution-check
make macos-distribution-local-check
```

### macOS Signing and Notarization

Public macOS releases fail closed unless all signing secrets are configured:

```text
APPLE_CERTIFICATE
APPLE_CERTIFICATE_PASSWORD
KEYCHAIN_PASSWORD
APPLE_API_ISSUER_ID
APPLE_API_KEY
APPLE_API_KEY_ID
TAURI_SIGNING_PRIVATE_KEY
TAURI_SIGNING_PRIVATE_KEY_PASSWORD
```

Developer ID signing and Tauri updater signing are separate. The normal release
does not enable the browser-passkey provisioning overlay.

Notarization uses an App Store Connect API key. `APPLE_API_KEY` stores the
private `.p8` contents, as raw PEM or base64 PEM (wrapped lines are accepted).
The shared credential helper normalizes them, requires a
`-----BEGIN PRIVATE KEY-----` header and writes a mode-600 temporary file
without logging the material. A format refusal asks for
`gh secret set APPLE_API_KEY < AuthKey_<id>.p8` from the original key file.
The helper comes from the workflow revision, even when rebuilding an older tag.
Tauri receives that path as `APPLE_API_KEY_PATH`, the stored `APPLE_API_KEY_ID`
as its `APPLE_API_KEY` environment variable, and `APPLE_API_ISSUER_ID` as
`APPLE_API_ISSUER`, matching the
[Tauri API-key configuration](https://v2.tauri.app/distribute/sign/macos/).
The explicit DMG `notarytool submit` uses the same file, ID and issuer.
Cleanup runs even when a release step fails. The legacy
`APPLE_ID`/`APPLE_PASSWORD` secrets remain stored but are no longer used;
`APPLE_TEAM_ID` is no longer a release requirement (local opt-in passkey
provisioning still uses its team check).

Release Preflight includes a ten-minute `notarytool history` credential probe
on `macos-26`. It writes and removes its own restricted temporary key without
submitting an app. A successful probe proves authentication, not acceptance
of a release artifact; actual API-key notarization is verified at the next
release through submit, staple and Gatekeeper checks.

All macOS CI, native E2E, spike, nightly packaging, preflight and release jobs
use `macos-26`. The
[runner inventory](https://github.com/actions/runner-images/blob/main/images/macos/macos-26-arm64-Readme.md)
lists Xcode 26.6 and Rust tooling above Maru's 1.90 MSRV; Rust builds still use
the repository's pinned toolchain. Image-bearing Rust cache keys use the same
OS label, with separate Intel and Apple Silicon release caches. This pins the
OS image family, not its rolling tool updates.

Local Apple material belongs outside the repository:

```text
~/workspace/work/.maru/secrets/apple/
  DeveloperIDApplication.p12
  AuthKey_<APPLE_API_KEY_ID>.p8
  certificate-password
  api-issuer-id
  api-key-id             # optional
  keychain-password      # optional
```

After downloading release artifacts:

```bash
xcrun stapler validate Maru_*.dmg
spctl -a -vv -t open --context context:primary-signature Maru_*.dmg
codesign --verify --deep --strict --verbose=4 Maru.app
spctl -a -vv -t exec Maru.app
```

Homebrew verification:

```bash
make homebrew-audit
make homebrew-fetch
```

Both read the installed `staixbwlb/cask` tap and first trust only the
`maru-workspace` cask and `maru-cli` formula, which Homebrew 6 requires for
`audit` and `fetch`.

The explicit `make homebrew-update*` targets are recovery tools. The release
finalizer pushes the rendered cask and formula to `publish/maru-<tag>` in
`STAIxBWLB/homebrew-cask` after the manifest succeeds, never to tap `main`. The
tap audits that commit, then opens and merges its own PR.

## Roadmap

Since 2026-11-13 delivery is planned and tracked on agent-hub (#598): a GitHub
issue body is the spec, hub board tasks carry ownership, review and CI evidence,
and releases are hub release trains. The GSD v1.0 Structural Debt Paydown and
v1.1 Felt Quality and Native Proof milestones are complete and archived
read-only in `.planning/`. The long-range product plan remains in
[ROADMAP.md](ROADMAP.md); planned items there are not active commitments until
the owner opens a spec issue for them.

Milestone v1.1 promoted part of the carried-over backlog into requirements. The
remaining candidates are:

- ERR-05 closed-enum IPC construction
- Hub evidence index, approval/finalize, certification, and Deck Studio tracks

## Scope Boundaries

Maru v1.1.0 intentionally does not include:

- semantic or embedding search
- a Maru account or default telemetry
- a built-in cloud-sync engine
- mobile distribution
- iMessage or Slack ingestion
- multi-user collaboration, CRDT, or realtime editing
- PDF annotation or OCR
- a public skill marketplace server
- agent-autonomous edits as the default behavior
- unsigned updater feeds

## Documentation

- [CHANGELOG.md](CHANGELOG.md): release-by-release shipped changes
- [ROADMAP.md](ROADMAP.md): long-range product tracks
- [docs/agents.md](docs/agents.md): agents and runtime model
- [docs/diagram.md](docs/diagram.md): Diagram and report-pattern contracts
- [docs/graph.md](docs/graph.md): Graph storage, interaction, and write safety
- [docs/studio.md](docs/studio.md): Document Studio and native template flow
- [docs/hwp-editor.md](docs/hwp-editor.md): lower-level HWP engine bridge
- [docs/SSOT-TIERS.md](docs/SSOT-TIERS.md): skill ownership tiers
- [docs/BOUNDARIES.md](docs/BOUNDARIES.md): cross-repository ownership boundaries
- [docs/macos-passkeys.md](docs/macos-passkeys.md): opt-in passkey distribution runbook
- [.planning/reports/MILESTONE_SUMMARY-v1.0.md](.planning/reports/MILESTONE_SUMMARY-v1.0.md): completed structural milestone summary (archived GSD record)

## AGENTS.md background

Human-facing explanation. Agent instructions: [AGENTS.md](AGENTS.md).

### Change history

- 2026-12-04: The Maru layout guard checks that new storage paths have a table entry.

- 2026-12-01: Office workspace consolidation retired the legacy Skills and Hub registrations. The current isolation inventory verifies 360 production commands while retaining the original Phase 08 records for retired commands.

- 2026-11-15: Scratchpad migration recovery copies and Archify candidate files also crossed default-permission staging directories. Migration keeps its unique temp prefix and explicit keep lifecycle through the shared creator; Archify keeps its transaction-bound fixed job path through in-place private directory creation.

- 2026-11-15: Template inspection and fill staging now use the shared private-directory creator. Its optional prefix keeps the existing sibling names and parents while applying Unix 0700 at creation; the isolated umask test checks the actual fill factory.

- 2026-11-14: Completion evidence review found that lexical checks missed aliases into backend records, including another workspace. Separate status/path checks also disagreed with Tasks whitespace, Archive defaults, Markdown case and bucket interpretation, while creation/promotion missed the gate. The guard now shares the Tasks read model and explicit task scope; regressions cover those entry points before effects.

- 2026-11-14: Repeated HWP staging reviews found that default temporary-directory creation becomes 0755 under umask 022. Shared capture, edit, render, compose, validation, save-candidate and form staging now applies Unix 0700 before creation. The isolated child tests cover both system-temp and explicit-parent directories without changing the parallel harness's umask.

- 2026-11-14: Scanner review found the same bound gap in Rust imports, Python imports and ignore tokenization: a final timeout check could reject late success without stopping expensive work. Index paths also needed Windows separator checks on every platform. The scanner instruction records this shared invariant.
- 2026-11-14: Cleanup ownership reviews exposed the same symlink boundary at the skill and generation-root levels. Resolving either to an external destination could classify a user's shared entry as Maru-owned. The cleanup regressions distinguish home-path aliases above the generation root from links at or below it.

## License

No license file is currently published. All rights reserved unless a license is
added.
