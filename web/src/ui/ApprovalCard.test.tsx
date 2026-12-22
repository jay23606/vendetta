import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { cardOf } from "../kit/approval";
import type { Message, Topic } from "../kit/models";
import { ApprovalCard } from "./ApprovalCard";
import { TerminalAnswer } from "./chat/MessageBox";

test("a subagent's dialog names it and its command, and says where to answer", () => {
  const card = cardOf({ tool: "Bash", code: "mkdir -p exp", agent: "Adversarial review", terminal: true })!;
  render(<ApprovalCard card={card} message={{ buttons: [] } as unknown as Message} buttons={false} />);
  expect(screen.getByTestId("approval-agent")).toHaveTextContent("Subagent: Adversarial review");
  expect(screen.getByTestId("approval-code")).toHaveTextContent("mkdir -p exp");
  expect(screen.getByTestId("answerable-note")).toHaveTextContent("Answer it in the agent's terminal. Messages you send wait until its call is done.");
  expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
});

test("the bar over the message box names the call only where no card tells of it", () => {
  // The session's own call, which a subagent's dialog does not ask about.
  const info = { tools: [{ name: "Bash", detail: "cargo test", done: false }] } as unknown as Topic;
  const { rerender } = render(<TerminalAnswer topic="t" info={info} told />);
  expect(screen.getByRole("button", { name: "Open terminal" })).toBeInTheDocument();
  expect(screen.getByRole("alert")).not.toHaveTextContent(/cargo test|Answer it/);
  rerender(<TerminalAnswer topic="t" info={info} told={false} />);
  expect(screen.getByRole("alert")).toHaveTextContent(/cargo test.*Messages you send wait/);
});
