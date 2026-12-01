# Skills SSOT Tiers

Maru presents a local catalog view and resolves skills for Office AI workflows.
Agent Skills (`askill`) owns generic skill sources, deployment, and the shared
helper environment. Legacy `~/.maru/skills/**` data remains Maru-owned until it
is migrated explicitly; Maru must not write the askill catalog or agent roots.

## Source ownership classes

| Class | Registry kind / source | Ownership | Maru handling |
|------|-------------------------|-----------|--------------------|
| Legacy bundled | `builtin` / `maru-builtin` | Existing Maru-managed data during transition | Preserve existing data |
| Legacy owned catalog | `linked` or `cloned` / public, private, managed | Existing source or local Maru owner during transition | Preserve existing data |
| Legacy imported | `imported` / `maru-imported` | Existing explicit local import during transition | Preserve existing data |
| External managed | `external-managed` | `~/.agents` or another manager | Inventory only, never copied or installed |
| Tool native | `tool-native` | Agent-tool plugin or built-in runtime | Inventory only, never copied or installed |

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

## Skill deployment and resolution

Manage generic skill sources, selected host links, and the shared helper
environment with askill. Make source changes in the repository or local
source that owns the skill. The [ownership boundary](BOUNDARIES.md) covers
Maru, Agent Skills, and dotfiles.

Maru resolves skills read-only. It checks
`$AGENTHUB_HOME/skills/active/<name>/SKILL.md` and uses
`askill resolve <name> --json` when needed. It uses the shared helper
environment under `$AGENTHUB_HOME/skills/env/current` when available.
`maru doctor` reports readiness.

Use `askill capabilities --json` to discover supported hosts. Use
`askill setup <host> --skills <csv>` to preview selected links and add
`--apply` to deploy them. Use `askill env sync --apply` to provision the
shared helper environment.
