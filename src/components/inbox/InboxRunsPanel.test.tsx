// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { LocaleContext, t as translate } from "../../lib/i18n";
import "../../lib/i18n/testing";
import { setError } from "../../lib/errorStore";
import { unmountReactRoot } from "../../lib/testing/unmountReactRoot";
import type { InboxApplyDecision, MissionRecord } from "../../lib/types";

const api = vi.hoisted(() => ({ applyInboxDecisions: vi.fn() }));
const skills = vi.hoisted(() => ({ agentReadRunEvents: vi.fn() }));
vi.mock("../../lib/api", () => api);
vi.mock("../../lib/skills", () => skills);

import { InboxRunsPanel } from "./InboxRunsPanel";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const MISSION = {
  id: "run-1",
  kind: "skill",
  startedAt: "2027-01-02T00:00:00Z",
  lastOutputAt: "2027-01-02T00:00:00Z",
  status: "done",
  exitCode: 0,
  outputLogPath: null,
} as MissionRecord;
const review = (ids: string[]) => JSON.stringify({
  schemaVersion: "maru_inbox_review_v1",
  summary: "Some items",
  items: ids.map((id) => ({
    itemId: id,
    itemDir: `inbox/items/pending/${id}`,
    title: `Item ${id}`,
    channel: "kakao",
    classification: "info",
    destination: "projects/rise",
    confidence: "high",
    recommendedAction: "route",
  })),
});

let root: Root;
let host: HTMLDivElement;
let run = 0;
const onApplied = vi.fn();
const busy = new Set<string>();

const text = (key: string, values?: Record<string, string | number>) => translate("en", key, values);
const button = (key: string) =>
  [...host.querySelectorAll("button")].find((node) => node.textContent?.trim() === text(key));
const titles = () => [...host.querySelectorAll(".inbox-decision-title strong")].map((node) => node.textContent);
const click = (node: Element | undefined) =>
  act(async () => {
    (node as HTMLButtonElement).click();
  });
function getError(): string | null {
  let seen: string | null = null;
  setError((current) => {
    seen = current;
    return current;
  });
  return seen;
}
const sent = (call: number) =>
  (api.applyInboxDecisions.mock.calls[call][1] as InboxApplyDecision[]).map((row) => row.itemDir);

beforeEach(async () => {
  Element.prototype.scrollIntoView = vi.fn();
  vi.clearAllMocks();
  busy.clear();
  skills.agentReadRunEvents.mockResolvedValue([]);
  api.applyInboxDecisions.mockImplementation(async (_work: string, rows: InboxApplyDecision[]) =>
    rows.map(({ itemDir }) => {
      const ok = !busy.has(itemDir);
      return { id: itemDir, decision: "accepted", ok, error: ok ? null : "inbox_busy: Another program" };
    }),
  );
  host = document.createElement("div");
  document.body.append(host);
  // Each test has a run of its own: the results outlive the panel.
  run += 1;
  await show();
  await openReview();
});

async function show(ids = ["a", "b"]): Promise<void> {
  root = createRoot(host);
  const mission = { ...MISSION, id: `run-${run}` };
  await act(async () => {
    root.render(
      <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: text } as never}>
        <InboxRunsPanel
          workPath="/work"
          missions={[mission]}
          logLines={{ [mission.id]: [review(ids)] }}
          onStopMission={() => {}}
          onRefreshMissions={() => {}}
          onConfirmApproval={async () => "approval-1"}
          onApplied={onApplied}
        />
      </LocaleContext.Provider>,
    );
  });
}

/** Opens the review of the run and accepts every item in it. */
async function openReview(): Promise<void> {
  await click(button("inbox.review.result"));
  for (const accept of host.querySelectorAll(".inbox-decision-actions")) {
    const node = [...accept.querySelectorAll("button")].find(
      (candidate) => candidate.textContent === text("inbox.review.status.accepted"),
    );
    await click(node);
  }
}

afterEach(async () => {
  await unmountReactRoot(root);
  host.remove();
});

it("keeps the items that a busy inbox left and applies only those again", async () => {
  expect(titles()).toEqual(["Item a", "Item b"]);
  busy.add("inbox/items/pending/b");
  await click(button("inbox.review.apply"));

  expect(sent(0)).toEqual(["inbox/items/pending/a", "inbox/items/pending/b"]);
  expect(titles()).toEqual(["Item b"]);
  expect(onApplied).toHaveBeenCalledTimes(1);
  expect(button("inbox.review.applied")).toBeUndefined();
  expect(button("inbox.review.apply")).toHaveProperty("disabled", false);

  busy.clear();
  await click(button("inbox.review.apply"));
  expect(sent(1)).toEqual(["inbox/items/pending/b"]);
  expect(button("inbox.review.applied")).toHaveProperty("disabled", true);
  expect(host.querySelector(".inbox-apply-result")?.textContent).toContain("Routed 2");
});

it("does not offer an item that has moved when the review is opened again", async () => {
  busy.add("inbox/items/pending/b");
  await click(button("inbox.review.apply"));
  await openReview();
  expect(titles()).toEqual(["Item b"]);
  await click(button("inbox.review.apply"));
  expect(sent(1)).toEqual(["inbox/items/pending/b"]);
});

it("remembers the items that have moved when the person comes back from another tab", async () => {
  busy.add("inbox/items/pending/b");
  await click(button("inbox.review.apply"));
  await unmountReactRoot(root);
  await show();
  await openReview();
  expect(titles()).toEqual(["Item b"]);

  busy.clear();
  await click(button("inbox.review.apply"));
  expect(sent(1)).toEqual(["inbox/items/pending/b"]);
  await unmountReactRoot(root);
  await show();
  await openReview();
  expect(button("inbox.review.applied")).toHaveProperty("disabled", true);
});

