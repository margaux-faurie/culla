# Repository hardening plan

Status: planned (28 Dec 2026). Each item is one PR or one settings change. Items marked *protected* change paths the edit hook protects (`.github/workflows/`, `scripts/ci/`, `deny.toml`, `.claude/agents/`) and wait for a session started with `CULLA_ALLOW_PROTECTED_EDITS=1`. Items marked *settings* are GitHub repository settings that only Margaux can change: agent sessions cannot write them.

## Already in place

CLAUDE.md, three read-only reviewer agents, skills, the protected-path, format and stop hooks, Claude Code permission denials, a ruleset on main (squash only, linear history, code-owner review, seven required checks), CodeQL (Rust, TypeScript, Actions), OpenSSF Scorecard, cargo-deny, Dependabot with a seven-day cooldown, actions pinned by SHA, secret scanning with push protection, the threat model, SECURITY.md and the incident response plan.

## Items

| # | Change | Kind | State |
|---|---|---|---|
| A1 | `review-pr` skill: run the reviewers and post each verdict on the PR with a machine-readable marker | repo | done |
| A2 | CI check `Agent reviews`: fails unless every reviewer the diff calls for has an `approve` comment for the head SHA; then make it a required check | protected, then settings | to do |
| B1 | `anthropics/claude-code-security-review` on pull requests from this repository only (`github.event.pull_request.head.repo.full_name == github.repository`), action pinned by SHA, `CLAUDE_API_KEY` secret | protected, secret | to do |
| B2 | `anthropics/claude-code-action` on `@claude` mentions by the owner only | protected, secret | to do |
| C | Ruleset on main: add CodeQL as a required check, require branches to be up to date (strict), require review threads to be resolved | settings | to do |
| D | Secret scanning: turn on non-provider patterns and validity checks | settings | to do |
| E | Dependabot alert 1 (`glib` 0.18, GHSA-wrw7-89jp-8q8g): dismiss as tolerable risk; note it in `deny.toml` | settings, protected | to do |
| F1 | zizmor (GitHub Actions linter) in CI | protected | to do |
| F2 | Weekly scheduled fuzz run of every target, crashes uploaded as artifacts ([testing.md](testing.md) section 7) | protected | to do |
| G | CycloneDX SBOM in the release assets ([roadmap.md](roadmap.md) M6) | docs now, protected at M6 | planned |

## Notes

- **B1 and B2.** The action is not hardened against prompt injection, so it runs only on PRs from branches of this repository, never from forks. Outside PRs are not merged anyway (ADR 0026). Settings > Actions > General: keep "Require approval for all external contributors". The API key is billed per run. It is optional: the agent reviews in A1 and A2 work without it.
- **E.** `glib` 0.18 comes only through Tauri's Linux webview stack (gtk 0.18, webkit2gtk). Culla ships for Windows and never calls `glib::VariantStrIter`. The fix is in glib 0.20, out of reach until Tauri moves to gtk-rs 0.20 or later. Revisit when Tauri updates. Suggested dismissal comment: "Linux-only transitive dependency through Tauri's gtk 0.18 stack; Culla ships for Windows and does not call VariantStrIter. Fixed in glib 0.20, blocked on Tauri."
- **A2.** A small std-only Python script in `scripts/ci/` reads the PR's changed files and comments through the GitHub API (`GITHUB_TOKEN`, `pull-requests: read`), picks the reviewers with the same rules as the skill, and checks the markers. It re-runs on `issue_comment` so a new verdict turns it green without a push.

## How to do the settings items (Margaux)

- **C.** Settings > Rules > Rulesets > main. Under "Require status checks to pass": tick "Require branches to be up to date before merging" and add the CodeQL checks ("Analyze (rust)", "Analyze (javascript-typescript)", "Analyze (actions)"). Under "Require a pull request before merging": tick "Require conversation resolution before merging".
- **D.** Settings > Advanced Security > Secret Protection: turn on "Non-provider patterns" and "Validity checks".
- **E.** Security > Dependabot > alert 1 > Dismiss > "Risk is tolerable to this project", with the comment above.
