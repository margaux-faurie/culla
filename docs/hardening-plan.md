# Repository hardening plan

Status: items A to G accepted in outline by Margaux in chat on 28 Dec 2026; the details below are proposed by the agent ([ADR 0030](adr/0030-agent-review-audit-trail-and-ci-security-review.md), [ADR 0031](adr/0031-claude-review-actions-in-ci.md)). Each item is one PR or one settings change. Items marked *protected* change paths the edit hook protects (`.github/workflows/`, `scripts/ci/`, `deny.toml`, `.claude/agents/`) and wait for a session started with `CULLA_ALLOW_PROTECTED_EDITS=1`. Items marked *settings* are GitHub repository settings that only Margaux can change: agent sessions cannot write them.

## Already in place

CLAUDE.md, three read-only reviewer agents, skills, the protected-path, format and stop hooks, Claude Code permission denials, a ruleset on main (squash only, linear history, code-owner review, seven required checks), CodeQL (Rust, TypeScript, Actions), OpenSSF Scorecard, cargo-deny, Dependabot with a seven-day cooldown, actions pinned by SHA, secret scanning with push protection, the threat model, SECURITY.md and the incident response plan.

## Items

| # | Change | Kind | State |
|---|---|---|---|
| A1 | `review-pr` skill: run the reviewers and post each verdict on the PR with a machine-readable marker | repo | done |
| A2 | CI check `Agent reviews`: fails unless every reviewer the diff calls for has an `approve` marker for the head SHA (trust rules below); then make it a required check | protected, then settings | to do |
| B1 | `anthropics/claude-code-security-review` on pull requests from this repository only, action pinned by SHA, `CLAUDE_API_KEY` secret | protected, secret | to do |
| B2 | `anthropics/claude-code-action` on request, behind a protected environment with Margaux as required reviewer, on PRs from this repository only | protected, secret, settings | to do |
| C | Ruleset on main: add CodeQL as a required check, require branches to be up to date (strict), require review threads to be resolved | settings | to do |
| D | Secret scanning: turn on non-provider patterns and validity checks | settings | to do |
| E | Dependabot alert 1 (`glib` 0.18, GHSA-wrw7-89jp-8q8g). Proposed by the agent, awaiting Margaux: dismiss as tolerable risk; an `[advisories] ignore` entry with its RUSTSEC id and a reason in `deny.toml`; a CI step that fails if glib enters the Windows graph | settings, protected | proposed |
| F1 | zizmor (GitHub Actions linter) in CI | protected | to do |
| F2 | Weekly scheduled fuzz run of every target, crashes uploaded as artifacts ([testing.md](testing.md) section 7) | protected | to do |
| G | CycloneDX SBOM in the release assets ([SPEC.md](SPEC.md) section 10, [roadmap.md](roadmap.md) M6) | docs now, protected at M6 | planned |

## Notes

- **A2 is an audit trail, not a security control.** The verdicts are posted under the same GitHub identity that opens the PR, so the check shows that a review was recorded, not that it was independent. Margaux's code-owner review stays the gate for protected paths.
  - The script counts a marker only when all of these hold: the marker is the comment's first line; the comment's author is an allowlisted login (`margaux-faurie`, or a dedicated bot account if one is added); the comment was never edited (`created_at` equals `updated_at`); the marker's `sha` is the PR's current head SHA.
  - It is a small std-only Python script in `scripts/ci/`. The workflow checks it out explicitly from the default branch (`ref: ${{ github.event.repository.default_branch }}`, `persist-credentials: false`), so a PR cannot change the script it is judged by; a PR that changes the workflow file itself still needs Margaux's code-owner review of `/.github/`. It reads the PR's changed files and comments through the GitHub API only and never checks out or runs PR code. No `${{ github.event.* }}` value is interpolated into `run:`: event data goes through `env:` or the API, because any GitHub user can comment.
  - It runs on `pull_request` and on `issue_comment`. An `issue_comment` run uses the default branch's commit, so the script reports through a commit status on the head SHA (`statuses: write`, `pull-requests: read`, nothing else). The ruleset requires that status with GitHub Actions as its expected source, so a status posted with a personal token (an agent's `gh`) does not satisfy it.
  - Which reviewers a PR needs is defined once, as path globs in a file in `scripts/ci/`, read by both the script and the `review-pr` skill; the skill may add a reviewer on top ("unsure: run it"), never drop one.
- **B1 and B2.** The actions are not hardened against prompt injection, so they never run on code from forks ([ADR 0031](adr/0031-claude-review-actions-in-ci.md)).
  - B1 runs on `pull_request` only when `github.event.pull_request.head.repo.full_name == github.repository` and `github.actor != 'dependabot[bot]'` (Dependabot runs get only Dependabot secrets; the key is never added there). Its job may only read the code and comment.
  - B2 cannot be gated on a commenter's login: agent sessions post under Margaux's login, and a review comment quoting diff text could contain `@claude`. So B2's job runs in a protected environment whose only required reviewer is Margaux, and the API key is an environment secret: every run waits for her click in GitHub. It also checks, through the API before any checkout, that the PR's head repository is this repository.
  - Both workflows set `permissions: {}` at the top, grant each job only what it needs, and check out with `persist-credentials: false`. The key is a dedicated key with a spending limit, rotated through the incident response plan if exposed. Outside PRs are not merged anyway (ADR 0026). The key is billed per run and is optional: A1 and A2 work without it.
- **E.** `glib` 0.18 comes only through Tauri's Linux webview stack (gtk 0.18, webkit2gtk), and the unsound iterator could be reached through those crates. The case for tolerating it rests only on this: it is Linux-only, and Linux builds exist only for development and CI and are never distributed (Culla ships for Windows; Linux CI does not build `culla-app`). Because a `deny.toml` ignore applies to every target, a CI step (`cargo tree --target x86_64-pc-windows-msvc -i glib` must find nothing) keeps the ignore from hiding a Windows exposure. The fix is in glib 0.20, out of reach until Tauri moves to gtk-rs 0.20 or later; revisit when Tauri updates. Suggested dismissal comment: "Linux-only transitive dependency through Tauri's gtk 0.18 stack; Linux builds are dev and CI only and never distributed. Fixed in glib 0.20, blocked on Tauri."

## How to do the settings items (Margaux)

- **C.** Settings > Rules > Rulesets > main. Under "Require status checks to pass": tick "Require branches to be up to date before merging" and add the CodeQL checks ("Analyze (rust)", "Analyze (javascript-typescript)", "Analyze (actions)"). Under "Require a pull request before merging": tick "Require conversation resolution before merging". When A2 lands, add "Agent reviews" with GitHub Actions as its source.
- **B2.** Settings > Environments > New environment `claude`: required reviewer Margaux, then add `CLAUDE_API_KEY` as an environment secret.
- **D.** Settings > Advanced Security > Secret Protection: turn on "Non-provider patterns" and "Validity checks".
- **E** (if you accept it). Security > Dependabot > alert 1 > Dismiss > "Risk is tolerable to this project", with the comment above.
