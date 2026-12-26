# Toolchain

Windows 11 x64, MSVC.

## Installed

| Tool | Version and location |
| --- | --- |
| rustup | 1.29.4 (winget `Rustlang.Rustup`) |
| Rust | 1.100.1; `1.100.1-x86_64-pc-windows-msvc` with rustfmt and clippy |
| Verus | 0.2026.12.20.7c69201, `%LOCALAPPDATA%\Programs\verus` (user PATH), bundled Z3 4.16.0 |
| verusfmt | 0.7.5: `cargo install verusfmt --version 0.7.5 --locked` |
| MSVC / SDK | VS Build Tools 2022 17.14, MSVC 14.44.35207, Windows SDK 10.0.26100.0 |
| Node.js / npm | 26.7.0 / 11.17.0; `web/package.json` requires 22.22.2, 24.15.0, or 26 and later |

Verus zip: `github.com/verus-lang/verus` release `0.2026.12.20.7c69201`, x86-win, SHA-256 `0373944e284447ed43ad71d5d8bab454914e15152028d66a828d4f186f9b4a98`.

## Shell setup

`VERUS_Z3_PATH` is set as a user variable. Without it, Cargo rebuilds `vstd` on every `cargo verus`
run (1.5-3 min). A shell started before setup needs:

```powershell
$env:VERUS_Z3_PATH = "$env:LOCALAPPDATA\Programs\verus\z3.exe"
$env:Path += ";$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\Programs\verus"
```

## Codex worktree hook

Codex runs [.codex/config.toml](../.codex/config.toml) only after both the
project and the hook are trusted, and skips it without a warning until then.
Once per machine, run `codex` in the primary checkout, trust the folder, then
run `/hooks` and trust the `PreToolUse` hook. Do this again after that hook
entry changes.

To check, ask Codex to add a 12-line `.rs` file there with `apply_patch`: the
hook must block it.

## Pins

Root `rust-toolchain.toml`, under `[toolchain]` (Verus requires exactly this Rust version):
`channel = "1.100.1"`, `components = ["rustfmt", "clippy"]`, `profile = "minimal"`.

- Core: `vstd = "=0.0.0-2026-12-20-0236"` (crates.io). Upgrade it together with the Verus binary.
- Commit `Cargo.lock` and `web/package-lock.json`.
- Web: exact versions in `web/package.json`. TypeScript 7.1.2 only; do not add
  an older TypeScript or force a peer range. Lint with oxlint.

`griddle-core` manifest; without `verify = true` Verus skips the crate:

```toml
[dependencies]
vstd = "=0.0.0-2026-12-20-0236"

[package.metadata.verus]
verify = true

[lints.rust]
unexpected_cfgs = { level = "warn", check-cfg = ['cfg(verus_only)', 'cfg(verus_keep_ghost)'] }
```

## Commands

| Purpose | Command |
| --- | --- |
| Build (checks no proofs) | `cargo build --workspace` |
| Test | `cargo test --workspace` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Format check | `cargo fmt --all --check` and `cargo verus fmt --check` (`rustfmt` skips `verus!` bodies) |
| Verify (gate) | `cargo verus verify -p griddle-core` |
| Verify (inner loop) | `cargo verus focus -p griddle-core` (skips dependency proofs; separate cache) |
| Verus flags | Append after `--`, e.g. `-- --rlimit 30 --time` |
| Web install, in `web/` | `npm ci` |
| Web checks, in `web/` | `npm run typecheck`, `npm run lint`, `npm test`, `npm run build` |
| Regenerate web API types | `$env:GRIDDLE_UPDATE_TYPES = 1; cargo test -p griddle-api; Remove-Item Env:GRIDDLE_UPDATE_TYPES` |

## React development

Keep the local Griddle host running, or start it with `.\run.cmd --no-open`.
In `web/`, run `npm.cmd ci` once and then `npm.cmd run dev`. Vite serves
`http://127.0.0.1:5173` and applies React and CSS edits as you save. The
development tab has its own browser session and drafts.

To sign in, run this from the repository root with the host running:

```powershell
$griddleLogin = cargo run --quiet -p griddle-cli -- open --print-url
if ($LASTEXITCODE -eq 0) {
    $griddleLoginUrl = [uri]($griddleLogin | ConvertFrom-Json).url
    Start-Process ('http://127.0.0.1:5173/' + $griddleLoginUrl.Fragment)
}
```

