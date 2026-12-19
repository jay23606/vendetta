// Expandable tool calls and ordered Message.parts: in-place order of text, tool lines, and edit cards,
// on-demand tool_detail requests, loading state, status/input/output/truncation, absent detail,
// in-memory open-chat cache (and refresh of running calls), and showToolCalls/showLiveDiffs settings.
import { expect, test } from "vitest";
import { all, go, mock, openApp, sentFrames, waitFor, within } from "../test/app";

test("renders Message.parts in order with tool lines and live-diff cards in place", async () => {
  await openApp("#/topic/t1");
  await mock("/tool-parts?topic=t1");

  const partsEl = () => document.querySelector<HTMLElement>('.live-edit[data-edit="ka1"]')?.closest<HTMLElement>(".message-parts") ?? null;
  await waitFor(() => expect(partsEl()).not.toBeNull());

  // Direct children of .message-parts follow the exact order from fixtures/kit/tool_parts.json:
  // 1. text ("Looking.")
  // 2. tool (kr1: Read(src/a.rs))
  // 3. text ("Found it, fixing.")
  // 4. edit (ka1: src/a.rs)
  // 5. tool (kb2: Bash(cargo test))
  // 6. text (unkeyed Grep(old) + "Done.")
  const children = [...partsEl()!.children];
  expect(children).toHaveLength(6);
  expect(children[0]).toHaveClass("md");
  expect(children[0]).toHaveTextContent("Looking.");

  expect(children[1]).toHaveClass("tool-call");
  expect(children[1]).toHaveAttribute("data-tool-key", "kr1");
  expect(children[1]).toHaveTextContent("Read");
  expect(children[1]).toHaveTextContent("(src/a.rs)");

  expect(children[2]).toHaveClass("md");
  expect(children[2]).toHaveTextContent("Found it, fixing.");

  expect(children[3]).toHaveClass("live-edits");
  expect(children[3].querySelector('.live-edit[data-edit="ka1"]')).not.toBeNull();

  expect(children[4]).toHaveClass("tool-call");
  expect(children[4]).toHaveAttribute("data-tool-key", "kb2");
  expect(children[4]).toHaveTextContent("Bash");
  expect(children[4]).toHaveTextContent("(cargo test)");

  expect(children[5]).toHaveClass("md");
  expect(children[5]).toHaveTextContent("Grep");
  expect(children[5]).toHaveTextContent("Done.");
  // Unkeyed tool line stays static in markdown (not an expandable button).
  expect(children[5].querySelector(".tool-call__toggle")).toBeNull();
});

test("expands on demand, sends tool_detail, shows loading, input, output, status, and truncation notes", async () => {
  const frames = sentFrames(["tool_detail"]);
  const { user } = await openApp("#/topic/t1");
  await mock("/tool-parts?topic=t1&extra=1");

  const readCall = () => document.querySelector<HTMLElement>('.tool-call[data-tool-key="kr1"]');
  const failCall = () => document.querySelector<HTMLElement>('.tool-call[data-tool-key="kfail1"]');
  const truncCall = () => document.querySelector<HTMLElement>('.tool-call[data-tool-key="ktrunc1"]');
  const missCall = () => document.querySelector<HTMLElement>('.tool-call[data-tool-key="kmiss1"]');

  await waitFor(() => expect(readCall()).not.toBeNull());
  // Nothing fetched before the owner expands a line.
  expect(frames).toHaveLength(0);

  // Slow down the reply briefly so the loading state is visible.
  await mock("/tool-detail/delay?ms=60");
  const readBtn = within(readCall()!).getByRole("button");
  expect(readBtn).toHaveAttribute("aria-expanded", "false");

  await user.click(readBtn);
  expect(readBtn).toHaveAttribute("aria-expanded", "true");
  expect(within(readCall()!).getByRole("status")).toHaveTextContent("Loading details…");

  await waitFor(() => expect(readCall()!).toHaveAttribute("data-status", "ok"));
  expect(frames).toHaveLength(1);
  expect(frames[0]).toMatchObject({ type: "tool_detail", topic: "t1", key: "kr1" });
  expect(typeof frames[0].request).toBe("string");
  expect(readCall()!).toHaveTextContent('"file_path": "src/a.rs"');
  expect(readCall()!).toHaveTextContent("let n = 1;");
  expect(within(readCall()!).getByLabelText("Completed")).toBeInTheDocument();

  // Turn off delay for the remaining checks.
  await mock("/tool-detail/delay?ms=0");

  // Re-expanding a completed call uses the in-memory cache (no new wire request).
  await user.click(readBtn);
  expect(readBtn).toHaveAttribute("aria-expanded", "false");
  await user.click(readBtn);
  expect(readBtn).toHaveAttribute("aria-expanded", "true");
  expect(readCall()!).toHaveTextContent("let n = 1;");
  expect(frames).toHaveLength(1);

  // Failed tool call shows Failed status and error output.
  await user.click(within(failCall()!).getByRole("button"));
  await waitFor(() => expect(failCall()!).toHaveAttribute("data-status", "failed"));
  expect(failCall()!).toHaveTextContent("Failed");
  expect(failCall()!).toHaveTextContent("cargo clippy --all-targets -- -D warnings");
  expect(failCall()!).toHaveTextContent("error[E0308]: mismatched types");

  // Truncated input & output show both truncation notes.
  await user.click(within(truncCall()!).getByRole("button"));
  await waitFor(() => expect(truncCall()!).toHaveAttribute("data-status", "ok"));
  expect(truncCall()!).toHaveTextContent("Input truncated");
  expect(truncCall()!).toHaveTextContent("Output truncated");

  // Absent detail shows a quiet "Details unavailable" and keeps the tool line.
  await user.click(within(missCall()!).getByRole("button"));
  await waitFor(() => expect(missCall()!).toHaveTextContent("Details unavailable"));
  expect(missCall()!).toHaveTextContent("Read");
  expect(missCall()!).toHaveTextContent("(src/gone.rs)");
});

