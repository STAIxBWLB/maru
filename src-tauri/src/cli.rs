use std::env;

use crate::cli_output::{
    self as out, fail, fail_with_next, usage_error, ColorChoice, Marker, OutputFlags,
};

use crate::secrets::{secrets_doctor, secrets_migrate, secrets_scan};

pub fn run_cli(args: Vec<String>) -> i32 {
    // The standalone CLI receives argv verbatim; plists invoke both binaries
    // with a leading `--maru-cli`, which the desktop binary consumes before
    // dispatch and the CLI must skip here.
    let args = if args.first().map(String::as_str) == Some("--maru-cli") {
        args[1..].to_vec()
    } else {
        args
    };
    let (flags, args) = match take_output_flags(args) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    out::set_flags(flags);
    let Some(command) = args.first().map(String::as_str) else {
        return usage_error("no command given", USAGE, "");
    };
    match command {
        "--help" | "-h" | "help" => run_help(&args[1..]),
        "--version" | "-V" | "version" => {
            println!("maru {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "doctor" => run_doctor(&args[1..]),
        "secrets" => run_secrets(&args[1..]),
        "skills" => run_skills(&args[1..]),
        "jobs" => run_jobs(&args[1..]),
        "agent" => run_agent(&args[1..]),
        "calendar-sync" => crate::calendar_sync::run_calendar_sync(&args[1..]),
        "terminal-hook" => crate::terminal_hooks::run_terminal_hook(&args[1..]),
        other => usage_error(&format!("unknown command: {other}"), USAGE, ""),
    }
}

/// Take the global output flags (`--color=<when>`, `--color <when>`,
/// `--ascii`) from the front of the argument list, before the command.
/// After the command every argument is the command's own, so a positional
/// value or an option value that looks like an output flag (`--message --ascii`)
/// keeps its meaning.
fn take_output_flags(args: Vec<String>) -> Result<(OutputFlags, Vec<String>), i32> {
    let mut flags = OutputFlags::default();
    let mut iter = args.into_iter().peekable();
    while let Some(arg) = iter.peek().cloned() {
        let value = if arg == "--color" {
            iter.next();
            iter.next().unwrap_or_default()
        } else if let Some(value) = arg.strip_prefix("--color=") {
            iter.next();
            value.to_string()
        } else if arg == "--ascii" {
            iter.next();
            flags.ascii = true;
            continue;
        } else {
            break;
        };
        let Some(choice) = ColorChoice::parse(&value) else {
            return Err(usage_error(
                &format!("invalid --color value: {value:?}: use auto, always or never"),
                USAGE,
                "",
            ));
        };
        flags.color = choice;
    }
    Ok((flags, iter.collect()))
}

/// The command overview: name, one-line summary, and the usage forms that
/// `maru help <command>` prints.
const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "doctor",
        "Check office skill readiness and Maru storage",
        DOCTOR_USAGE,
    ),
    (
        "secrets",
        "Scan, check and migrate workspace secrets",
        SECRETS_USAGE,
    ),
    ("skills", "Manage skills with askill", SKILLS_USAGE),
    ("jobs", "Manage the workspace's launchd jobs", JOBS_USAGE),
    (
        "agent",
        "Run a saved agent without the desktop app",
        AGENT_USAGE,
    ),
    (
        "calendar-sync",
        "Sync tasks to calendars (the daily job)",
        crate::calendar_sync::CALENDAR_SYNC_USAGE,
    ),
    (
        "terminal-hook",
        "Agent terminal hook entry point (internal)",
        "maru terminal-hook --event <name> [--agent <name>] [--session-id <id>]",
    ),
    ("help", "Show help for a command", "maru help [<command>]"),
    ("version", "Print the version", "maru version"),
];

/// One line per flag of each command, as `maru help <command>` shows it:
/// (command, the flag with its value shape, what it is for).
const FLAG_DESCRIPTIONS: &[(&str, &str, &str)] = &[
    (
        "doctor",
        "--json",
        "Print the report as JSON (stable schema)",
    ),
    ("doctor", "--quiet", "Print nothing when every check passes"),
    ("doctor", "--prune", "Preview eligible Maru storage cleanup"),
    (
        "doctor",
        "--apply",
        "Apply the cleanup plan; requires --prune",
    ),
    (
        "secrets",
        "--json",
        "Print the report as JSON (stable schema)",
    ),
    (
        "secrets",
        "--quiet",
        "doctor: print nothing when every check passes",
    ),
    (
        "secrets",
        "--dry-run",
        "migrate: plan the moves without writing",
    ),
    ("secrets", "--apply", "migrate: perform the planned moves"),
    (
        "secrets",
        "--select <relpath>",
        "migrate: limit to one workspace path",
    ),
    ("jobs", "--json", "Print job status as JSON (stable schema)"),
    ("agent", "--work <path>", "Set the workspace for the run"),
    (
        "jobs",
        "--if-missed",
        "exec: run only if the last fire was missed",
    ),
    (
        "calendar-sync",
        "--work <path>",
        "Workspace to sync (default: cwd)",
    ),
    (
        "calendar-sync",
        "--destination <key-or-id>",
        "Calendar to write to",
    ),
    ("calendar-sync", "--gws <path>", "Path to the gws binary"),
    (
        "calendar-sync",
        "--dry-run",
        "Plan the changes without writing",
    ),
    (
        "calendar-sync",
        "--json",
        "Print the outcome as JSON (stable schema)",
    ),
    (
        "terminal-hook",
        "--event <name>",
        "The agent hook event to record",
    ),
    (
        "terminal-hook",
        "--agent <name>",
        "The agent that fired the hook",
    ),
    (
        "terminal-hook",
        "--session-id <id>",
        "The agent's own session id",
    ),
];

/// One or two complete examples per command that takes arguments.
const EXAMPLES: &[(&str, &str)] = &[
    ("doctor", "maru doctor --quiet"),
    ("secrets", "maru secrets migrate --dry-run"),
    ("jobs", "maru jobs status"),
    (
        "agent",
        "maru agent run meeting-source-review --work /path/to/workspace",
    ),
    ("calendar-sync", "maru calendar-sync --dry-run"),
    ("help", "maru help skills"),
];

fn help_overview(style: &out::Style) -> String {
    let width = COMMANDS
        .iter()
        .map(|(name, _, _)| name.len())
        .max()
        .unwrap_or(0);
    let mut text = format!(
        "{} {}\n\n{}\n  maru [--color=auto|always|never] [--ascii] <command> [args]\n\n{}",
        style.paint(out::Role::Header, "maru"),
        style.paint(out::Role::Hint, env!("CARGO_PKG_VERSION")),
        style.section("Usage", None),
        style.section("Commands", None),
    );
    for (name, summary, _) in COMMANDS {
        text.push_str(&format!(
            "\n  {}  {summary}",
            style.paint(out::Role::Accent, &format!("{name:width$}"))
        ));
    }
    text.push_str("\n\nRun 'maru help <command>' for a command's forms and flags.");
    text
}

