// An audio file's player in a chat: a sound that fails, one that says no length, and how loud. What it plays: e2e/media.spec.ts.
import { act, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { Blob } from "../kit/models";
import { keptMedia } from "../model/kept";
import { store } from "../model/store";
import { screen, waitFor } from "../test/app";
import { AudioFile } from "./Media";

const blob = { id: "m-sound", mime: "audio/wav", size: 0.5, fileName: "chime.wav" } as Blob;
const sound = () => document.querySelector("audio")!;
const says = () => document.querySelector(".audio-file__player")!.textContent;
const press = (name: string) => act(async () => void fireEvent.click(screen.getByRole("button", { name })));
/** The element's own word: no sound plays here. */
const set = (name: string, value: unknown) => Object.defineProperty(sound(), name, { configurable: true, writable: true, value });

/** Each ask for its URL, answered in turn; past the end, it fails. */
function urls(...answers: ({ url: string; expires: number } | undefined)[]) {
  return vi.spyOn(store, "mediaUrl").mockImplementation(async () => answers.shift());
}
const later = () => Date.now() + 3_600_000;

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

test("Play loads a sound again after it failed", async () => {
  const asks = urls({ url: "data:audio/wav,1", expires: later() }, undefined, { url: "data:audio/wav,2", expires: later() });
  render(<AudioFile blob={blob} />);
  await press("Play");
  await waitFor(() => expect(sound()).toHaveAttribute("src", "data:audio/wav,1"));
  set("error", { code: 2 });
  await act(async () => void fireEvent.error(sound()));
  await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Press Play to try again"));
  await press("Play");
  expect(asks).toHaveBeenCalledTimes(3);
  expect(asks).toHaveBeenLastCalledWith("m-sound", true);
  await waitFor(() => expect(sound()).toHaveAttribute("src", "data:audio/wav,2"));
  expect(screen.queryByRole("alert")).toBeNull();
});

test("a sound that plays on keeps its controls when its next URL can't be had", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  // Its copy kept for next time asks for URLs of its own.
  vi.spyOn(keptMedia, "keep").mockImplementation(async () => undefined as never);
  const asks = urls({ url: "data:audio/wav,1", expires: Date.now() + 10 * 60_000 });
  render(<AudioFile blob={blob} />);
  await press("Play");
  await waitFor(() => expect(sound()).toBeInTheDocument());
  await act(async () => void (await sound().play()));
  await act(async () => void (await vi.advanceTimersByTimeAsync(6 * 60_000)));
  expect(asks).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByRole("button", { name: "Pause" })).toBeEnabled();
});

test("without a known length it says only how long it has played", async () => {
  urls({ url: "data:audio/wav,1", expires: later() });
  render(<AudioFile blob={blob} />);
  await press("Play");
  await waitFor(() => expect(sound()).toBeInTheDocument());
  set("currentTime", 5);
  act(() => void fireEvent.timeUpdate(sound()));
  expect(says()).toContain("0:05");
  expect(says()).not.toContain("/");
  expect(screen.queryByRole("slider", { name: "Position" })).toBeNull();
  set("duration", 8);
  act(() => void fireEvent.durationChange(sound()));
  expect(says()).toContain("0:05 / 0:08");
  expect(screen.getByRole("slider", { name: "Position" })).toHaveValue("5");
});

test("beside mute is how loud it plays, all the way down to muted", async () => {
  urls({ url: "data:audio/wav,1", expires: later() });
  render(<AudioFile blob={blob} />);
  await press("Play");
  const loud = await screen.findByRole("slider", { name: "Volume" });
  expect(loud).toHaveValue("1");
  fireEvent.change(loud, { target: { value: "0.4" } });
  expect(sound().volume).toBe(0.4);
  fireEvent.change(loud, { target: { value: "0" } });
  act(() => void fireEvent.volumeChange(sound()));
  await press("Unmute");
  expect(sound().volume).toBe(1);
  expect(sound().muted).toBe(false);
});