it("keeps what the person decided for the items that are left", async () => {
  const ids = ["a", "b", "c"];
  const decide = (row: number, status: string) =>
    click(
      [...host.querySelectorAll(".inbox-decision-actions")[row].querySelectorAll("button")].find(
        (node) => node.textContent === text(`inbox.review.status.${status}`),
      ),
    );
  const destinations = () =>
    [...host.querySelectorAll<HTMLInputElement>(".inbox-decision-destination")];
  const reopen = () => click(button("inbox.review.result"));
  await unmountReactRoot(root);
  run += 1;
  await show(ids);
  await reopen();
  await act(async () => {
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    setValue.call(destinations()[2], "projects/other");
    destinations()[2].dispatchEvent(new Event("input", { bubbles: true }));
  });
  await decide(0, "accepted");
  await decide(1, "rejected");
  await decide(2, "deferred");
  busy.add("inbox/items/pending/b");
  await click(button("inbox.review.apply"));
  expect(sent(0)).toEqual(["inbox/items/pending/a", "inbox/items/pending/b"]);

  await reopen();
  expect(titles()).toEqual(["Item b", "Item c"]);
  await click(button("inbox.review.apply"));
  await unmountReactRoot(root);
  await show(ids);
  await reopen();
  expect(titles()).toEqual(["Item b", "Item c"]);
  expect(destinations()[1].value).toBe("projects/other");
  busy.clear();
  await click(button("inbox.review.apply"));
  for (const call of [1, 2]) {
    expect(api.applyInboxDecisions.mock.calls[call][1]).toMatchObject([
      { itemDir: "inbox/items/pending/b", decision: "reject" },
    ]);
  }
});

it("does not apply a second time while the first is under way in a closed panel", async () => {
  let end = () => {};
  api.applyInboxDecisions.mockImplementation(
    (_work: string, rows: InboxApplyDecision[]) =>
      new Promise((resolve) => {
        end = () => resolve(rows.map(({ itemDir }) => ({ id: itemDir, decision: "accepted", ok: true })));
      }),
  );
  await click(button("inbox.review.apply"));
  await unmountReactRoot(root);
  await show();
  await openReview();
  expect(button("inbox.review.applying")).toHaveProperty("disabled", true);
  await act(async () => end());
  expect(button("inbox.review.applied")).toHaveProperty("disabled", true);
  expect(api.applyInboxDecisions).toHaveBeenCalledTimes(1);
});

it("does not keep an item that another program has filed", async () => {
  api.applyInboxDecisions.mockImplementation(async (_work: string, rows: InboxApplyDecision[]) =>
    rows.map(({ itemDir }) => {
      const ok = itemDir.endsWith("b");
      return { id: itemDir, decision: "accepted", ok, error: ok ? null : "inbox_item_missing" };
    }),
  );
  setError(null);
  await click(button("inbox.review.apply"));
  expect(button("inbox.review.applied")).toHaveProperty("disabled", true);
  expect(host.querySelector(".inbox-apply-result")?.textContent).toContain("Routed 1");
  expect(getError()).toBeNull();
});

it("counts the items that have moved when the rest is deferred", async () => {
  busy.add("inbox/items/pending/b");
  await click(button("inbox.review.apply"));
  await click(button("inbox.review.status.deferred"));
  await click(button("inbox.review.apply"));
  const result = host.querySelector(".inbox-apply-result")?.textContent;
  expect(result).toContain("Routed 1");
  expect(result).toContain("deferred 1");
  expect(getError()).toBe(text("inbox.review.applySuccess"));
});

it("lets the person decide a deferred item when the review is opened again", async () => {
  await click([...host.querySelectorAll(".inbox-decision-actions button")].find(
    (node) => node.textContent === text("inbox.review.status.deferred"),
  ));
  await click(button("inbox.review.apply"));
  expect(sent(0)).toEqual(["inbox/items/pending/b"]);
  expect(button("inbox.review.applied")).toHaveProperty("disabled", true);

  await click(button("inbox.review.result"));
  expect(titles()).toEqual(["Item a"]);
  await click(button("inbox.review.status.accepted"));
  await click(button("inbox.review.apply"));
  expect(sent(1)).toEqual(["inbox/items/pending/a"]);
  expect(host.querySelector(".inbox-apply-result")?.textContent).toContain("Routed 2");
});

it("leaves the word to the notice when an item has moved without a saved receipt", async () => {
  api.applyInboxDecisions.mockImplementation(async (_work: string, rows: InboxApplyDecision[]) =>
    rows.map(({ itemDir }) => ({ id: itemDir, decision: "accepted", ok: true, warning: "no receipt" })),
  );
  setError(null);
  await click(button("inbox.review.apply"));
  expect(button("inbox.review.applied")).toHaveProperty("disabled", true);
  expect(getError()).toBeNull();
});

it("shows nothing as applied when the inbox was busy for every item", async () => {
  busy.add("inbox/items/pending/a").add("inbox/items/pending/b");
  await click(button("inbox.review.apply"));
  expect(titles()).toEqual(["Item a", "Item b"]);
  expect(onApplied).not.toHaveBeenCalled();
  expect(button("inbox.review.applied")).toBeUndefined();
  expect(button("inbox.review.apply")).toHaveProperty("disabled", false);
});
