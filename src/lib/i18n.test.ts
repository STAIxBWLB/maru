import { describe, expect, it } from "vitest";
import { assertNoLegacyVaultWording, assertParityOrThrow, t } from "./i18n";
import "./i18n/testing";

describe("i18n", () => {
  it("keeps Korean and English dictionaries in parity", async () => {
    await expect(assertParityOrThrow()).resolves.toBeUndefined();
  });

  it("keeps visible legacy vault wording out of translations", async () => {
    await expect(assertNoLegacyVaultWording()).resolves.toBeUndefined();
  });

  it("interpolates variables and returns missing keys as development signals", () => {
    expect(t("en", "snapshot.success", { path: "notes/a.md" })).toBe(
      "Snapshot saved: notes/a.md",
    );
    expect(t("ko", "missing.key")).toBe("missing.key");
  });

  it("keeps Comms provider status strings localized", () => {
    expect(t("ko", "comms.telegram.login")).toBe("로그인");
    expect(t("ko", "comms.migration.loaded")).toBe("로드됨");
    expect(t("en", "comms.telegram.unknownChat")).toBe("Telegram chat");
  });

  it("treats interpolated values literally without regex replacement tokens", () => {
    expect(t("en", "snapshot.success", { path: "$& — $1" })).toBe(
      "Snapshot saved: $& — $1",
    );
    const note = "tasks/{reason}/a.md";
    const shown = t("en", "today.sync.refused", { note, reason: "no list" });
    expect(shown).toContain(note);
    expect(shown.split("no list")).toHaveLength(2);
  });

  it("localizes the Office AI settings and schedule controls in both locales", () => {
    expect(t("ko", "system.tab.ai")).toBe("업무 AI 및 자동화");
    expect(t("en", "system.tab.ai")).toBe("Office AI & Automation");
    expect(t("ko", "system.officeAi.scheduleEnabled", { name: "Inbox" })).toBe("Inbox 일정 사용");
    expect(t("en", "system.officeAi.scheduleEnabled", { name: "Inbox" })).toBe("Enable schedule Inbox");
  });
});
