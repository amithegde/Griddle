#!/usr/bin/env node
// PreToolUse hook for Claude Code (Edit, Write, NotebookEdit) and Codex
// (apply_patch): code changes belong in a task worktree.
//
// The primary checkout takes only Markdown, ignored files, and trivial changes:
// after the edit, at most TRIVIAL_LINES lines of code there may differ from
// HEAD in total, whoever changed them. `.agent/allow-primary-edits` lifts this
// for a day, for work the user wants finished in place. Shell commands that
// write files are not seen.
//
// Anything this cannot work out is allowed.

const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");

const TRIVIAL_LINES = 10;
const OVERRIDE = ".agent/allow-primary-edits";
const OVERRIDE_MS = 24 * 60 * 60 * 1000;

const git = (dir, ...args) =>
  execFileSync("git", ["-C", dir, ...args], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
  });

const split = (text) => (text ? text.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n") : []);

const read = (file) => {
  try {
    return fs.readFileSync(file, "utf8");
  } catch {
    return "";
  }
};

// How many lines differ, ignoring where they moved to.
function differing(before, after) {
  const left = new Map();
  for (const line of split(before)) left.set(line, (left.get(line) || 0) + 1);
  let added = 0;
  for (const line of split(after)) {
    if (left.get(line) > 0) left.set(line, left.get(line) - 1);
    else added++;
  }
  let removed = 0;
  for (const count of left.values()) removed += count;
  return Math.max(added, removed);
}

// The files a tool call changes. Each has the content it will have, or, when
// that is not known, `more` lines changed on top of what it has now.
function changes(input) {
  const tool = input.tool_input || {};
  const cwd = input.cwd || process.cwd();
  const name = tool.file_path || tool.notebook_path;
  if (name) {
    const file = path.resolve(cwd, name);
    if (typeof tool.content === "string") return [{ file, after: tool.content }];
    if (typeof tool.old_string !== "string") return [{ file, more: split(tool.new_source).length }];
    const lf = (text) => String(text).replace(/\r\n/g, "\n");
    const [now, from, to] = [read(file), tool.old_string, tool.new_string].map(lf);
    const after = tool.replace_all ? now.split(from).join(to) : now.replace(from, () => to);
    return [{ file, after }];
  }

  const found = [];
  let section;
  for (const line of String(tool.command || "").split(/\r?\n/)) {
    const header = /^\*\*\* (Add|Update|Delete) File: (.+)$/.exec(line);
    const move = /^\*\*\* Move to: (.+)$/.exec(line);
    if (header) {
      const file = path.resolve(cwd, header[2].trim());
      section = { file, kind: header[1], added: [], removed: 0 };
      found.push(section);
    } else if (move && section) {
      found.push({ file: path.resolve(cwd, move[1].trim()), kind: "Move", from: section.file, added: [], removed: 0 });
      section.kind = "Delete";
    } else if (section && line.startsWith("+")) {
      section.added.push(line.slice(1));
    } else if (section && line.startsWith("-")) {
      section.removed++;
    }
  }
  return found.map(({ file, kind, from, added, removed }) => {
    if (kind === "Add") return { file, after: added.join("\n") };
    if (kind === "Delete") return { file, after: "" };
    if (kind === "Move") return { file, after: read(from) };
    return { file, more: Math.max(added.length, removed) };
  });
}

// The primary checkout holding `file`, if it is one of this repository's.
function primaryOf(file, commonDir) {
  let dir = path.dirname(file);
  while (!fs.existsSync(dir) && path.dirname(dir) !== dir) dir = path.dirname(dir);
  let found;
  try {
    found = git(dir, "rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir", "--show-toplevel");
  } catch {
    return null; // Not in any repository.
  }
  const [gitDir, common, top] = found.trim().split(/\r?\n/);
  return same(common, commonDir) && same(gitDir, common) ? top : null;
}

function same(a, b) {
  const norm = (p) => {
    const full = fs.realpathSync.native(p);
    return process.platform === "win32" ? full.toLowerCase() : full;
  };
  return norm(a) === norm(b);
}

function isExempt(top, file) {
  if (/\.md$/i.test(file)) return true;
  try {
    git(top, "check-ignore", "-q", "--", file);
    return true;
  } catch {
    return false;
  }
}

const key = (file) => (process.platform === "win32" ? file.toLowerCase() : file);

const relative = (top, file) => path.relative(top, file).replace(/\\/g, "/");

// Lines of `change` that will differ from HEAD once it is made.
function size(top, change) {
  let committed = "";
  try {
    committed = git(top, "show", `HEAD:${relative(top, change.file)}`);
  } catch {
    // Not committed yet: every line is new.
  }
  if (change.more === undefined) return differing(committed, change.after);
  return differing(committed, read(change.file)) + change.more;
}

// Changed lines of code already uncommitted in files the edit leaves alone.
function pending(top, edited) {
  const counts = (file) => file && !/\.md$/i.test(file) && !edited.has(key(file));
  let total = 0;
  for (const row of git(top, "diff", "--numstat", "--no-renames", "-z", "HEAD").split("\0")) {
    const [added, removed, file] = row.split("\t");
    if (counts(file)) total += Math.max(Number(added) || 0, Number(removed) || 0);
  }
  for (const file of git(top, "ls-files", "--others", "--exclude-standard", "-z").split("\0")) {
    if (counts(file)) total += split(read(path.join(top, file))).length;
  }
  return total;
}

function overridden(top) {
  try {
    return Date.now() - fs.statSync(path.join(top, OVERRIDE)).mtimeMs < OVERRIDE_MS;
  } catch {
    return false;
  }
}

function main() {
  const input = JSON.parse(fs.readFileSync(0, "utf8"));
  const commonDir = git(__dirname, "rev-parse", "--path-format=absolute", "--git-common-dir").trim();

  let top;
  let count = 0;
  const edited = new Set();
  for (const change of changes(input)) {
    const primary = primaryOf(change.file, commonDir);
    if (!primary || isExempt(primary, change.file)) continue;
    top = primary;
    count += size(top, change);
    edited.add(key(relative(top, change.file)));
  }
  if (!top || overridden(top) || count + pending(top, edited) <= TRIVIAL_LINES) return;

  process.stdout.write(
    JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "PreToolUse",
        permissionDecision: "deny",
        permissionDecisionReason:
          `Blocked: with this edit, more than ${TRIVIAL_LINES} lines of code would be uncommitted in the primary checkout, which takes only Markdown and trivial changes. ` +
          "Create a task worktree and make the change there:\n" +
          "  powershell -ExecutionPolicy Bypass -File scripts/new-worktree.ps1 -TaskName <task-name>\n" +
          "See .claude/skills/new-worktree/SKILL.md. Do not work around this with shell writes.",
      },
    })
  );
}

try {
  main();
} catch {
  // Fail open.
}
