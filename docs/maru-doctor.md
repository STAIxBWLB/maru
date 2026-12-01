# Maru Doctor

`maru doctor` reports whether Maru can resolve the skills used by its built-in
office automations. It uses the same read-only resolver as dispatch. The resolver
checks `$AGENTHUB_HOME/skills/active/<name>/SKILL.md` and can fall back to
`askill resolve <name> --json`. The report also shows the shared helper
environment under `$AGENTHUB_HOME/skills/env/current` when available.
`AGENTHUB_HOME` defaults to `~/.agenthub`.

## Commands

```bash
maru doctor
maru doctor --json
maru doctor --quiet
```

- The default report shows the count of ready skills, the helper environment
  status, and a finding for each unresolved skill.
- `--json` prints `ok`, a numeric `ready` count, and a `skills` array. Each
  skill has a `name` and a boolean `ready`; unresolved skills include an
  `error`. The report includes `envPath` when the helper environment is
  available.
- `--quiet` suppresses the human-readable report when all skills resolve.
  Failures still print the report. If both flags are supplied, JSON is printed.

The command exits `0` when all office skills resolve and `1` when any skill is
unavailable. The helper environment is optional for this readiness check.

## Skill management

The retired `maru skills` subcommands exit with migration guidance. Agent
Skills owns the catalog, host deployment, and helper environment. To set up the
CLI and shared helper environment, run:

```bash
npm i -g @staix/agent-skills
askill env sync --apply
```

Use `askill --help` for catalog and install commands, then rerun `maru doctor` to
check readiness. See the [ownership boundary](BOUNDARIES.md) for details.
