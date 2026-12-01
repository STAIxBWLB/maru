import type { InboxDecision } from "./inbox";
import type { TelegramFetchOptions, TelegramLoginPaths, TelegramMessage } from "./types";
import type { CommsSettings } from "./settings";

export interface TelegramMessageState {
  message: TelegramMessage;
  decision: InboxDecision;
}

export interface M365LoginOptions {
  appId?: string | null;
  tenantId?: string | null;
}

export function buildTelegramMessageStates(
  messages: TelegramMessage[],
  decisionsById: Map<string, InboxDecision>,
): TelegramMessageState[] {
  return messages.map((message) => ({
    message,
    decision: decisionsById.get(message.id) ?? "pending",
  }));
}

export function telegramFetchOptions(
  workPath: string | null,
  settings: CommsSettings["telegram"],
): TelegramFetchOptions {
  return {
    workPath,
    max: settings.maxResults,
    pythonPath: settings.pythonPath,
    scriptPath: settings.scriptPath,
    sessionFile: settings.sessionFile,
    monitorConfigPath: settings.monitorConfigPath,
    legacyAutoDrop: settings.legacyAutoDrop,
  };
}

export function telegramLoginCommand(paths: TelegramLoginPaths): {
  command: string | null;
  args: string[];
} {
  const configArg = paths.monitorConfigPath
    ? ` --config-file ${quoteShellLiteral(paths.monitorConfigPath)}`
    : "";
  return {
    command: null,
    args: [
      "-lc",
      `exec ${quoteShellLiteral(paths.pythonPath)} ${quoteShellLiteral(paths.authPath)} --session-file ${quoteShellLiteral(paths.sessionFile)}${configArg}`,
    ],
  };
}

export function gwsAuthCommand(gwsPath?: string | null): {
  command: string | null;
  args: string[];
} {
  const gws = gwsPath?.trim() || "gws";
  return {
    command: null,
    args: ["-lc", `exec ${quoteShell(gws)} auth`],
  };
}

export function m365LoginCommand(
  m365Path?: string | null,
  options?: M365LoginOptions,
): {
  command: string | null;
  args: string[];
} {
  const m365 = m365Path?.trim() || "m365";
  const appId = options?.appId?.trim();
  const tenantId = options?.tenantId?.trim();
  const appIdArg = appId ? ` --appId=${quoteShellLiteral(appId)}` : "";
  const tenantArg = tenantId ? ` --tenant=${quoteShellLiteral(tenantId)}` : "";
  return {
    command: null,
    args: [
      "-lc",
      `exec ${quoteShell(m365)} login${appIdArg}${tenantArg} --authType deviceCode`,
    ],
  };
}

export function isTelegramMonitorConfigOutsideMaru(
  path: string | null | undefined,
): boolean {
  const trimmed = path?.trim();
  if (!trimmed) return false;
  if (trimmed === "~/.maru" || trimmed.startsWith("~/.maru/")) return false;
  if (trimmed === "$HOME/.maru" || trimmed.startsWith("$HOME/.maru/")) return false;
  if (trimmed.endsWith("/.maru") || trimmed.includes("/.maru/")) return false;
  return true;
}

/** Escape shell-active characters inside a double-quoted string body. */
function escapeDoubleQuoted(value: string): string {
  return value.replace(/([\\"$`])/g, "\\$1");
}

function quoteShell(value: string): string {
  // ~/ and $HOME/ prefixes stay double-quoted so the shell expands $HOME;
  // everything after the prefix is user-controlled and must be escaped.
  if (value.startsWith("~/")) return `"$HOME/${escapeDoubleQuoted(value.slice(2))}"`;
  if (value.startsWith("$HOME/")) return `"$HOME/${escapeDoubleQuoted(value.slice(6))}"`;
  return quoteShellLiteral(value);
}

function quoteShellLiteral(value: string): string {
  return `'${value.replace(/'/g, "'\\''")}'`;
}