fn help_command(style: &out::Style, name: &str) -> Option<String> {
    let (_, summary, usage) = COMMANDS.iter().find(|(command, _, _)| *command == name)?;
    let details: Vec<&str> = usage
        .lines()
        .skip_while(|line| !line.is_empty())
        .skip(1)
        .collect();
    let mut text = style.section("Usage", None);
    for line in usage.lines() {
        if line.is_empty() {
            break;
        }
        text.push_str(&help_lines(line.trim_start(), 6));
    }
    text.push_str(&format!(
        "\n\n{}\n  {summary}",
        style.section("Description", None)
    ));
    let flags: Vec<&(&str, &str, &str)> = FLAG_DESCRIPTIONS
        .iter()
        .filter(|(command, _, _)| *command == name)
        .collect();
    if !flags.is_empty() {
        let count = flags.len().to_string();
        text.push_str(&format!("\n\n{}", style.section("Flags", Some(&count))));
        let width = flags
            .iter()
            .map(|(_, flag, _)| flag.len())
            .max()
            .unwrap_or(0);
        for (_, flag, description) in flags {
            text.push_str(&format!(
                "\n  {}  {description}",
                style.paint(out::Role::Accent, &format!("{flag:width$}"))
            ));
        }
    }
    let examples: Vec<&str> = EXAMPLES
        .iter()
        .filter(|(command, _)| *command == name)
        .map(|(_, example)| *example)
        .collect();
    if !examples.is_empty() {
        text.push_str(&format!("\n\n{}", style.section("Examples", None)));
        for example in examples {
            text.push_str(&format!("\n  {}", style.paint(out::Role::Accent, example)));
        }
    }
    if !details.is_empty() {
        text.push_str(&format!("\n\n{}", style.section("Details", None)));
        for line in details {
            text.push_str(&help_lines(line, 2));
        }
    }
    Some(text)
}

/// One help line at a two-space indent, wrapped within 80 columns (help
/// always fits 80, on a TTY or a pipe); continuations hang at `hang`.
fn help_lines(line: &str, hang: usize) -> String {
    let lines = out::wrap(line, Some(80 - hang));
    let mut text = format!("\n  {}", lines[0]);
    for rest in &lines[1..] {
        text.push_str(&format!("\n{}{rest}", " ".repeat(hang)));
    }
    text
}

/// `maru help [<command>]`, `-h`, `--help`: stdout, exit 0.
fn run_help(args: &[String]) -> i32 {
    match args.first() {
        None => {
            println!("{}", help_overview(&out::stdout_style()));
            0
        }
        Some(name) => match help_command(&out::stdout_style(), name) {
            Some(text) => {
                println!("{text}");
                0
            }
            None => usage_error(&format!("unknown command: {name}"), USAGE, ""),
        },
    }
}

fn run_secrets(args: &[String]) -> i32 {
    let Some(subcommand) = args.first().map(String::as_str) else {
        return usage_error("secrets: subcommand required", SECRETS_USAGE, "secrets");
    };
    match subcommand {
        "scan" => run_secrets_scan(&args[1..]),
        "doctor" => run_secrets_doctor(&args[1..]),
        "migrate" => run_secrets_migrate(&args[1..]),
        other => usage_error(
            &format!("secrets: unknown subcommand: {other}"),
            SECRETS_USAGE,
            "secrets",
        ),
    }
}

fn run_secrets_scan(args: &[String]) -> i32 {
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            other => {
                return usage_error(
                    &format!("unknown option: {other}"),
                    SECRETS_USAGE,
                    "secrets",
                );
            }
        }
    }
    match secrets_scan(current_work_path().unwrap_or_else(|| ".".to_string())) {
        Ok(report) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_default()
                );
            } else {
                let findings: Vec<Finding> = report
                    .issues
                    .iter()
                    .map(|issue| Finding {
                        severity: issue.severity.clone(),
                        code: issue.code.clone(),
                        message: issue.message.clone(),
                        subject: issue.path.clone(),
                    })
                    .collect();
                let facts = [
                    ("Managed", report.managed.len().to_string()),
                    ("Candidates", report.candidates.len().to_string()),
                    ("Legacy symlinks", report.legacy_symlinks.len().to_string()),
                ];
                println!(
                    "{}",
                    render_check_report(
                        &out::stdout_style(),
                        "Secrets scan",
                        &facts,
                        &findings,
                        (0, "")
                    )
                );
            }
            if report.ok {
                0
            } else {
                1
            }
        }
        Err(err) => fail(&format!("secrets scan: {err}")),
    }
}

fn run_secrets_doctor(args: &[String]) -> i32 {
    let mut json = false;
    let mut quiet = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--quiet" => quiet = true,
            other => {
                return usage_error(
                    &format!("unknown option: {other}"),
                    SECRETS_USAGE,
                    "secrets",
                );
            }
        }
    }
    match secrets_doctor(current_work_path().unwrap_or_else(|| ".".to_string())) {
        Ok(report) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_default()
                );
            } else if !quiet || !report.ok {
                let findings: Vec<Finding> = report
                    .issues
                    .iter()
                    .filter(|issue| issue.severity == "error" || !quiet)
                    .map(|issue| Finding {
                        severity: issue.severity.clone(),
                        code: issue.code.clone(),
                        message: issue.message.clone(),
                        subject: issue.path.clone(),
                    })
                    .collect();
                let facts = [
                    ("Managed", report.managed.len().to_string()),
                    ("Candidates", report.candidates.len().to_string()),
                ];
                println!(
                    "{}",
                    render_check_report(
                        &out::stdout_style(),
                        "Secrets doctor",
                        &facts,
                        &findings,
                        (report.issues.len() - findings.len(), "maru secrets doctor"),
                    )
                );
            }
            if report.ok {
                0
            } else {
                1
            }
        }
        Err(err) => fail(&format!("secrets doctor: {err}")),
    }
}

