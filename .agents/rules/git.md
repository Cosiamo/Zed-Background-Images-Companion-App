---
trigger: model_decision
description: "Git branching, canary/release promotion flow, tagging, commit message formatting, repository hygiene, verification gates, and push/merge safety rules. Load whenever creating or switching branches, staging or committing changes, cutting releases, tagging, organizing commits, or preparing pushes, merges, and pull requests."
---

# Git Workflow & Organization Rules

## Branches
- **Never commit directly to `master`, `canary`, or any `release/<MAJOR>.<MINOR>` branch.** Always make changes on a dedicated topic branch and integrate them via merge/PR (only merges and tags occur on `master`, `canary`, and `release/*`).
- **Default base branch:** Fork topic branches from **`canary`** (the single long-lived rolling integration branch), unless creating a stabilization fix, urgent production fix, backport fix, or version/archive chore off `release/<MAJOR>.<MINOR>`.
- **Naming conventions:**
  - **Topic branches:** `<type>/<snake_case>` using lowercase letters, digits, and underscores.
    - Standard prefixes: `feature/`, `fix/`, `tooling/`, `refactor/`, `docs/`, `test/`, `chore/`.
    - Examples: `feature/window_discovery`, `tooling/git_rules`, `fix/maximize_bounds`, `chore/bump_version_0_4_1`.
  - **Integration branch:** `canary` (rolling; not version-numbered).
  - **Release branches:** `release/<MAJOR>.<MINOR>` (e.g., `release/0.1`, `release/0.2`), retained while their major line is active; after the next major release ships, retire earlier minor branches of the previous major line and keep only its final `release/<MAJOR>.<lastMINOR>` branch.
- **Single-purpose scope:** Keep each branch focused on one coherent goal. Do not mix unrelated features, refactors, or tooling changes on the same branch.
- **Check state first:** Inspect `git status`, `git branch -a`, and `git worktree list` before switching, creating, or deleting branches so active worktrees and uncommitted edits are never disturbed.

## Promotion & Releases
- **Standard promotion flow:** `<topic>` → `canary` → `release/<MAJOR>.<MINOR>` (one promoted topic per patch tag: `.0`, `.1`, `.2`, …) → `master` → back-merge into `canary`
- **Releases (major, minor & per-topic patch progression — `<MAJOR>.<MINOR>.<PATCH>`):**
  1. Complete and verify each `<topic>` branch forked from `canary`, then merge `<topic>` into `canary`.
  2. Promote topics from `canary` onto `release/<MAJOR>.<MINOR>` one topic at a time so each promoted topic iterates the patch version:
     - When the first `<topic>` for a new minor/major release line is merged into `canary`, fork `release/<MAJOR>.<MINOR>` from `canary`.
     - For each subsequent `<topic>` belonging to that release line, merge `<topic>` into `canary`, then merge `canary` into `release/<MAJOR>.<MINOR>` preserving merge commits (`--no-ff`).
  3. After each topic promotion into `release/<MAJOR>.<MINOR>`, branch a short-lived `chore/bump_version_<MAJOR>_<MINOR>_<PATCH>` branch off `release/<MAJOR>.<MINOR>` to bump `version` in `Cargo.toml` and `Cargo.lock` to the next SemVer patch (`<MAJOR>.<MINOR>.0` for the first topic on the release line, then `.1`, `.2`, … — strictly higher than the previous tag on that line and higher than `master` for the active line), merge it into `release/<MAJOR>.<MINOR>` via PR/merge (`--no-ff`), delete the short-lived `chore/bump_version_*` branch once merged (never commit directly to `release/<MAJOR>.<MINOR>`), and create the annotated SemVer tag on `release/<MAJOR>.<MINOR>` matching `Cargo.toml`'s `version` (e.g., `git tag -a v0.4.0 release/0.4 -m "Release v0.4.0"`, then `v0.4.1`, `v0.4.2`).
  4. Once the release line's topics are promoted and tagged on `release/<MAJOR>.<MINOR>`, merge `release/<MAJOR>.<MINOR>` into `master` preserving merge commits (`--no-ff`) so `master` always has the latest stable code and inherits every `v<MAJOR>.<MINOR>.*` tag in its ancestry.
  5. Back-merge `master` (or `release/<MAJOR>.<MINOR>`) into `canary` (`--no-ff`) so the final version bump, release fixes, and full tag ancestry stay in sync.
- **Stabilization & urgent fixes on the active release line (while `release/<MAJOR>.<MINOR>` is the current release line on `master`):**
  - Branch `fix/<snake_case>` from `release/<MAJOR>.<MINOR>`, merge into `release/<MAJOR>.<MINOR>` via PR, bump the patch version (`<MAJOR>.<MINOR>.<PATCH>`) in `Cargo.toml` and `Cargo.lock` via a short-lived `chore/bump_version_*` branch merged into `release/<MAJOR>.<MINOR>`, merge `release/<MAJOR>.<MINOR>` into `master` (`--no-ff`), create the annotated `v<MAJOR>.<MINOR>.<PATCH>` tag on `release/<MAJOR>.<MINOR>`, and back-merge `master` into `canary` (`--no-ff`).