Vite forwards API requests to loopback port `17345` by default. For a host on
another loopback port, set `GRIDDLE_DEV_HOST_PORT` before starting Vite and pass
the matching `--host 127.0.0.1:<port>` before `open` in the CLI command.

## Check tiers

| Stage | Run |
| --- | --- |
| While editing | `.\check.cmd`: unit tests for changed crates, web types and tests. After changing order, auth, or secret behavior, also `cargo test -p <crate>`. For `griddle-core`, `cargo verus focus`. |
| Before review or commit | `.\check.cmd --full --base main`, which also runs the next two rows as needed. [Landing](../.claude/skills/land-branch/SKILL.md) runs it too |
| Add when `web/` or generated types changed | `npm run typecheck`, `npm run lint`, `npm test`, `npm run build` |
| Add when `crates/core`, its `vstd` pin, or Verus changed | `cargo verus fmt --check`, `cargo verus verify -p griddle-core` |
| Add when web dependencies changed | `npm audit` |
| Add when sign-in, the run script, or serving changed | One headless smoke test through `run.cmd --no-open` |

- Skip the Rust rows when only `web/` or docs changed.
- Apart from a task worktree's own `target/`, do not build into a new empty
  directory: it repeats every dependency build and proof. If a running host locks `target/debug`, use `--target-dir target/agent`
  and keep it between rounds.
- Run web commands from a path with an uppercase drive letter. Vitest finds no
  tests under `c:\`. If PowerShell blocks `npm.ps1`, call `npm.cmd`.

- A cached verify exits 0 and prints no result. Before the gate, force a report:
  `(Get-Item crates\core\src\lib.rs).LastWriteTime = Get-Date`
- Pass: exit 0 and `verification results:: N verified, 0 errors` for core. A failed proof exits 101.
- Cold times: first `verify` 3-7 min (`vstd`, 2408 items). Cached runs take seconds.

## Verus limits and patterns

Record every `external_body` and `assume_specification` in [trusted-base.md](trusted-base.md).

| Area | Behavior observed in a scratch workspace and what to do |
| --- | --- |
| `f64` | Exec arithmetic and comparisons have no usable postcondition (`r == a + b` fails). Keep floats out of core. |
| Integers | `checked_add/sub/mul` are specified. `abs`, `unsigned_abs`, `signum`, `div_euclid`, `rem_euclid` are unsupported: write verified helpers. |
| Division | Exec `/` matching spec `/` was proven for `x >= 0` only; specify negative rounding explicitly. |
| Nonlinear math | `assert(..) by (nonlinear_arith) requires ..;` |
| Traits | `spec fn` plus `requires`/`ensures` on trait methods works, including generics and `dyn`. |
| Derives | For `==` on integer newtypes and enums, derive `PartialEq, Eq, Structural`. Derived `<` has no spec: compare fields. Strings or custom `==`, `From`, `+`: implement `PartialEqSpecImpl`, `FromSpecImpl`, `AddSpecImpl`. |
| serde | Derives inside `verus!` fail unless the item has `#[verifier::external_derive]`. Prefer DTOs in `griddle-api`. |
| Iterators | `for x in it: v.iter()` with invariants on `it.index@`; `map().collect()` with a specified closure works. `max_by_key` and `windows` are unsupported; `sum` needs overflow proofs, so prefer a loop with `checked_add`. |
| Slices | `sort` and `sort_by_key` work; `binary_search` is unsupported. |
| Maps | A `HashMap`/`BTreeMap` parameter needs `requires hash_map_wf(m)` / `btree_map_wf(m)`, plus `broadcast use` of `group_hash_axioms` / `group_btree_axioms` (all under `vstd::std_specs::{hash, btree}`). A `#[verifier::type_invariant]` can carry it. |
| Strings | `==`, `clone`, `append`, `chars()` work; `format!` output is unspecified; `split`, `trim`, `parse` are unsupported. Parse outside core. |
| External types | `external_type_specification` plus `assume_specification`, or an `external_body` wrapper. A duplicate error means `vstd` already specifies it. |
| Async, locks | `async fn` contracts verify (core forbids async). `std::sync::Mutex` is unsupported. |
| Loops | Each needs `invariant` and `decreases` (`for` ranges infer the latter). |

## Untested

Release builds.