fn run_secrets_migrate(args: &[String]) -> i32 {
    let mut json = false;
    let mut dry_run: Option<bool> = None;
    let mut selected = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => json = true,
            "--dry-run" => {
                if dry_run == Some(false) {
                    return usage_error(
                        "conflicting options: --dry-run and --apply",
                        SECRETS_USAGE,
                        "secrets",
                    );
                }
                dry_run = Some(true);
            }
            "--apply" => {
                if dry_run == Some(true) {
                    return usage_error(
                        "conflicting options: --dry-run and --apply",
                        SECRETS_USAGE,
                        "secrets",
                    );
                }
                dry_run = Some(false);
            }
            "--select" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    return usage_error(
                        "--select requires a workspace-relative path",
                        SECRETS_USAGE,
                        "secrets",
                    );
                };
                selected.push(value.clone());
            }
            other => {
                return usage_error(
                    &format!("unknown option: {other}"),
                    SECRETS_USAGE,
                    "secrets",
                );
            }
        }
        index += 1;
    }
    let Some(dry_run) = dry_run else {
        return usage_error("--dry-run or --apply required", SECRETS_USAGE, "secrets");
    };
    match secrets_migrate(
        current_work_path().unwrap_or_else(|| ".".to_string()),
        Some(dry_run),
        Some(selected),
    ) {
        Ok(report) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_default()
                );
            } else {
                let rows: Vec<Vec<String>> = report
                    .actions
                    .iter()
                    .map(|action| {
                        vec![
                            action.action.clone(),
                            action.status.clone(),
                            action.rel_path.clone().unwrap_or_default(),
                        ]
                    })
                    .collect();
                let verb = if report.applied { "applied" } else { "planned" };
                println!(
                    "{}",
                    render_action_report(
                        &out::stdout_style(),
                        &format!("secrets migrate: {} action(s) {verb}", report.actions.len()),
                        if !report.ok {
                            Marker::Warn
                        } else if dry_run {
                            Marker::Pending
                        } else {
                            Marker::Ok
                        },
                        &["action", "status", "path"],
                        &rows,
                    )
                );
            }
            if report.ok {
                0
            } else {
                1
            }
        }
        Err(err) => fail(&format!("secrets migrate: {err}")),
    }
}

