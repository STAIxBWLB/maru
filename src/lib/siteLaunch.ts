import type { ExternalUiConnection } from "./sites";

// Shared launch identity must not pull Sites helpers into the shell bundle.
export const ACON_SITE_LAUNCH = "acon ui --no-open --json";
export const LEGACY_ACON_SITE_LAUNCH = "acon ui --json";
export const LOCAL_CONSOLE_PLACEHOLDER_URL = "http://127.0.0.1";

export type SiteLaunchConnection = Exclude<ExternalUiConnection, { kind: "static-url" }>;

export function siteLaunchConnection(connection: ExternalUiConnection | undefined): SiteLaunchConnection | undefined {
  return connection?.kind === "static-url" ? undefined : connection;
}
