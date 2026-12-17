// What web draws of the kit's code colors and excerpts (fixtures/kit/highlight.json, excerpt.json).
import { render } from "@testing-library/react";
import { expect, test } from "vitest";
import { Markdown } from "./Markdown";

test("code shows the kit's runs, colored by kind, joined back to the code", () => {
  const { container } = render(<Markdown text={"```rust\nlet x = 42; // n\n```"} />);
  const code = container.querySelector("code")!;
  expect(code.textContent).toBe("let x = 42; // n");
  expect([...code.querySelectorAll("span")].map((s) => [s.className, s.textContent])).toEqual([
    ["tok-keyword", "let"],
    ["tok-number", "42"],
    ["tok-comment", "// n"],
  ]);
});

test("a long message collapses to the kit's blocks, from the end for progress", () => {
  const text = ["a".repeat(1000), "b".repeat(300), "c".repeat(200)].join("\n\n");
  const paragraphs = (el: HTMLElement) => [...el.querySelectorAll("p")].map((p) => p.textContent?.[0]);
  const head = render(<Markdown text={text} cut="start" collapsed onToggle={() => {}} />);
  expect(paragraphs(head.container)).toEqual(["a"]);
  expect(head.getByRole("button", { name: /Show more/ })).toBeTruthy();
  const tail = render(<Markdown text={text} cut="end" collapsed onToggle={() => {}} />);
  expect(paragraphs(tail.container)).toEqual(["b", "c"]);
  const short = render(<Markdown text={["a".repeat(300), "b".repeat(200)].join("\n\n")} cut="start" collapsed onToggle={() => {}} />);
  expect(paragraphs(short.container)).toEqual(["a", "b"]);
});