test("refreshes a running tool call when re-expanded and clears cache when leaving the chat", async () => {
  const frames = sentFrames(["tool_detail"]);
  const { user } = await openApp("#/topic/t1");
  await mock("/tool-parts?topic=t1&extra=1");

  const runCall = () => document.querySelector<HTMLElement>('.tool-call[data-tool-key="krun1"]');
  const readCall = () => document.querySelector<HTMLElement>('.tool-call[data-tool-key="kr1"]');
  await waitFor(() => expect(runCall()).not.toBeNull());

  // First expand: running with input only, no output yet.
  await user.click(within(runCall()!).getByRole("button"));
  await waitFor(() => expect(runCall()!).toHaveAttribute("data-status", "running"));
  expect(runCall()!).toHaveTextContent("Running");
  expect(runCall()!).toHaveTextContent("cargo test --workspace --no-fail-fast");
  expect(runCall()!.querySelector('[data-section="output"]')).toBeNull();
  expect(frames.filter((f) => f.key === "krun1")).toHaveLength(1);

  // Server completes the running call.
  await mock("/tool-detail/set?key=krun1&status=ok&output=all+passed");

  // Collapse and re-expand refreshes the running call.
  await user.click(within(runCall()!).getByRole("button"));
  await user.click(within(runCall()!).getByRole("button"));
  await waitFor(() => expect(runCall()!).toHaveAttribute("data-status", "ok"));
  expect(runCall()!).toHaveTextContent("all passed");
  expect(frames.filter((f) => f.key === "krun1")).toHaveLength(2);

  // Expand kr1 once so it is cached, then leave the chat and return: cache must be cleared.
  await user.click(within(readCall()!).getByRole("button"));
  await waitFor(() => expect(readCall()!).toHaveAttribute("data-status", "ok"));
  expect(frames.filter((f) => f.key === "kr1")).toHaveLength(1);

  go("#/");
  await waitFor(() => expect(document.querySelector(".message-parts")).toBeNull());

  go("#/topic/t1");
  await waitFor(() => expect(readCall()).not.toBeNull());
  await user.click(within(readCall()!).getByRole("button"));
  await waitFor(() => expect(frames.filter((f) => f.key === "kr1")).toHaveLength(2));
});

test("hides tool parts when showToolCalls is off while keeping text and live-diff cards", async () => {
  await openApp("#/topic/t1", { prefs: { showToolCalls: "false" } });
  await mock("/tool-parts?topic=t1");

  const partsEl = () => document.querySelector<HTMLElement>('.live-edit[data-edit="ka1"]')?.closest<HTMLElement>(".message-parts") ?? null;
  await waitFor(() => expect(partsEl()).not.toBeNull());
  expect(all(".tool-call")).toHaveLength(0);
  expect(document.querySelector('.live-edit[data-edit="ka1"]')).not.toBeNull();
  expect(partsEl()!).toHaveTextContent("Looking.");
  expect(partsEl()!).toHaveTextContent("Found it, fixing.");
  expect(partsEl()!).toHaveTextContent("Done.");
});

test("renders edit as an expandable tool line when showLiveDiffs is off", async () => {
  const frames = sentFrames(["tool_detail"]);
  const { user } = await openApp("#/topic/t1", { prefs: { showLiveDiffs: "false" } });
  await mock("/tool-parts?topic=t1");

  const editTool = () => document.querySelector<HTMLElement>('.tool-call[data-tool-key="ka1"]');
  await waitFor(() => expect(editTool()).not.toBeNull());
  expect(all(".live-edit")).toHaveLength(0);
  expect(editTool()!).toHaveTextContent("Edit");
  expect(editTool()!).toHaveTextContent("(src/a.rs)");

  await user.click(within(editTool()!).getByRole("button"));
  await waitFor(() => expect(editTool()!).toHaveAttribute("data-status", "ok"));
  expect(frames.at(-1)).toMatchObject({ type: "tool_detail", topic: "t1", key: "ka1" });
  expect(editTool()!).toHaveTextContent("Updated src/a.rs");
});

test("a long text part in a response with tool lines collapses and expands as plain text does", async () => {
  const { user } = await openApp("#/topic/t1");
  await mock("/tool-parts?topic=t1&long=1");
  const parts = () => document.querySelector<HTMLElement>('.tool-call[data-tool-key="kr1"]')?.closest<HTMLElement>(".message-parts") ?? null;
  await waitFor(() => expect(parts()).not.toBeNull());
  // A running response shows all of it, with a way to cut it.
  const less = () => within(parts()!).queryByRole("button", { name: "Show less" });
  await waitFor(() => expect(less()).not.toBeNull());
  expect(parts()!).toHaveTextContent("Line 79 of");
  await user.click(less()!);
  // Cut: the end of the long text goes behind a button, and the tool line stays a button.
  const more = () => within(parts()!).queryByRole("button", { name: "Show more" });
  await waitFor(() => expect(more()).not.toBeNull());
  expect(parts()!).not.toHaveTextContent("Line 79 of");
  expect(parts()!.querySelector('.tool-call[data-tool-key="kr1"]')).not.toBeNull();
  await user.click(more()!);
  await waitFor(() => expect(parts()!).toHaveTextContent("Line 79 of"));
});
