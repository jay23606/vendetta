// Home's projects as the server lists them (docs/app-protocol.md, Chat list): shown in its order,
// with exited chats hidden and a search kept in it, and a sandbox project's sandbox as the client knows it.
// The order itself is the server's: crates/list-order's tests.
import { describe, expect, it } from "vitest";
import { homeTree, projectSummaries } from "./projects";
import type { HistoryEntry } from "./support";
import { apply, changedProjectJobs, emptyState, tree, withSandboxes } from "./chatState";
import type * as Wire from "./wire";

const sandbox = (name: string, state: Wire.SandboxProjectState = "running"): Wire.SandboxProject => ({ name, state, repo: `/home/nora/projects/${name}`, origin: "new", image_current: true, memory: "4g", agents: 0 });
const job = (id: string, state: Wire.JobState, target = "soup", kind: Wire.JobKind = "project_create"): Wire.Job => ({ id, kind, target, steps: ["config", "ready"], state, started_ms: 1 }) as Wire.Job;
const topic = (id: string, title: string, state: Wire.TopicState, group: string, created_ms: number): Wire.Topic => ({ id, title, state, group, master: false, manager: false, read: "0", created_ms, muted: false, kept: false, ephemeral: false, reload_pending: false });
const row = (topic: string, depth = 0, band: Wire.ListBand = "live"): Wire.ListRow => ({ topic, depth, band });

/** A state as a snapshot leaves it, with the server's list. */
function received(list: Wire.ChatList, topics: Wire.Topic[] = [], groups: Wire.Group[] = []) {
  return apply(emptyState(), {
    type: "snapshot",
    epoch: "e1",
    seq: 1,
    device: "d1",
    features: { personal_hub: false, narration: false, narration_rewrite: false, voice_max_seconds: 900 },
    groups,
    topics,
    messages: [],
    root_read: "0",
    queues: [],
    list,
  })[0];
}

describe("home's sandbox projects with no chats", () => {
  const list = (...names: string[]): Wire.ChatList => ({ sections: [{ id: "chats", title: "Chats", rows: [] }, ...names.map((name) => ({ id: `project:${name}`, title: name, rows: [] }))] });

  it("say how each sandbox is, from the sandbox list and the jobs, in the list's order", () => {
    const state = { ...received(list("garden", "soup", "stew", "shop")), jobs: [job("j1", "running", "soup"), job("j2", "failed", "stew")] };
    const home = withSandboxes(tree(state), state, [sandbox("shop"), sandbox("garden", "stopped"), sandbox("soup", "absent"), sandbox("stew", "absent")]);
    expect(home.sections.map((s) => [s.title, s.status])).toEqual([
      ["Chats", undefined],
      ["garden", "stopped"],
      ["soup", "building"],
      ["stew", "failed"],
      ["shop", "running"],
    ]);
    expect(home.sections[1].group?.sandbox).toEqual({ name: "garden", state: "stopped" });
    // A create job that is done is ready, though the list a moment behind still says absent.
    const done = { ...received(list("soup")), jobs: [job("j3", "done", "soup")] };
    expect(withSandboxes(tree(done), done, [sandbox("soup", "absent")]).sections.map((s) => s.status)).toEqual([undefined, "running"]);
    // With no create running, as after a restart cut one off, it was never finished: never building for good.
    const none = received(list("half"));
    expect(withSandboxes(tree(none), none, [sandbox("half", "absent")]).sections.map((s) => s.status)).toEqual([undefined, "failed"]);
    // Right after the worker starts, one not read yet reads starting, never unfinished, and has no sandbox mark yet.
    const starting = withSandboxes(tree(none), none, [sandbox("half", "starting")]).sections[1];
    expect([starting.status, starting.group?.sandbox]).toEqual(["starting", undefined]);
    // One being made again on a new image reads updating, though the list meanwhile says absent or unavailable.
    const recreating = { ...received(list("garden", "shop")), jobs: [job("j4", "running", "garden", "sandbox_recreate")] };
    expect(withSandboxes(tree(recreating), recreating, [sandbox("garden", "absent"), sandbox("shop", "updating")]).sections.map((s) => s.status)).toEqual([undefined, "updating", "updating"]);
  });

  it("rereads the projects as a project job starts and ends, once each, for whose they are", () => {
    expect(changedProjectJobs([], [job("j0", "running")])).toEqual([undefined]);
    expect(changedProjectJobs([job("j0", "running")], [{ ...job("j0", "running"), step: "ready" }])).toEqual([]);
    expect(changedProjectJobs([job("j1", "running")], [job("j1", "done")])).toEqual([undefined]);
    expect(changedProjectJobs([job("j1", "done")], [job("j1", "done")])).toEqual([]);
    expect(changedProjectJobs([], [{ ...job("j2", "done"), person: "ana" }])).toEqual(["ana"]);
    expect(changedProjectJobs([job("j3", "running", "ana", "people_add")], [job("j3", "done", "ana", "people_add")])).toEqual([]);
  });
});