- **Older-line backport patches (once a newer minor/major line is on `master`):**
  - Merge `fix/<snake_case>` and a short-lived `chore/bump_version_*` patch bump (`Cargo.toml` and `Cargo.lock` set to `<MAJOR>.<MINOR>.<PATCH>`) into `release/<MAJOR>.<MINOR>` via PR, then create the annotated `v<MAJOR>.<MINOR>.<PATCH>` tag directly on `release/<MAJOR>.<MINOR>`.
  - **Do not merge older `release/<MAJOR>.<MINOR>` branches over a newer `master`.** Cherry-pick the fix onto a `fix/<snake_case>` branch off `canary` if it is also needed on the main development line.
- **Retiring older release branches on a major version bump:**
  - Retain all `release/<MAJOR>.<MINOR>` branches for the current major line while it is active.
  - Once the next major release ships (`<MAJOR+1>.0.0` on `release/<MAJOR+1>.0` merged into `master`), delete the earlier minor branches for the previous major line (`release/<MAJOR>.0`, `release/<MAJOR>.1`, …) with explicit user confirmation, keeping only the final minor branch (`release/<MAJOR>.<lastMINOR>`) as the archive branch for that major series.
  - All previous `v<MAJOR>.*` annotated tags remain preserved in Git, and all active-line tags are already ancestors of `release/<MAJOR>.<lastMINOR>`. If an earlier minor branch has unmerged backport commits that should also appear in `release/<MAJOR>.<lastMINOR>`'s log, link its history first without modifying files (`chore/` branch off `release/<MAJOR>.<lastMINOR>` with `git merge -s ours release/<MAJOR>.<olderMINOR>`, merged via PR with `--no-ff`) before deleting the older branch.
- **Merge strategy:**
  - Topic branches into `canary`, or `fix/` / `chore/` branches into `release/<MAJOR>.<MINOR>`: either standard merge (`--no-ff`) or squash merge is acceptable (except a `chore/` branch carrying a `-s ours` archive merge, which must preserve merge commits via `--no-ff`).
  - Promotion and back-merge branches (`canary` → `release/<MAJOR>.<MINOR>`, `release/<MAJOR>.<MINOR>` → `master`, and back-merges into `canary`): **always preserve merge commits** (standard merge / `--no-ff`). Never squash-merge between promotion branches so Git preserves shared ancestry, tag inheritance, and avoids duplicate merge conflicts.

## Commits
- **Message format:**
  - **Subject line:** Use a subsystem/scope prefix in `<Scope>: <Summary>` format — a capitalized short area name followed by `: ` and a capitalized, concise summary (aim for ≤ 72 characters total, no trailing period), matching the repository's present-tense style (e.g., `Tracker: Discovers and filters top-level Zed windows`, `Renderer: Adds Direct2D image decoding pipeline`, `Git rules: Adds branching and release workflow rules`). Merge, back-merge, and revert commits (`Merge ...`, `Back-merge ...`, `Revert ...`) do not require a scope prefix.
  - **Scopes:** Prefer a consistent short area name for common subsystems (`Tracker`, `Backdrop`, `Renderer`, `Config`, `Tray`, `Dialog`, `App`, `CLI`, `Build`, `Docs`, `Tests`, `Git`, `CI`, `Release`, `Git rules`), or use another concise area name when a change falls outside these.
  - **Body:** Blank line followed by 1–2 brief paragraphs explaining *what* changed, *why*, and any notable behavior, documentation, or test coverage updates.
- **Atomic commits:** Keep each commit scoped to one logical change. Do not bundle unrelated edits into a single commit.
- **Explicit staging:** Stage files deliberately by path (`git add <paths>`) and review `git status` and `git diff --staged` before committing; avoid blanket `git add -A` or `git add .` that could pick up stray or unrelated files.

## Repository Organization & Hygiene
- **Keep generated and local artifacts untracked:** Never commit build outputs, compiled binaries, or local tool scratch directories (`target/`, `*.log`, `.superpowers/`).
- **Respect existing layout:** Place Rust source code under `src/`, unit tests inside `#[cfg(test)]` modules in `src/` (or integration tests under `tests/`), user documentation in `README.md` / `docs/`, and Antigravity rules/skills under `.agents/`.

## Verification Before Commit & PR
- **Before committing code changes:** Run `cargo check` and `cargo test` and confirm both pass. (Pure documentation or rule-only commits do not need a test run; state what was verified.)
- **Before opening or merging a pull request or cutting a release (with code changes):** Also run `cargo build --release` and `cargo test` and confirm the release binary builds cleanly and all tests pass.

## Approval & Safety Guardrails
- **Require explicit user confirmation before:**
  - Pushing branches or tags to any remote (`git push`, `git push --tags`)
  - Creating release tags (`git tag`)
  - Merging branches or opening/merging pull requests
  - Rewriting history (`git commit --amend`, `git rebase`, `git reset --hard`, `git push --force` / `--force-with-lease`)
  - Deleting branches or discarding local changes (`git restore`, `git checkout --`, `git clean`) — delete short-lived `chore/bump_version_*` branches once merged when confirmed, and retain active `release/<MAJOR>.<MINOR>` branches plus the final `release/<MAJOR>.<lastMINOR>` branch of each past major line
- **Never bypass hooks** (`--no-verify`) unless explicitly instructed by the user.
