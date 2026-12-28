---
name: review-pr
description: Run Culla's independent reviewer agents on a pull request and record each verdict on the PR as a comment, so every merge has an audit trail. Use on every PR before merge, and again after fixing findings.
argument-hint: "[PR number]"
---

Review PR `#$ARGUMENTS` with the read-only reviewers in `.claude/agents/` and record the result on GitHub. The reviewers judge; this skill only runs them and writes down what they said.

1. **Get the diff and the head commit.** `gh api repos/margaux-faurie/culla/pulls/$ARGUMENTS --jq .head.sha` and `git diff origin/main...HEAD --stat`, then the full diff. Note the head SHA: a verdict only counts for that commit.
2. **Pick the reviewers.**
   - `spec-reviewer`: always.
   - `safety-reviewer`: the diff touches plan, preflight, journal, apply, resume, recovery, `winfs`, the store or any file operation.
   - `security-reviewer`: the diff touches `src-tauri`, the IPC surface, the `culla://` scheme, CSP or headers, parsers of untrusted files, dependencies or lockfiles, CI workflows, the demo build or deploy.
   - Unsure: run it.
3. **Run each one with a fresh context.** Pass the diff (or the changed files and the PR description), never your own summary of what the change does, so the reviewer reads the code and not your intent.
4. **Post one comment per reviewer** with `gh api repos/margaux-faurie/culla/issues/$ARGUMENTS/comments -f body=...`. The first line is a machine-readable marker, then the findings in plain words:

   ```markdown
   <!-- culla-review agent=spec-reviewer sha=<head sha> verdict=approve -->
   **spec-reviewer** on `<short sha>`: approve

   - Findings, most severe first, each with file and line, or "No findings."
   ```

   `verdict` is `approve` (no blocking finding) or `changes` (at least one). Copy the reviewer's findings; don't soften, merge or drop any.
5. **Fix and re-review.** Fix every blocking finding in the same PR, push, and run this skill again: the new comments carry the new head SHA. Old comments stay as the record.
6. **Merge only when** every reviewer picked in step 2 has an `approve` comment for the current head SHA, CI is green, and, for PRs touching `src-tauri`, `winfs`, CI or dependencies, Margaux has said OK in chat.

Never post a verdict the reviewer did not give, and never edit or delete an earlier review comment.