fn run_doctor(args: &[String]) -> i32 {
    use crate::maru_dir::layout_maintenance::{layout_report, prune_layout};
    let mut json = false;
    let mut quiet = false;
    let mut prune = false;
    let mut apply = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--quiet" => quiet = true,
            "--prune" => prune = true,
            "--apply" => apply = true,
            other => {
                return usage_error(&format!("unknown option: {other}"), DOCTOR_USAGE, "doctor")
            }
        }
    }
    if apply && !prune {
        return usage_error("--apply requires --prune", DOCTOR_USAGE, "doctor");
    }
    let roots = (|| -> Result<_, String> {
        let workspace = env::current_dir().map_err(|error| {
            format!("Cannot resolve the workspace: {error}. Change to the workspace and retry")
        })?;
        let home = crate::maru_dir::maru_home_dir().map_err(|error| {
            format!("Cannot resolve Maru home: {error}. Check the configured home and retry")
        })?;
        Ok((workspace, home))
    })();
    if prune {
        let result =
            match roots.and_then(|(workspace, home)| prune_layout(&workspace, &home, apply)) {
                Ok(result) => result,
                Err(error) => return fail(&error),
            };
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&result).unwrap_or_default()
            );
        } else if !quiet || !result.paths.is_empty() {
            let action = if apply { "Removed" } else { "Would remove" };
            println!("{action} {} Maru storage entries", result.paths.len());
            for path in &result.paths {
                println!("  {}", path.display());
            }
        }
        return 0;
    }
    let layout = roots
        .and_then(|(workspace, home)| layout_report(&workspace, &home))
        .unwrap_or_else(|error| crate::maru_dir::layout_maintenance::LayoutReport {
            error: Some(error),
            ..Default::default()
        });
    let report = office_skill_readiness();
    let layout_has_findings = !layout.undeclared.is_empty()
        || !layout.over_cap.is_empty()
        || !layout.migrated_legacy.is_empty()
        || layout.ignore_problem.is_some()
        || layout.error.is_some();
    if json {
        #[derive(serde::Serialize)]
        struct DoctorReport<'a> {
            #[serde(flatten)]
            skills: &'a OfficeSkillReadiness,
            layout: &'a crate::maru_dir::layout_maintenance::LayoutReport,
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&DoctorReport {
                skills: &report,
                layout: &layout
            })
            .unwrap_or_default()
        );
    } else if !quiet || !report.ok || layout_has_findings {
        let findings: Vec<Finding> = report
            .skills
            .iter()
            .filter_map(|skill| {
                skill.error.as_ref().map(|error| Finding {
                    severity: "error".into(),
                    code: "skill_unavailable".into(),
                    message: error.clone(),
                    subject: Some(skill.name.clone()),
                })
            })
            .collect();
        let env = report
            .env_path
            .as_ref()
            .map(|path| format!("available ({})", path.display()))
            .unwrap_or_else(|| "not configured (optional)".into());
        let facts = [
            (
                "Skills",
                format!("{}/{} ready", report.ready, report.skills.len()),
            ),
            ("Helper env", env),
        ];
        println!(
            "{}",
            render_check_report(
                &out::stdout_style(),
                "Office automation readiness",
                &facts,
                &findings,
                (0, "maru doctor --json"),
            )
        );
        println!("Maru storage");
        if let Some(error) = &layout.error {
            println!("  {error}");
        } else {
            println!("  runs: {} bytes", layout.runs_bytes);
            for (class, bytes) in &layout.bytes_by_class {
                println!("  {class}: {bytes} bytes");
            }
            for (label, paths) in [
                ("undeclared", &layout.undeclared),
                ("over cap", &layout.over_cap),
                ("migrated legacy", &layout.migrated_legacy),
            ] {
                for path in paths {
                    println!("  {label}: {}", path.display());
                }
            }
            if let Some(problem) = &layout.ignore_problem {
                println!("  {problem}");
            }
        }
    }
    if report.ok {
        0
    } else {
        1
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SkillReadiness {
    name: String,
    ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OfficeSkillReadiness {
    ok: bool,
    ready: usize,
    skills: Vec<SkillReadiness>,
    #[serde(skip_serializing_if = "Option::is_none")]
    env_path: Option<std::path::PathBuf>,
}

fn office_skill_readiness() -> OfficeSkillReadiness {
    let mut ready = 0;
    let mut env_path = None;
    let skills: Vec<_> = crate::agents::builtin_skill_names()
        .map(|name| match crate::skill_resolver::resolve_skill(name) {
            Ok(resolved) => {
                ready += 1;
                if env_path.is_none() {
                    env_path = resolved.env_path;
                }
                SkillReadiness {
                    name: (*name).into(),
                    ready: true,
                    error: None,
                }
            }
            Err(error) => SkillReadiness {
                name: (*name).into(),
                ready: false,
                error: Some(error),
            },
        })
        .collect();
    OfficeSkillReadiness {
        ok: ready == skills.len(),
        ready,
        skills,
        env_path,
    }
}

/// A mutating command's human report: the summary as a `✓` line, then its
/// actions as a table.
fn render_action_report(
    style: &out::Style,
    summary: &str,
    marker: Marker,
    headings: &[&str],
    rows: &[Vec<String>],
) -> String {
    let mut text = if marker == Marker::Ok {
        style.done_line(summary)
    } else {
        style.bullet(marker, summary)
    };
    if !rows.is_empty() {
        text.push_str("\n\n");
        text.push_str(&style.table(headings, rows));
    }
    text
}

/// One finding of a check report, independent of the report type.
struct Finding {
    severity: String,
    code: String,
    message: String,
    subject: Option<String>,
}

/// A check command's human report: header, problems first under
/// `Attention`, the facts, then the summary line (cli-output v1 layout).
fn render_check_report(
    style: &out::Style,
    title: &str,
    facts: &[(&str, String)],
    findings: &[Finding],
    hidden: (usize, &str),
) -> String {
    let mut text = format!(
        "{} {}",
        style.paint(out::Role::Header, &format!("maru {title}")),
        style.paint(out::Role::Hint, env!("CARGO_PKG_VERSION"))
    );
    let mut ordered: Vec<&Finding> = findings.iter().collect();
    ordered.sort_by_key(|finding| finding.severity != "error");
    if !ordered.is_empty() {
        let count = ordered.len().to_string();
        text.push_str(&format!("\n\n{}", style.section("Attention", Some(&count))));
        for finding in &ordered {
            let marker = if finding.severity == "error" {
                Marker::Fail
            } else {
                Marker::Warn
            };
            let subject = finding
                .subject
                .as_ref()
                .map(|subject| format!(" ({subject})"))
                .unwrap_or_default();
            text.push('\n');
            text.push_str(&style.bullet(
                marker,
                &format!("{}: {}{subject}", finding.code, finding.message),
            ));
        }
    }
    let (hidden_warnings, full_command) = hidden;
    if hidden_warnings > 0 {
        text.push_str(&format!(
            "\n  {}",
            style.paint(
                out::Role::Hint,
                &format!(
                    "{hidden_warnings} more {} not shown; `{full_command}` lists them",
                    if hidden_warnings == 1 {
                        "warning"
                    } else {
                        "warnings"
                    }
                )
            )
        ));
    }
    text.push_str(&format!("\n\n{}", style.section("Checked", None)));
    let width = facts
        .iter()
        .map(|(key, _)| key.len() + 1)
        .max()
        .unwrap_or(0);
    for (key, value) in facts {
        let label = format!("{key}:");
        text.push_str(&format!(
            "\n  {}  {value}",
            style.paint(out::Role::Key, &format!("{label:width$}"))
        ));
    }
    let failed = findings.iter().filter(|f| f.severity == "error").count();
    let warnings = findings.len() - failed + hidden_warnings;
    text.push_str(&format!("\n\n{}", style.summary(failed, warnings, 0)));
    text
}

fn run_skills(args: &[String]) -> i32 {
    let subcommand = args.first().map(String::as_str).unwrap_or("<command>");
    fail_with_next(
        &format!("maru skills {subcommand} has been removed; skill catalog and environment management now belong to askill"),
        skills_migration_next_step(),
    )
}

fn skills_migration_next_step() -> &'static str {
    "install @staix/agent-skills with `npm i -g @staix/agent-skills`, then run `askill env sync --apply`; use `askill --help` for catalog and install commands"
}

fn work_dir_or_fail() -> Result<String, i32> {
    env::current_dir()
        .map(|path| path.to_string_lossy().to_string())
        .map_err(|err| {
            fail(&format!(
                "cannot read the current directory: {err}; change to the workspace folder and rerun"
            ))
        })
}

fn current_work_path() -> Option<String> {
    env::current_dir()
        .ok()
        .map(|path| path.to_string_lossy().to_string())
}

fn run_agent(args: &[String]) -> i32 {
    let [verb, id, flag, work] = args else {
        return usage_error(
            "expected run <agent-id> --work <path>",
            AGENT_USAGE,
            "agent",
        );
    };
    if !matches!(verb.as_str(), "run" | "run-legacy-schedule")
        || flag != "--work"
        || id.starts_with('-')
        || work.trim().is_empty()
    {
        return usage_error(
            "expected run <agent-id> --work <path>",
            AGENT_USAGE,
            "agent",
        );
    }
    let result = if verb == "run" {
        crate::skill_host::dispatch::run_saved_agent(id, work)
    } else {
        crate::scheduler::run_legacy_schedule(id, work)
    };
    match result {
        Ok(code) => code,
        Err(error) => fail(&error),
    }
}

fn run_jobs(args: &[String]) -> i32 {
    let Some(subcommand) = args.first().map(String::as_str) else {
        return usage_error("jobs: subcommand required", JOBS_USAGE, "jobs");
    };
    match subcommand {
        "list" | "status" => run_jobs_list(&args[1..]),
        "install" => run_jobs_action("install", &args[1..]),
        "uninstall" => run_jobs_action("uninstall", &args[1..]),
        "start" => run_jobs_action("start", &args[1..]),
        "stop" => run_jobs_action("stop", &args[1..]),
        "run" => run_jobs_action("run", &args[1..]),
        "exec" => run_jobs_exec(&args[1..]),
        other => usage_error(
            &format!("jobs: unknown subcommand: {other}"),
            JOBS_USAGE,
            "jobs",
        ),
    }
}

/// `maru jobs exec [--if-missed] <id>`: the launchd wrapper entry point for
/// missed-fire jobs. Runs the job program and records the run in
/// `.maru/jobs-state/`; `--if-missed` (the guard agent) skips the run when the
/// recorded success already covers the most recent scheduled fire. The exit
/// code is the job's own.
fn run_jobs_exec(args: &[String]) -> i32 {
    let mut id: Option<String> = None;
    let mut if_missed = false;
    for arg in args {
        match arg.as_str() {
            "--if-missed" => if_missed = true,
            other if other.starts_with('-') => {
                return usage_error(&format!("unknown option: {other}"), JOBS_USAGE, "jobs");
            }
            other => {
                if id.is_some() {
                    return usage_error(
                        &format!("unexpected argument: {other}"),
                        JOBS_USAGE,
                        "jobs",
                    );
                }
                id = Some(other.to_string());
            }
        }
    }
    let Some(id) = id else {
        return usage_error(
            "jobs exec: missing or invalid arguments",
            JOBS_USAGE,
            "jobs",
        );
    };
    let work = match work_dir_or_fail() {
        Ok(work) => work,
        Err(code) => return code,
    };
    match crate::jobs::jobs_exec_result_in(std::path::Path::new(&work), &id, if_missed) {
        Ok(code) => code,
        Err(err) => fail(&format!("jobs exec: jobs_exec_failed: {err}")),
    }
}

/// Parse `[<id>] [--json]` following the run_skills manual-parsing pattern.
fn parse_jobs_args(args: &[String]) -> Result<(Option<String>, bool), i32> {
    let mut id: Option<String> = None;
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            other if other.starts_with('-') => {
                return Err(usage_error(
                    &format!("unknown option: {other}"),
                    JOBS_USAGE,
                    "jobs",
                ));
            }
            other => {
                if id.is_some() {
                    return Err(usage_error(
                        &format!("unexpected argument: {other}"),
                        JOBS_USAGE,
                        "jobs",
                    ));
                }
                id = Some(other.to_string());
            }
        }
    }
    Ok((id, json))
}