describe("home in the server's order", () => {
  const groups: Wire.Group[] = [
    { id: "g-v", name: "vendetta" },
    { id: "g-shop", name: "shop" },
    { id: "g-ana", name: "recipes", shared_by: "Ana" },
  ];
  // An order no client sort would make: the project with the oldest chats first, an older chat above a newer one,
  // an exited chat above a running one, and a project only the history knows between two with chats.
  const list: Wire.ChatList = {
    sections: [
      { id: "chats", title: "Chats", rows: [] },
      { id: "g-shop", title: "shop", rows: [row("s1")] },
      { id: "project:notes", title: "notes", rows: [] },
      { id: "g-v", title: "vendetta", rows: [row("v2", 0, "exited"), row("v1"), row("v3", 1)] },
      { id: "g-ana", title: "recipes", rows: [] },
    ],
  };
  const state = received(list, [topic("v1", "Newest work", "running", "g-v", 90), topic("v2", "Older", "exited", "g-v", 80), topic("v3", "Its member", "idle", "g-v", 95), topic("s1", "Cart", "idle", "g-shop", 10)], groups);
  const titles = (t: ReturnType<typeof tree>) => t.sections.map((s) => s.title);

  it("shows the list as given, each section's rows in its order beneath their managers", () => {
    const home = homeTree(state, []);
    expect(titles(home)).toEqual(["Chats", "shop", "notes", "vendetta", "recipes · Ana"]);
    expect(home.sections[3].rows.map((r) => [r.topic.id, r.depth, r.above])).toEqual([
      ["v2", 0, []],
      ["v1", 0, []],
      ["v3", 1, ["v1"]],
    ]);
    const history: HistoryEntry[] = [{ id: "h1", title: "notes", provider: "claude", project: "notes", state: "exited", exited: true, updatedMs: 5, conversationKey: "c1", muted: false, kept: false, ephemeral: false }];
    expect(projectSummaries(state, home, history).map((p) => [p.name, p.exited])).toEqual([
      ["Chats", 0],
      ["shop", 0],
      ["notes", 1],
      ["vendetta", 1],
      ["recipes · Ana", 0],
    ]);
  });

  it("hides exited chats in place, keeping every section", () => {
    const shown = tree(state, "", false);
    expect(titles(shown)).toEqual(titles(tree(state)));
    expect(shown.sections[3].rows.map((r) => [r.topic.id, r.depth])).toEqual([
      ["v1", 0],
      ["v3", 1],
    ]);
  });

  it("keeps the order in a search, which finds a chat's title or a project's name", () => {
    expect(titles(tree(state, "old"))).toEqual(["vendetta"]);
    expect(tree(state, "old").sections[0].rows.map((r) => r.topic.id)).toEqual(["v2"]);
    expect(titles(tree(state, "not"))).toEqual(["notes"]);
    expect(titles(tree(state, "cart"))).toEqual(["shop"]);
  });

  it("is a project's page: that section, its search over titles", () => {
    expect(tree(state, "", true, { project: "vendetta" }).sections.map((s) => s.rows.map((r) => r.topic.id))).toEqual([["v2", "v1", "v3"]]);
    expect(tree(state, "member", true, { project: "vendetta" }).sections[0].rows.map((r) => r.topic.id)).toEqual(["v1", "v3"]);
    expect(tree(state, "", true, { project: "recipes · Ana" }).sections.map((s) => s.id)).toEqual(["g-ana"]);
  });
});
