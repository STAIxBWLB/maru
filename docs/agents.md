# Agents

Maru owns Office AI workflow behavior and workspace effects. Generic skill
sources, selected deployment, and the shared helper environment belong to Agent
Skills (`askill`). Maru's local Skills catalog is a read-only view and dispatch
surface; it does not edit sources or deploy skill links. See
[`BOUNDARIES.md`](BOUNDARIES.md) and [`SSOT-TIERS.md`](SSOT-TIERS.md).

An **agent** is a named preset for one AI dispatch: a skill binding, a backend
runtime, a permission mode and a prompt. It is not a schedule (timing lives in
`<work>/.maru/schedules.json`) and it is not a skill (a skill has no backend).

Backend: `src-tauri/src/agents.rs` (registry + seeds),
`src-tauri/src/scheduler.rs` (timed dispatch).
Frontend: `src/lib/agents.ts` (types, `runAgent`, resolution),
`src/components/settings/tabs/OfficeAiTab.tsx` (runtime accounts and automation settings).

## Model

```
AgentRecord (~/.maru/agents.json + Rust seeds)  ← identity, skill, backend, prompt
      ↑ agentId                     ↑ agentId
SchedulerSchedule (<work>/.maru/schedules.json) ← timing only
      ↓ dispatch metadata.agentId
MissionRecord                                   ← live status, stop, log tail
```

`metadata.agentId` ties a run to its agent. A schedule's `agentId` lets it
pick up that agent's current configuration.

Every work-scoped skill run receives Maru's resolved scratchpad environment:
`MARU_SCRATCHPAD`, `MARU_DRAFTS`, `MARU_TEMP`, and `CLAUDE_CODE_TMPDIR`.
`MARU_DRAFTS` is the configured `scratchpad.drafts_subdir` root; bundled and
headless producers must use it instead of assuming `scratchpad/drafts/`.

| Field | Meaning |
|---|---|
| `id` | `^[a-z0-9][a-z0-9-]{0,47}$`. Builtin ids are reserved. |
| `labelKey` / `label` | i18n key for builtins; a literal name for user agents. |
| `skillName` | Skill name. The frontend finds the catalog entry via `findSkill`. The backend uses `resolve_skill` in `src-tauri/src/skill_resolver.rs`. |
| `runtime` | `inherit` \| `claude` \| `codex` \| `kimi` \| `kiro`. `inherit` resolves to `ai.defaultRuntime`. |
| `permissionMode` | `inherit` \| `plan` \| `acceptEdits` \| `default` \| `bypassPermissions`. |
| `prompt` | Literal text. Empty on a feature-bound builtin, whose owning surface builds one per run. |
| `kind` | `background` = tracked, stoppable mission. `inline` = request/response. |
| `enabled` | `false` stops the agent's feature, not just its row: `runAgent` refuses a disabled agent, the inline callers check `inlineAgentRuntime().enabled`, and the ticker skips any schedule naming it. |
| `recommendedSchedule` | Derived from the seed; pre-fills the 일정 추가 form. Never creates a schedule by itself. |

## Storage

Agents are **global** (`~/.maru/agents.json`) because `maru_dir`'s
`GLOBAL_SETTINGS_PATHS` already treats the whole `["ai"]` settings block as
user-global, and a user has one "회의록 정리" agent rather than one per
workspace. Schedules stay per-workspace, where they already were.

Builtins are a `const` array in `agents.rs`, never a file, so an app upgrade has
nothing to clobber. The user layer stores a **sparse patch** per builtin:

```json
{ "version": 1,
  "agents":    [ /* user-created, full records */ ],
  "overrides": { "inbox-triage": { "runtime": "codex" } } }
```

On load, every field the user did not touch picks up the new seed value and
every field they did touch survives. Only `runtime`,
`permissionMode`, `prompt` and `enabled` are overridable: a builtin's
`skillName` is fixed because its call site depends on that skill's output
contract.

A malformed override falls back to the seed for that agent. To disable a
built-in automation, turn it off in Settings > Office AI & Automation.
Maru records this as `enabled: false` on the built-in override.

## The runner

`runAgent(agent, ctx)` (`src/lib/agents.ts`) is the one path every AI feature
takes. It resolves the skill by name, resolves the runtime (falling back across
the other CLIs when the preferred one is missing), looks up the command
override, probes availability, and dispatches through
`skills_dispatch_background`.

Two rules it must keep:

- **`metadata.origin` is never overwritten.** `isInboxProcessMission`,
  `isCompletedSchedulerSkillMission` and the per-pane run panels branch on it,
  so a converted call site keeps emitting exactly the origin it emitted before.
  `origin` defaults to the agent id only when the caller supplies none.
- **`agentId` is always stamped.** Runs recorded before agents existed map back
  through their origin namespace by prefix (`meetingNotes*` → `meeting-notes`),
  so followup runs group under their parent agent too.

