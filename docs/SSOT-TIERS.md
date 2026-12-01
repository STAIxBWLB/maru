# Skills SSOT Tiers

Maru presents a local catalog view and resolves skills for Office AI workflows.
Agent Skills (`askill`) owns generic skill sources, deployment, and the shared
helper environment. Legacy `~/.maru/skills/**` data remains Maru-owned until it
is migrated explicitly; Maru must not write the askill catalog or agent roots.

## Source ownership classes

| Class | Registry kind / source | Ownership | Maru sync behavior |
|------|-------------------------|-----------|--------------------|
| Legacy bundled | `builtin` / `maru-builtin` | Existing Maru-managed data during transition | Legacy runtime only |
| Legacy owned catalog | `linked` or `cloned` / public, private, managed | Existing source or local Maru owner during transition | Legacy runtime only |
| Legacy imported | `imported` / `maru-imported` | Existing explicit local import during transition | Legacy runtime only |
| External managed | `external-managed` | `~/.agents` or another manager | Inventory only, never copied or installed |
| Tool native | `tool-native` | Agent-tool plugin or built-in runtime | Inventory only, never copied or installed |

The historical Maru catalog counts and sync commands below describe the
legacy implementation and are not the current deployment contract. The Agent
Skills catalog is managed and deployed by askill. Maru's local catalog view
may inspect available skills, but it does not install generic skills or own
their sources. Office workflow state, prompts, approvals, and document effects
remain Maru-owned.

| Tier | Location | Identity | Change Path |
|------|----------|----------|-------------|
| T1 Core | Agent Skills repository, `skills/<name>/` | Generic reusable skill source | Agent Skills repository PR and release |
| T2 Public | Agent Skills public source | Public reusable skill | Agent Skills source workflow |
| T3 Private | Private Agent Skills source | Private or identity-bearing skill | Private source workflow |
| T4 Imported | Existing `~/.maru/skills/_imported/skills/<name>/` | Legacy explicit local import | Preserve existing Maru ownership during migration |
| T5 Managed Local | Existing `~/.maru/skills/_managed/<name>/` | Legacy local-only skill | Preserve existing Maru ownership during migration |

## Invariants

- askill owns generic skill source configuration, deployment receipts, and its
  shared helper environment under `$AGENTHUB_HOME/skills/**`.
- Maru's local catalog is read-only for generic skill sources and deployment.
- Existing legacy data and links under `~/.maru/skills/**` retain their
  ownership through migration; do not silently retarget or remove them.
- Office workflow prompts, review surfaces, approval gates, and document
  effects remain Maru-owned, including Drafts promotion and Gap analysis.

## Legacy T1 deployment

T1 skills ship as signed immutable bundles on the fixed `skills-channel`
prerelease of `STAIxBWLB/skills` (see that repo's README). The app applies
the newest bundle automatically when `_builtin` is clean and the runtime env
hash matches; otherwise it notifies and the update waits for a manual apply
(`maru skills update --apply [--repair-env]` or the Skills UI). Local T1
edits block bundle apply until promoted (Save As) or discarded. The embedded
`src-tauri/skills-bootstrap/` snapshot only seeds offline first runs and can
never downgrade an applied bundle; refresh it with
`make skills-bootstrap-refresh` at release time.

## Reconcile Paths

- T1 dirty runtime copy: revert (restores the ACTIVE bundle content), or change `dev/maru`, or promote to T2/T3.
- T2 dirty source: commit/push in `STAIxBWLB/skills`.
- T3 dirty source: commit/push in `entelecheia/skills`.
- T4 dirty imported skill: accept the local/imported state or unmanage it.
- T5 dirty managed skill: accept the local registry state or delete.

## Commands

```bash
maru doctor --quiet
maru skills update --check
maru skills update --apply [--repair-env]
maru skills capabilities --json
maru skills list --json
maru skills sync --check --tools claude,codex
maru skills sync --apply --tools claude,kimi --skills meeting-notes --json
maru skills dirty --json
maru skills reconcile <name-or-id> --accept --message "maru: reconcile <name>"
maru skills reconcile <name-or-id> --discard
maru skills import /path/to/skill --copy
maru skills import-unmanage <name> --delete-files
```

## Federation targets

`maru skills sync` deploys to six explicit targets: `claude`, `codex`, `kimi`,
`qwen`, `grok`, and `opencode`. Destination roots resolve machine-locally:

| Target | Root | Profile override |
|--------|------|------------------|
| `claude` | `~/.claude/skills` | alternate `HOME` |
| `codex` | `~/.codex/skills` | `$CODEX_HOME` (including isolated Orca account profiles) |
| `kimi` | `~/.kimi-code/skills` | `$KIMI_CODE_HOME` |
| `qwen` | `~/.qwen/skills` | alternate `HOME` |
| `grok` | `~/.grok/skills` | alternate `HOME` |
| `opencode` | `~/.config/opencode/skills` | `$OPENCODE_CONFIG_DIR`, else `$XDG_CONFIG_HOME/opencode` |

Overrides must be absolute. Recorded install roots are sticky: a changed
runtime home fails with an actionable error unless `--retarget` is explicitly
supplied, and orchestrators must never add that flag automatically.

Selected sync (`--skills <names-or-ids>`) is additive: the complete selection
is validated before any write, unknown/ambiguous/empty selectors are rejected,
unrelated installs are preserved, and deselecting a skill stops future writes
without removing existing links or data. Targets that alias one physical root
share a single physical link while each profile keeps its own ownership
record. Collisions and foreign links are reported, never overwritten. Skill
visibility in a shared global root is file exposure, not a promise of
isolation from unselected agents, and not proof that a particular agent
release loaded the skill.
