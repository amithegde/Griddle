# Griddle repository guide

- The Rust host owns business rules, state changes, and workflows. The
  TypeScript UI in `web/` presents the host API. Expose every UI workflow through
  that API so the CLI, MCP, and other clients can use it directly. Follow
  [architecture.md](docs/architecture.md).
- Keep `griddle-core` pure and Verus-verified. Route floating-point pricing
  through `griddle-pricing`.
- Keep secrets out of the repository and logs. Follow the Schwab token
  [storage and export rules](docs/architecture.md#schwab-token). Exercise order
  flows with Paper or a mock broker unless the user authorizes live execution.
- Review the final candidate before declaring implementation complete.
  Publish only with user authorization.
- Use `git grep` for tracked source. Use `rg` when untracked files matter.
  Scope reads and filter output at the source.

## Worktrees

- Change code only in a task worktree under `.claude/worktrees/`. The primary
  checkout takes Markdown changes and trivial ones: at most 10 uncommitted
  lines of code in total.
- Write files with the editing tool (`apply_patch` in Codex), not shell
  commands: the worktree hook sees only the former.
- Leave uncommitted work in the primary checkout as it is: it may be another
  agent's.
- Land on local `main` with `scripts/land-branch.ps1`, never with a merge
  commit.

## Skill gates

Read the canonical skill before the corresponding work.

| Before | Skill |
| --- | --- |
| Creating or editing agent guidance | [write-guidance](.claude/skills/write-guidance/SKILL.md) |
| Using the `griddle` CLI to drive the host | [griddle-cli](.claude/skills/griddle-cli/SKILL.md) |
| Implementing a scoped change | [implement](.claude/skills/implement/SKILL.md) |
| Changing code | [new-worktree](.claude/skills/new-worktree/SKILL.md) |
| Merging finished work into `main` | [land-branch](.claude/skills/land-branch/SKILL.md) |
| Adding, changing or reviewing anything visible in `web/` | [ux-design](.claude/skills/ux-design/SKILL.md) |
| Editing code or running its checks | [dev-discipline](.claude/skills/dev-discipline/SKILL.md) |
| Writing or changing a business rule, state transition, or shared function | [write-contracts](.claude/skills/write-contracts/SKILL.md) |
| Planning, writing or changing tests | [write-tests](.claude/skills/write-tests/SKILL.md) |
| Reviewing or accepting implementation | [perform-code-review](.claude/skills/perform-code-review/SKILL.md) |
| Reviewing a boundary crossing | [code-review-focus-areas](.claude/skills/code-review-focus-areas/SKILL.md) |
| Changing verified code, specs, proofs, or trust | [verus-verification](.claude/skills/verus-verification/SKILL.md) |
| Creating or amending a commit | [commit-style](.claude/skills/commit-style/SKILL.md) |

Cargo members live in `crates/`, the web app in `web/`, and technical specs in
`docs/`. Keep skills in `.claude/skills/` and their pointers in
`.agents/skills/`.

Use [toolchain.md](docs/toolchain.md) for setup, build, test, and verification.
