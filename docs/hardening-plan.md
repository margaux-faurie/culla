# Repository hardening plan

Status: accepted by Margaux in chat on 28 Dec 2026 (items A to G as listed here; [ADR 0030](adr/0030-agent-review-audit-trail-and-ci-security-review.md)). Each item is one PR or one settings change. Items marked *protected* change paths the edit hook protects (`.github/workflows/`, `scripts/ci/`, `deny.toml`, `.claude/agents/`) and wait for a session started with `CULLA_ALLOW_PROTECTED_EDITS=1`. Items marked *settings* are GitHub repository settings that only Margaux can change: agent sessions cannot write them.

## Already in place

CLAUDE.md, three read-only reviewer agents, skills, the protected-path, format and stop hooks, Claude Code permission denials, a ruleset on main (squash only, linear history, code-owner review, seven required checks), CodeQL (Rust, TypeScript, Actions), OpenSSF Scorecard, cargo-deny, Dependabot with a seven-day cooldown, actions pinned by SHA, secret scanning with push protection, the threat model, SECURITY.md and the incident response plan.

## Items

| # | Change | Kind | State |
|---|---|---|---|
| A1 | `review-pr` skill: run the reviewers and post each verdict on the PR with a machine-readable marker | repo | done |
| A2 | CI check `Agent reviews`: fails unless every reviewer the diff calls for has an `approve` marker for the head SHA (trust rules below); then make it a required check | protected, then settings | to do |
| B1 | `anthropics/claude-code-security-review` on pull requests from this repository only, action pinned by SHA, `CLAUDE_API_KEY` secret | protected, secret | to do |
| B2 | `anthropics/claude-code-action` on `@claude` mentions by Margaux, on PRs from this repository only | protected, secret | to do |
| C | Ruleset on main: add CodeQL as a required check, require branches to be up to date (strict), require review threads to be resolved | settings | to do |
| D | Secret scanning: turn on non-provider patterns and validity checks | settings | to do |
| E | Dependabot alert 1 (`glib` 0.18, GHSA-wrw7-89jp-8q8g): dismiss as tolerable risk; an `[advisories] ignore` entry with its RUSTSEC id and a reason in `deny.toml`; the threat model records it | settings, protected | to do |
| F1 | zizmor (GitHub Actions linter) in CI | protected | to do |
| F2 | Weekly scheduled fuzz run of every target, crashes uploaded as artifacts ([testing.md](testing.md) section 7) | protected | to do |
| G | CycloneDX SBOM in the release assets ([SPEC.md](SPEC.md) section 10, [roadmap.md](roadmap.md) M6) | docs now, protected at M6 | planned |

## Notes

- **A2 is an audit trail, not a security control.** The verdicts are posted under the same GitHub identity that opens the PR, so the check shows that a review was recorded, not that it was independent. Margaux's code-owner review stays the gate for protected paths. The script counts a marker only when all of these hold: the marker is the comment's first line; the comment's author is an allowlisted login (`margaux-faurie`, or a dedicated bot account if one is added); the comment was never edited (`created_at` equals `updated_at`); the marker's `sha` is the PR's current head SHA. It is a small std-only Python script in `scripts/ci/`, run from `main`. It reads the PR's changed files and comments through the GitHub API only and never checks out or runs PR code. It picks the reviewers with the same rules as the skill. It runs on `pull_request` and on `issue_comment`. Because an `issue_comment` run uses the default branch's commit, the script reports through a commit status on the head SHA (`statuses: write`, `pull-requests: read`, nothing else), and that status is what the ruleset requires.
- **B1 and B2.** The actions are not hardened against prompt injection, so they never run on code from forks. B1 runs on `pull_request` only when `github.event.pull_request.head.repo.full_name == github.repository`. B2 runs on `issue_comment`, which carries the repository's secrets and a write-capable token whatever the PR's origin, and "Require approval for all external contributors" does not cover it. So B2 requires both `github.event.comment.user.login == 'margaux-faurie'` (not `author_association`) and a PR whose head repository is this repository, looked up through the API before any checkout. Both workflows set `permissions: {}` at the top, grant each job only what it needs, and check out with `persist-credentials: false`. Outside PRs are not merged anyway (ADR 0026). The API key is billed per run and is optional: A1 and A2 work without it.
- **E.** `glib` 0.18 comes only through Tauri's Linux webview stack (gtk 0.18, webkit2gtk). Culla's own code never calls `glib::VariantStrIter`. Linux builds exist only for development and CI and are never distributed: Culla ships for Windows. The fix is in glib 0.20, out of reach until Tauri moves to gtk-rs 0.20 or later. Revisit when Tauri updates. Suggested dismissal comment: "Linux-only transitive dependency through Tauri's gtk 0.18 stack; Linux builds are dev and CI only and never distributed. Fixed in glib 0.20, blocked on Tauri."

## How to do the settings items (Margaux)

- **C.** Settings > Rules > Rulesets > main. Under "Require status checks to pass": tick "Require branches to be up to date before merging" and add the CodeQL checks ("Analyze (rust)", "Analyze (javascript-typescript)", "Analyze (actions)"). Under "Require a pull request before merging": tick "Require conversation resolution before merging".
- **D.** Settings > Advanced Security > Secret Protection: turn on "Non-provider patterns" and "Validity checks".
- **E.** Security > Dependabot > alert 1 > Dismiss > "Risk is tolerable to this project", with the comment above.
