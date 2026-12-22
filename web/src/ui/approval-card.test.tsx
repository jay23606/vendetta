// An approval's card: a command or an edit shows whole, and one far longer says how many lines it keeps folded.
import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { openApp } from "../test/app";

/** The card of an approval still open, drawn alone. */
async function card(approval: object) {
  await openApp("#/");
  const [{ ApprovalCard }, { cardOf }] = await Promise.all([import("./ApprovalCard"), import("../kit/approval")]);
  type Props = Parameters<typeof ApprovalCard>[0];
  const message = { id: "1", topic: "t3", buttons: [], approval } as unknown as Props["message"];
  return render(<ApprovalCard card={cardOf(message.approval)!} message={message} buttons={false} />);
}
const lines = (count: number, of = "echo") => Array.from({ length: count }, (_, i) => `${of} ${i + 1}`).join("\n");

test("a command shows up to fourteen lines whole; a longer one shows twelve and how many more", async () => {
  const short = await card({ tool: "Bash", code: lines(14) });
  expect(short.getByTestId("approval-code")).toHaveTextContent(/echo 14$/);
  expect(screen.queryByRole("button", { name: /more lines$/ })).toBeNull();
  short.unmount();

  const long = await card({ tool: "Bash", code: lines(17) });
  expect(long.getByTestId("approval-code")).toHaveTextContent(/echo 12$/);
  fireEvent.click(long.getByRole("button", { name: "Show 5 more lines" }));
  expect(long.getByTestId("approval-code")).toHaveTextContent(/echo 17$/);
  fireEvent.click(long.getByRole("button", { name: "Show less" }));
  expect(long.getByTestId("approval-code")).toHaveTextContent(/echo 12$/);
});

test("a long edit folds the same", async () => {
  const edit = await card({ tool: "Edit", path: "notes.md", old: "", new: lines(20, "line") });
  const shown = () => edit.container.querySelectorAll(".approval-card__diff-line").length;
  const folded = shown();
  expect(folded).toBe(12);
  fireEvent.click(edit.getByRole("button", { name: /^Show \d+ more lines$/ }));
  expect(shown()).toBeGreaterThanOrEqual(20);
});