fn resolve_jobs_id(work_path: &std::path::Path, id: Option<String>) -> Result<String, i32> {
    if let Some(id) = id {
        return Ok(id);
    }
    let jobs = match crate::jobs::load_jobs(work_path) {
        Ok(jobs) => jobs,
        Err(err) => return Err(fail(&format!("jobs: {err}"))),
    };
    if jobs.jobs.len() == 1 {
        return Ok(jobs.jobs[0].id.clone());
    }
    let message = if jobs.jobs.is_empty() {
        format!(
            "no jobs declared in {}",
            work_path.join(".maru/jobs.json").display()
        )
    } else {
        "multiple jobs declared; pass <id>".to_string()
    };
    Err(usage_error(&message, JOBS_USAGE, "jobs"))
}

fn run_jobs_list(args: &[String]) -> i32 {
    let (id, json) = match parse_jobs_args(args) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    let work = match work_dir_or_fail() {
        Ok(work) => work,
        Err(code) => return code,
    };
    let work_path = std::path::Path::new(&work);
    match crate::jobs::jobs_list_in(work_path) {
        Ok(mut statuses) => {
            if let Some(id) = id {
                statuses.retain(|status| status.id == id);
                if statuses.is_empty() {
                    return out::fail_with_next(
                        &format!(
                            "jobs status: job_not_found: no job {id:?} in {work}/.maru/jobs.json"
                        ),
                        "maru jobs list",
                    );
                }
            }
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&statuses).unwrap_or_default()
                );
            } else {
                print_jobs_table(&statuses);
            }
            0
        }
        Err(err) => fail(&format!("jobs list: {err}")),
    }
}

fn run_jobs_action(verb: &str, args: &[String]) -> i32 {
    let (id, json) = match parse_jobs_args(args) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    let work = match work_dir_or_fail() {
        Ok(work) => work,
        Err(code) => return code,
    };
    let work_path = std::path::Path::new(&work);
    let id = match resolve_jobs_id(work_path, id) {
        Ok(id) => id,
        Err(code) => return code,
    };
    let action: fn(&std::path::Path, &str) -> Result<crate::jobs::JobStatus, String> = match verb {
        "install" => crate::jobs::jobs_install_in,
        "uninstall" => crate::jobs::jobs_uninstall_in,
        "start" => crate::jobs::jobs_start_in,
        "stop" => crate::jobs::jobs_stop_in,
        "run" => crate::jobs::jobs_run_now_in,
        _ => unreachable!("run_jobs dispatch guards verbs"),
    };
    match action(work_path, &id) {
        Ok(status) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&status).unwrap_or_default()
                );
            } else {
                print_jobs_table(std::slice::from_ref(&status));
            }
            0
        }
        Err(err) => fail(&format!("jobs: {err}")),
    }
}

fn print_jobs_table(statuses: &[crate::jobs::JobStatus]) {
    println!("{}", render_jobs(&out::stdout_style(), statuses));
}