## Registered agents

| id | Skill | Kind | Ships |
|---|---|---|---|
| `inbox-triage` | `inbox-process` | background | enabled, feature-bound |
| `inbox-classify` | — | inline | enabled |
| `meeting-notes` | `meeting-notes` | background | enabled, feature-bound |
| `meeting-source-review` | `meeting-source-review` | background | enabled |
| `task-extract` | `task-management` | background | enabled, feature-bound |
| `ideation-draft` | `ideation-drafts` | background | enabled, feature-bound |
| `commit-message` | — | inline | enabled |
| `vault-hygiene` | `vault-lint` | background | enabled, 일 22:00 recommended |
| `vault-proposal` | `vault-sync` | background | enabled, 금 18:00 recommended |
| `daily-digest` | `draft-writer` | background | **disabled** — produces and sends |
| `git-sync` | `git-sync` | background | **disabled** — pushes to a remote |

Read-only and proposal-only agents ship enabled; anything that pushes to a
remote or sends a message ships disabled. Enable an agent in Office AI to allow
it to run. **Nothing fires on a timer until the user adds a schedule**, which
requires `scheduler.add` approval. Seeds never create schedules.

## Feature-bound vs standalone

A feature-bound run gets its prompt from the owning surface, such as Inbox,
Meetings, Tasks or Drafts. That prompt takes priority over the saved agent
prompt. A standalone scheduled run needs a skill binding and a nonblank saved
prompt. Set the prompt in Settings > Office AI & Automation, then approve
adding the schedule. Inline agents without a skill binding, including Inbox
classification and commit message generation, run through their owning features.

## Backend capabilities

`CliProviderKind::capabilities()` (`src-tauri/src/agent_host/provider.rs`) is
the single declaration of what each CLI can do. `src/lib/agentCapabilities.ts`
mirrors it (a mirror because the readers are synchronous argv builders, and
because ComposeDialog runs in the browser dev shell where there is no Tauri),
and `agentCapabilities.test.ts` parses the Rust file so drift fails the build.

| | claude | codex | kimi | kiro |
|---|---|---|---|---|
| `resume` | ✅ `--resume` | ✅ `resume` | ✅ `--session` | ❌ |
| `usage` | ✅ OAuth API | ✅ rollout JSONL | ❌ | ❌ |
| `add_dirs` | ✅ | ✅ | ✅ | ❌ |

Only flags a gate reads live here. Attach-mention is **not** a capability: the
predicate is "is an agent launcher, not a shell", and `shell` is not a
provider; `isAgentKind` covers it instead.

Two things that look like capabilities but stay per-backend `match`es on
purpose. Auth probing genuinely differs per CLI (`claude auth status` JSON,
`codex login status`, kimi's credentials file, `kiro-cli whoami` + an `Email:`
line). And `usage_status` reports `unsupported` from its own match rather than
from the flag, so `make verify-integration` can assert the two agree instead of
asserting a tautology.

## Verifying the backends

Every provider unit test drives a fake shell script, so `make verify` proves
argv shape but nothing about the real integration. `make verify-integration`
smokes the installed CLIs: `--version`, auth classification, agreement between
the skills gate and the account probe, usage-vs-capability, and permission
argv. Uninstalled backends are skipped, not failed.
`MARU_CLI_SMOKE_ROUNDTRIP=1` adds one live prompt per authenticated backend.

It stays out of `make verify` because that gate must be hermetic: a merge that
fails on an expired OAuth token is a gate people learn to bypass.

## Schedules

A schedule may name an `agentId`. At dispatch, an enabled and standalone
agent's current skill/runtime/permission mode/prompt win, so editing the agent
updates every schedule that uses it.

Switching an agent **off stops its schedules outright** (`agent_disabled`,
skipped before the ticker's day claim so it stays silent rather than erroring
once a minute). Only a **missing or feature-bound** agent falls back to the
schedule's own stored snapshot — that fallback preserves schedules whose legacy agent records are absent, and it must not double as a way for a disabled
agent to keep running: the snapshot is byte-identical to what the agent used to
run, so "off" would mean nothing on the one path nobody is watching.

**Unattended runs default to permission mode `plan`** regardless of
`ai.permissionMode`. The global setting is for runs the user is sitting in
front of; silently promoting a 07:00 timer to `bypassPermissions` is the
"agent-autonomous edits as default behavior" the README rules out. An agent
that needs more sets its own `permissionMode` explicitly.

`agentId` is optional, so a schedule saved before agents were introduced still
loads and uses its saved configuration. Every workspace schedule appears in
Settings > Office AI & Automation, where it can be enabled, paused or removed.

## Settings

Settings > **Office AI & Automation** (Korean **업무 AI 및 자동화**) contains
CLI runtime accounts, built-in automation settings and workspace schedules.
Its settings tab ID is `ai`.
