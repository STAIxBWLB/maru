# Maru / agent-skills / dotfiles Boundary

Maru owns its office workspace app state. Agent Skills (`askill`) owns
generic skill sources, deployment, and the shared helper environment.
`dotfiles` owns environment and tool settings and delegates selected skill
deployment to askill. This file mirrors the workspace policy and the dotfiles
boundary document.

## Maru Owns

- `~/.maru/**`, including office workspace app state, settings, and
  `sites.json`. Dotfiles' explicit AI backup and restore may write the two
  portable files `settings.json` and `sites.json`.
- `<workspace>/.maru/` for Maru and its jobs. The layout table in
  `src-tauri/src/maru_dir.rs` classifies workspace state and defines the
  tracked entries in the generated ignore block.
- Legacy data under `~/.maru/skills/**`. Existing legacy data and links keep
  their ownership through the transition to askill.
- Vault note reads are direct. Writes go only through `vmem` or `vault_guard`
  managed writes. Unattended knowledge grants exclude vmem move/delete.

Maru resolves skills and the shared helper environment read-only. It must not
write to the askill catalog or deploy generic skills into agent roots. Maru
must also leave global tool settings untouched, including
`~/.claude/CLAUDE.md`, `~/.claude/settings.json`,
`~/.claude/settings.local.json`, and `~/.claude/hooks/**`.

Maru may read `dot ai policy resolve --json` and apply its typed decision to
one invocation. The opt-in lives in Maru settings. Native model, permission,
and profile configuration remains owned by dotfiles. Policy resolution uses
validated launch arguments and fixed executables.

## Agent Skills Owns

- `$AGENTHUB_HOME/skills/**` (default `~/.agenthub/skills/**`), including source
  configuration, active links, deployment receipts, and the shared helper
  environment.
- Generic skill symlinks for explicitly selected hosts advertised by
  `askill capabilities --json`. Native, plugin, and system bundles remain
  installer-owned.

## dotfiles Owns

- AGENTS fan-out, global instruction targets, native tool settings, and
  shell and policy integration.
- Versioned tool installation and updates, selected agent orchestration, and
  read-only skill inventory diagnostics.
- Add-ons stay installer-owned. Dot manages none: ripwire, Open Code Review,
  and GSD belong to their own installers.

Dot checks `askill capabilities --json` before delegating selected skill
deployment through `askill setup <host> --skills <csv>`. Missing capabilities
defer deployment. Selection preserves foreign entries and applies only to the
chosen skills and hosts, with no implicit retarget.

Dotfiles backups and restores exclude skill trees. Dotfiles must leave
`$AGENTHUB_HOME/skills/**`, legacy app skill data, and tool skill roots
untouched. The dotfiles boundary document defines the separate exception for
explicitly selected peer filesystem transport and the contract for configuring
peer home paths. Transport preserves existing ownership.

## Diagram engine boundary

Maru owns each semantic dataset's source spec, its apply-time admission, and
the native rendered artifact and receipt. Canvas nodes and edges are a
projection, not an export source. Production semantic SVG/PNG export sends the
selected source spec to `maru-diagram-engine`; the WebAssembly validation and
layout facade does not replace that native export path. The
`diagram-render` Tauri capability is granted to the `main` webview only. The
default-off `native-e2e` bridge is test infrastructure, not a production
engine interface.

## Conflict Rule

When this ownership boundary changes, update this file, the
[dotfiles boundary document](https://github.com/STAIxBWLB/dotfiles/blob/main/docs/BOUNDARIES.md),
and the workspace rule at `~/workspace/work/_meta/rules/skills-ssot.md` together.
