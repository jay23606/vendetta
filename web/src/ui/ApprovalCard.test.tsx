import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { cardOf } from "../kit/approval";
import type { Message } from "../kit/models";
import { ApprovalCard } from "./ApprovalCard";

test("a subagent's dialog names it and its command, and says where to answer", () => {
  const card = cardOf({ tool: "Bash", code: "mkdir -p exp", agent: "Adversarial review", terminal: true })!;
  render(<ApprovalCard card={card} message={{ buttons: [] } as unknown as Message} place="alone" buttons={false} />);
  expect(screen.getByTestId("approval-agent")).toHaveTextContent("Subagent: Adversarial review");
  expect(screen.getByTestId("approval-code")).toHaveTextContent("mkdir -p exp");
  expect(screen.getByTestId("answerable-note")).toHaveTextContent("Answer it in the agent's terminal. Messages you send wait until its call is done.");
  expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
});