/// Job status as a header-less list: one `▸ <id>` section per job with
/// its state rows.
fn render_jobs(style: &out::Style, statuses: &[crate::jobs::JobStatus]) -> String {
    let mut sections = Vec::new();
    for status in statuses {
        let last_exit = status
            .last_exit_code
            .map(|code| code.to_string())
            .unwrap_or_default();
        let title = if status.title.is_empty() {
            status.id.clone()
        } else {
            format!("{} {}", status.id, status.title)
        };
        let rows = [
            ("Installed", yes_no(status.installed).to_string()),
            ("Loaded", yes_no(status.loaded).to_string()),
            ("Enabled", yes_no(status.enabled).to_string()),
            ("Last exit", last_exit),
            ("Label", status.label.clone()),
            ("Plist", status.plist_path.clone()),
        ];
        sections.push(format!(
            "{}\n{}",
            style.section(&title, None),
            style.rows(&rows)
        ));
    }
    if sections.is_empty() {
        return style.bullet(Marker::Absent, "no jobs declared in .maru/jobs.json");
    }
    sections.join("\n\n")
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

const AGENT_USAGE: &str = "maru agent run <agent-id> --work <path>";

const DOCTOR_USAGE: &str = "maru doctor [--json] [--quiet] [--prune [--apply]]";

const SECRETS_USAGE: &str = "maru secrets scan [--json]
maru secrets doctor [--json] [--quiet]
maru secrets migrate --dry-run|--apply [--select <relpath>] [--json]";

const SKILLS_USAGE: &str = "maru skills <legacy-command> [args] (removed; use askill)";

const JOBS_USAGE: &str = "maru jobs list|status [<id>] [--json]
maru jobs install|uninstall|start|stop|run [<id>] [--json]
maru jobs exec [--if-missed] <id>

The workspace is the current directory (jobs are read from <cwd>/.maru/jobs.json).
Action verbs require <id> unless exactly one job is declared.
exec is the launchd wrapper entry point for missed-fire recovery jobs.";

const USAGE: &str = "maru [--color=auto|always|never] [--ascii] <command> [args]";

#[cfg(test)]
mod tests {

    use super::run_cli;
    use super::{help_command, help_overview, render_check_report, take_output_flags, Finding};
    use super::{COMMANDS, USAGE};
    use crate::cli_output::{ColorChoice, OutputFlags, Style};
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn doctor_checks_each_distinct_builtin_skill_in_seed_order() {
        let _home = crate::skill_host::fs::test_home_for_bundle_tests();
        let mut expected = Vec::new();
        for agent in crate::agents::agents_list().unwrap() {
            let name = agent.skill_name.trim();
            if agent.builtin && !name.is_empty() && !expected.iter().any(|skill| skill == name) {
                crate::skill_resolver::write_test_skill(
                    name,
                    &format!("---\nname: {name}\ndescription: Test skill\n---\n# Test skill"),
                );
                expected.push(name.to_owned());
            }
        }

        let report = super::office_skill_readiness();
        assert!(report.ok);
        assert_eq!(report.ready, expected.len());
        assert_eq!(
            report
                .skills
                .into_iter()
                .map(|skill| skill.name)
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[cfg(unix)]
    #[test]
    fn headless_agent_refuses_invalid_intents_and_records_provider_exit() {
        use std::fs;
        let home = crate::atomic_file::phase08_06::Home::new();
        let work = home.root.path().join("work");
        fs::create_dir(&work).unwrap();
        let marker = home.root.path().join("provider-called");
        let prompt = home.root.path().join("provider-prompt");
        let exit = home.root.path().join("provider-exit");
        let provider = home.root.path().join("fake-codex");
        let quote =
            |path: &std::path::Path| format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"));
        crate::test_support::write_executable_fixture(
            &provider,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\ncode=$(cat {})\n[ \"$code\" = 23 ] && exit 23\ncat > {}\nexit \"$code\"\n",
                quote(&marker),
                quote(&exit),
                quote(&prompt)
            ),
            0o700,
        )
        .unwrap();
        fs::create_dir(home.root.path().join(".maru")).unwrap();
        fs::write(
            home.root.path().join(".maru/settings.json"),
            serde_json::json!({
                "ai": {
                    "defaultRuntime": "codex",
                    "permissionMode": "bypassPermissions",
                    "commandOverrides": { "codex": provider },
                }
            })
            .to_string(),
        )
        .unwrap();
        let run = |id: &str| {
            run_cli(vec![
                "agent".into(),
                "run".into(),
                id.into(),
                "--work".into(),
                work.to_string_lossy().into_owned(),
            ])
        };
        crate::agents::write_test_standalone_agent("fixture-hygiene", "vault-lint", true);
        crate::agents::write_test_standalone_agent("fixture-disabled", "vault-lint", false);
        let skill = crate::skill_resolver::write_test_skill("vault-lint", "# Missing frontmatter");
        for id in [
            "fixture-disabled",
            "commit-message",
            "inbox-triage",
            "fixture-hygiene",
        ] {
            assert_eq!(run(id), 1, "{id}");
            assert!(!marker.exists());
            assert!(!crate::mission_state::mission_dir().unwrap().exists());
        }
        fs::write(
            &skill,
            "---\nname: vault-lint\ndescription: Headless fixture\n---\n# Vault lint",
        )
        .unwrap();
        fs::write(&exit, "7").unwrap();
        assert_eq!(run("fixture-hygiene"), 7);
        fs::write(&exit, "0").unwrap();
        assert_eq!(run("fixture-hygiene"), 0);
        assert!(fs::read_to_string(marker)
            .unwrap()
            .contains("--sandbox\nread-only\n"));
        assert!(fs::read_to_string(prompt).unwrap().contains("# Vault lint"));
        // The fake provider exits without reading stdin. A payload larger
        // than the pipe buffer makes this exercise the failed write path.
        fs::write(
            &skill,
            format!(
                "---\nname: vault-lint\ndescription: Large prompt fixture\n---\n{}",
                "x".repeat(224 * 1024)
            ),
        )
        .unwrap();
        fs::write(&exit, "23").unwrap();
        assert_eq!(run("fixture-hygiene"), 23);
        let records: Vec<crate::mission_state::MissionRecord> =
            fs::read_dir(crate::mission_state::mission_dir().unwrap())
                .unwrap()
                .filter_map(|entry| {
                    let path = entry.unwrap().path();
                    (path.extension()?.to_str()? == "json")
                        .then(|| serde_json::from_slice(&fs::read(path).unwrap()).unwrap())
                })
                .collect();
        assert_eq!(records.len(), 3);
        assert!(records.iter().all(|record| {
            let metadata = record.metadata.as_ref().unwrap();
            metadata["origin"] == "agentRun" && metadata["agentId"] == "fixture-hygiene"
        }));
        assert!(records.iter().any(|record| record.exit_code == Some(7)));
        assert!(records.iter().any(|record| record.exit_code == Some(0)));
        assert!(records.iter().any(|record| record.exit_code == Some(23)));
    }

    fn style(color: bool, ascii: bool) -> Style {
        Style {
            color,
            ascii,
            width: Some(80),
            tty: false,
        }
    }

    fn findings() -> Vec<Finding> {
        vec![
            Finding {
                severity: "warn".into(),
                code: "helper_env_optional".into(),
                message: "no shared helper environment is configured".into(),
                subject: None,
            },
            Finding {
                severity: "error".into(),
                code: "install_broken".into(),
                message: "link target is gone".into(),
                subject: Some("vault-lint".into()),
            },
        ]
    }

    fn facts() -> Vec<(&'static str, String)> {
        vec![
            ("Skills", "7/7 ready".into()),
            ("Helper env", "not configured (optional)".into()),
        ]
    }

    // Conformance 1: golden report with color off.
    #[test]
    fn check_report_golden_color_off() {
        let text = render_check_report(
            &style(false, false),
            "Office automation readiness",
            &facts(),
            &findings(),
            (0, ""),
        );
        let expected = format!(
            "maru Office automation readiness {}\n\n\u{25b8} Attention (2)\n  \u{2717}  install_broken: link target is gone (vault-lint)\n  \u{26a0}  helper_env_optional: no shared helper environment is configured\n\n\u{25b8} Checked\n  Skills:      7/7 ready\n  Helper env:  not configured (optional)\n\n\u{2717} 1 failed  \u{26a0} 1 warning",
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(text, expected);
    }

    // Conformance 1: --color=always maps roles to the normative ANSI codes.
    #[test]
    fn check_report_golden_color_on_uses_role_codes() {
        let text = render_check_report(
            &style(true, false),
            "Office automation readiness",
            &facts(),
            &findings(),
            (0, ""),
        );
        assert!(
            text.starts_with("\x1b[1;34mmaru Office automation readiness\x1b[0m \x1b[90m"),
            "{text:?}"
        );
        assert!(text.contains("\x1b[1;35m\u{25b8} Attention\x1b[0m \x1b[90m(2)\x1b[0m"));
        assert!(text.contains("\x1b[1;31m\u{2717}\x1b[0m "));
        assert!(text.contains("\x1b[1;33m\u{26a0}\x1b[0m "));
        assert!(text.contains("\x1b[34mSkills:    \x1b[0m  7/7 ready"));
    }

    // Conformance 2: color off emits no ESC; --json never contains ESC.
    #[test]
    fn color_off_and_json_carry_no_escape() {
        let plain = render_check_report(
            &style(false, false),
            "Office automation readiness",
            &facts(),
            &findings(),
            (0, ""),
        );
        assert!(!plain.contains('\x1b'));
        assert!(!help_overview(&style(false, false)).contains('\x1b'));
        assert!(help_command(&style(false, false), "skills")
            .unwrap()
            .contains("askill"));
    }

    // Conformance 3: at 80 columns no line exceeds 80 cells.
    #[test]
    fn help_and_reports_fit_80_columns() {
        let long = vec![Finding {
            severity: "error".into(),
            code: "install_broken".into(),
            message: "word ".repeat(60),
            subject: None,
        }];
        let mut texts = vec![
            help_overview(&style(false, false)),
            render_check_report(
                &style(false, false),
                "Office automation readiness",
                &facts(),
                &long,
                (3, "maru doctor --json"),
            ),
        ];
        for (name, _, _) in COMMANDS {
            texts.push(help_command(&style(false, false), name).unwrap());
        }
        for text in texts {
            for line in text.lines() {
                assert!(UnicodeWidthStr::width(line) <= 80, "{line}");
            }
        }
    }

    // Conformance 4: help exits 0, a usage error exits 2, a failure exits 1.
    #[test]
    fn help_usage_and_failure_exit_codes() {
        assert_eq!(run_cli(vec!["--help".into()]), 0);
        assert_eq!(run_cli(vec!["help".into(), "skills".into()]), 0);
        assert_eq!(run_cli(vec!["help".into(), "nope".into()]), 2);
        assert_eq!(run_cli(vec![]), 2);
        assert_eq!(
            run_cli(vec!["--color=sometimes".into(), "doctor".into()]),
            2
        );
        assert_eq!(
            run_cli(vec![
                "jobs".into(),
                "status".into(),
                "no-such-job-618".into()
            ]),
            1
        );
    }

    // Conformance 5: ASCII markers (as LANG=C selects).
    #[test]
    fn ascii_markers_replace_glyphs() {
        let text = render_check_report(
            &style(false, true),
            "Office automation readiness",
            &facts(),
            &findings(),
            (0, ""),
        );
        assert!(text.contains("> Attention (2)"));
        assert!(text.contains("  x  install_broken"));
        assert!(text.contains("  !  helper_env_optional"));
        assert!(text.ends_with("x 1 failed  ! 1 warning"));
        assert!(!text.chars().any(|ch| !ch.is_ascii()));
    }

    #[test]
    fn global_output_flags_are_taken_before_the_command_only() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        let (flags, rest) =
            take_output_flags(args(&["--color", "never", "--ascii", "doctor", "--json"])).unwrap();
        assert_eq!(flags.color, ColorChoice::Never);
        assert!(flags.ascii);
        assert_eq!(rest, args(&["doctor", "--json"]));
        let (flags, rest) = take_output_flags(args(&["--color=always", "help"])).unwrap();
        assert_eq!(flags.color, ColorChoice::Always);
        assert_eq!(rest, args(&["help"]));
        assert!(take_output_flags(args(&["--color=sometimes", "help"])).is_err());
    }

    // Review T142-1 and T142-6: after the command nothing is an output flag,
    // neither an option value nor a positional value. `--message --ascii`
    // keeps --ascii as the message. Retired skill commands still fail through
    // the migration path regardless of their former argument shape.
    #[test]
    fn arguments_after_the_command_are_never_output_flags() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        let reconcile = args(&[
            "skills",
            "reconcile",
            "NAME",
            "--message",
            "--ascii",
            "--accept",
            "--discard",
        ]);
        let (flags, rest) = take_output_flags(reconcile.clone()).unwrap();
        assert!(!flags.ascii);
        assert_eq!(rest, reconcile);
        assert_eq!(run_cli(reconcile), 1);
        for list in [
            &["calendar-sync", "--work", "--color", "--dry-run"][..],
            &["doctor", "--color=never"],
        ] {
            let (flags, rest) = take_output_flags(args(list)).unwrap();
            assert_eq!(flags, OutputFlags::default(), "{list:?}");
            assert_eq!(rest, args(list));
        }
        // An output flag after the command is the command's own argument now,
        // so doctor refuses it as an unknown option rather than reading it.
        assert_eq!(run_cli(args(&["doctor", "--ascii"])), 2);
    }

    #[test]
    fn command_help_lists_flags_and_examples_for_every_flag_it_names() {
        for (name, _, usage) in COMMANDS {
            let text = help_command(&style(false, false), name).unwrap();
            let flags: Vec<&str> = usage
                .split(|ch: char| ch.is_whitespace() || "[]()|<>".contains(ch))
                .filter(|token| token.starts_with("--"))
                .collect();
            for flag in flags {
                assert!(
                    super::FLAG_DESCRIPTIONS
                        .iter()
                        .any(|(command, label, _)| command == name
                            && label.split(' ').next() == Some(flag)),
                    "{name}: {flag} has no description"
                );
            }
            if usage.contains("--") {
                assert!(text.contains("\u{25b8} Flags ("), "{name}: {text}");
            }
        }
        for (command, example) in super::EXAMPLES {
            assert!(example.starts_with(&format!("maru {command}")), "{example}");
            assert!(help_command(&style(false, false), command)
                .unwrap()
                .contains(example));
        }
    }

    fn job(id: &str) -> crate::jobs::JobStatus {
        crate::jobs::JobStatus {
            id: id.into(),
            agent_id: None,
            legacy_schedule_id: None,
            title: "Daily sync".into(),
            description: String::new(),
            installed: true,
            loaded: false,
            enabled: true,
            plist_path: "/Users/me/Library/LaunchAgents/x.plist".into(),
            label: "com.maru.x".into(),
            schedule: crate::jobs::JobSchedule {
                hour: 7,
                minute: 0,
                days_of_week: Vec::new(),
                recovery_interval_seconds: 0,
                recovery_mode: Default::default(),
                run_at_load: false,
            },
            last_exit_code: None,
            last_run_at: None,
            receipts: Vec::new(),
        }
    }

    #[test]
    fn jobs_render_as_sections_and_rows() {
        let text = super::render_jobs(&style(false, false), &[job("daily")]);
        assert!(
            text.starts_with("\u{25b8} daily Daily sync\n  Installed:"),
            "{text}"
        );
        assert!(text.contains("  Last exit:  (unset)"), "{text}");
        let ascii = super::render_jobs(&style(false, true), &[]);
        assert_eq!(ascii, "  -  no jobs declared in .maru/jobs.json");
    }

    #[test]
    fn human_reports_use_pending_markers_and_sanitize_external_fields() {
        use unicode_bidi::format_chars::RLO;
        let style = style(false, true);
        let action = super::render_action_report(
            &style,
            "pending actions",
            crate::cli_output::Marker::Pending,
            &["name", "path"],
            &[vec![format!("skill{RLO}name"), "path\rforged".into()]],
        );
        assert!(action.starts_with("  ~  pending actions"), "{action}");
        assert!(!action.contains(RLO));
        assert!(!action.contains('\r'));
        let mut status = job(&format!("job{RLO}id"));
        status.title = "title\nforged".into();
        let jobs = super::render_jobs(&style, &[status]);
        assert!(!jobs.contains(RLO));
        assert!(!jobs.contains("title\nforged"));
        let report =
            super::render_check_report(&style, "doctor", &[], &[], (1, "maru doctor --json"));
        assert!(report.contains("1 more warning not shown"), "{report}");
    }

    #[test]
    fn calendar_report_uses_supplied_workspace_and_sanitizes_event_id() {
        use unicode_bidi::format_chars::RLO;
        let outcome = crate::calendar_sync::CalendarSyncOutcome {
            failed: 1,
            changes: vec![crate::calendar_sync::CalendarSyncChange {
                rel_path: "note.md".into(),
                action: "insert".into(),
                event_id: Some(format!("event{RLO}id")),
                reason: None,
            }],
            ..Default::default()
        };
        let work = std::env::temp_dir().join("different-workspace");
        let report = crate::calendar_sync::render_calendar_sync(
            &Style {
                width: None,
                ..style(false, true)
            },
            &outcome,
            &[],
            &work,
        );
        assert!(
            report.contains(
                &work
                    .join(".maru/today/outbox")
                    .to_string_lossy()
                    .to_string()
            ),
            "{report}"
        );
        assert!(!report.contains(RLO), "{report}");
        assert_eq!(
            outcome.changes[0].event_id.as_deref(),
            Some(format!("event{RLO}id").as_str())
        );
    }

    #[test]
    fn calendar_sync_report_follows_the_layout_in_both_alphabets() {
        let outcome = crate::calendar_sync::CalendarSyncOutcome {
            destination: "primary".into(),
            dry_run: true,
            scanned: 3,
            inserts: 1,
            failed: 1,
            changes: vec![crate::calendar_sync::CalendarSyncChange {
                rel_path: "Today/2026-11-22.md".into(),
                action: "insert".into(),
                event_id: None,
                reason: None,
            }],
            ..Default::default()
        };
        let problems = vec![crate::calendar_sync::ProblemRecord {
            state: "failed",
            blocked: false,
            error: "calendar_insert_failed: 403".into(),
            task_path: "Today/2026-11-22.md".into(),
        }];
        let plain = crate::calendar_sync::render_calendar_sync(
            &style(false, false),
            &outcome,
            &problems,
            std::env::temp_dir().as_path(),
        );
        assert!(
            plain.contains("\u{25b8} Attention (1 unresolved record)\n  \u{2717}  failed: calendar_insert_failed: 403 (Today/2026-11-22.md)"),
            "{plain}"
        );
        assert!(!plain.contains("--json"), "no rerun is suggested: {plain}");
        assert!(
            plain.starts_with(
                "maru calendar-sync primary dry run\n\n\u{25b8} Attention (1 unresolved record)"
            ),
            "{plain}"
        );
        assert!(
            plain.contains("  ACTION  EVENT  NOTE\n  insert  -      Today/2026-11-22.md"),
            "{plain}"
        );
        assert!(plain.contains("\u{2717} 1 failed"), "{plain}");
        let ascii = crate::calendar_sync::render_calendar_sync(
            &style(false, true),
            &outcome,
            &problems,
            std::env::temp_dir().as_path(),
        );
        assert!(ascii.is_ascii(), "{ascii}");
        assert!(ascii.contains("x 1 failed"), "{ascii}");
        let colored = crate::calendar_sync::render_calendar_sync(
            &style(true, false),
            &outcome,
            &problems,
            std::env::temp_dir().as_path(),
        );
        assert!(
            colored.contains("\x1b[1;34mmaru calendar-sync primary\x1b[0m"),
            "{colored}"
        );
        for line in plain.lines() {
            assert!(UnicodeWidthStr::width(line) <= 80, "{line}");
        }
    }

    #[test]
    fn calendar_failure_details_are_inert_and_include_read_only_recovery() {
        let outcome = crate::calendar_sync::CalendarSyncOutcome {
            failed: 1,
            ..Default::default()
        };
        let provider_color = style(true, false).paint(crate::cli_output::Role::Error, "provider");
        let raw_error = format!("{provider_color} error\rforged\nline");
        let problems = vec![crate::calendar_sync::ProblemRecord {
            state: "failed",
            blocked: false,
            error: raw_error.clone(),
            task_path: "tasks/a\tname".into(),
        }];
        let report = crate::calendar_sync::render_calendar_sync(
            &style(false, false),
            &outcome,
            &problems,
            std::env::temp_dir().as_path(),
        );
        assert!(
            report
                .lines()
                .all(|line| !line.chars().any(char::is_control)),
            "{report:?}"
        );
        assert!(
            report.contains("error forged line (tasks/a name)"),
            "{report}"
        );
        assert!(report.contains(".maru/today/outbox"), "{report}");
        assert!(report.contains("unresolved record"), "{report}");
        assert!(!report.contains("calendar-sync --json"), "{report}");
        assert!(!report.contains(&provider_color), "{report:?}");
        assert_eq!(problems[0].error, raw_error);
    }

    #[test]
    fn usage_names_the_installed_binary() {
        assert!(USAGE.starts_with("maru "));
        for (_, _, usage) in COMMANDS {
            assert!(usage.starts_with("maru "), "{usage}");
        }
    }

    #[test]
    fn version_command_returns_success() {
        assert_eq!(run_cli(vec!["--version".to_string()]), 0);
    }

    #[test]
    fn leading_maru_cli_flag_is_skipped() {
        // Plists invoke both binaries as `<exe> --maru-cli jobs exec ...`; the
        // desktop binary consumes the flag, the standalone CLI skips it here.
        assert_eq!(
            run_cli(vec!["--maru-cli".to_string(), "--version".to_string()]),
            0
        );
    }

    #[test]
    fn jobs_exec_requires_an_id() {
        assert_eq!(run_cli(vec!["jobs".to_string(), "exec".to_string()]), 2);
    }

    #[test]
    fn unknown_cli_command_is_error() {
        assert_eq!(run_cli(vec!["not-a-command".to_string()]), 2);
    }

    #[test]
    fn legacy_skills_commands_fail_with_actionable_migration() {
        for command in [
            "skills",
            "skills update",
            "skills sync",
            "skills import",
            "skills reconcile",
        ] {
            let args = command.split_whitespace().map(str::to_string).collect();
            assert_eq!(run_cli(args), 1, "{command}");
        }
        assert!(super::skills_migration_next_step().contains("askill env sync --apply"));
    }

    #[test]
    fn missing_secrets_subcommand_is_cli_error() {
        assert_eq!(run_cli(vec!["secrets".to_string()]), 2);
    }

    #[test]
    fn secrets_migrate_requires_explicit_mode() {
        assert_eq!(
            run_cli(vec!["secrets".to_string(), "migrate".to_string()]),
            2
        );
    }
}
