import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { cardOf, terminalApproval } from "../kit/approval";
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
  expect(screen.queryByText(/cargo test|Answer it/)).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  rerender(<TerminalAnswer topic="t" info={info} told={false} />);
  expect(screen.getByRole("alert")).toHaveTextContent(/cargo test.*Messages you send wait/);
});

test("a chat whose agent waits says where to answer from its open cards", () => {
  const card = (approval: object) => ({ approval: { tool: "Bash", ...approval } }) as unknown as Message;
  const says = (...messages: Message[]) => terminalApproval(messages, (m) => !m.approval?.terminal);
  expect(says()).toBe("untold");
  expect(says(card({ decision: "allowed" }), card({ terminal: true, decision: "closed" }))).toBe("untold");
  expect(says(card({ terminal: true }))).toBe("told");
  expect(says(card({}))).toBeUndefined();
});
