import { expect, test } from "bun:test";
import { sharedPluginDirs } from "../plugins/harness-claude/integrations/hooks/bridge.js";

test("the Mod finds the folders the tools plugin registers, and no other plugin folder", () => {
  const registered = "/home/a/.local/state/vendetta/tools/host/vendetta-tools/shared";
  const container = "/run/vendetta-tools/shared/";
  const value = [registered, "/home/a/.claude/plugins/other", "/x/shared/plugin", container].join(":");
  expect(sharedPluginDirs(value)).toEqual([registered, container]);
  expect(sharedPluginDirs(undefined)).toEqual([]);
});
