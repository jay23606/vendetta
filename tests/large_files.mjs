#!/usr/bin/env node
// No large files in git: every tracked file stays under 500 KiB, or its own ceiling in
// fixtures/file_limits.mjs, and nothing under website/ is a video, audio, or archive.
// Those go to R2 (website/README.md, "Media").
// Reads the index, so it checks what would be committed. Node, not Python: the Linux CI
// runners have node and git alone.
import { execFileSync } from "node:child_process";
import { limit, MEDIA_EXT } from "./fixtures/file_limits.mjs";

const staged = execFileSync("git", ["ls-files", "-z", "--stage"], { maxBuffer: 1 << 30 });
const entries = [];
for (const record of staged.toString("utf8").split("\0")) {
  if (!record) continue;
  const tab = record.indexOf("\t");
  const [mode, oid] = record.slice(0, tab).split(" ");
  if (mode !== "160000") entries.push([oid, record.slice(tab + 1)]); // submodules have no blob
}
const sizes = execFileSync("git", ["cat-file", "--batch-check=%(objectsize)"], {
  input: entries.map(([oid]) => `${oid}\n`).join(""),
  maxBuffer: 1 << 30,
})
  .toString()
  .split(/\s+/)
  .filter(Boolean);
const problems = [];
entries.forEach(([, path], index) => {
  const size = Number(sizes[index]);
  if (size > limit(path)) problems.push(`${path}: ${size} bytes, over ${limit(path)}`);
  else if (path.startsWith("website/") && MEDIA_EXT.test(path)) problems.push(`${path}: media in git`);
});
if (problems.length) {
  console.error('Large files belong in R2 (website/README.md, "Media"), not git:');
  console.error(problems.join("\n"));
  process.exit(1);
}
console.log(`large_files: ${entries.length} tracked files, none over its limit`);
