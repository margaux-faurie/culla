---
name: review-pr
description: Run Culla's independent reviewer agents on a pull request and record each verdict on the PR as a comment, so every merge has an audit trail. Use on every PR before merge, and again after fixing findings.
argument-hint: "[PR number]"
---

Review PR `#$ARGUMENTS` with the read-only reviewers in `.claude/agents/` and record the result on GitHub. The reviewers judge; this skill only runs them and writes down what they said.

1. **Get the diff and the head commit.** Stop unless `$ARGUMENTS` is a number (`^[0-9]+$`) and `git status --porcelain` is empty: reviewers read the working tree, and uncommitted edits would be credited to the head SHA. Then `git fetch origin`, then `gh api repos/margaux-faurie/culla/pulls/$ARGUMENTS --jq .head.sha`. Stop unless `git rev-parse HEAD` equals that SHA (check out the PR branch and pull first). Write the diff to a file with `git diff origin/main...HEAD > /tmp/pr$ARGUMENTS.diff`. A verdict only counts for that commit.
2. **Pick the reviewers.** (Once the A2 check lands, the path globs in `scripts/ci/` are the minimum set; these rules may add a reviewer, never drop one.)
   - `spec-reviewer`: always.
   - `safety-reviewer`: the diff touches plan, preflight, journal, apply, resume, recovery, `winfs`, the store or any file operation.
   - `security-reviewer`: the diff touches `src-tauri`, the IPC surface, the `culla://` scheme, CSP or headers, parsers of untrusted files, dependencies or lockfiles, CI workflows, the demo build or deploy.
   - Unsure: run it.
3. **Run each one with a fresh context.** Pass the diff (or the changed files and the PR description), never your own summary of what the change does, so the reviewer reads the code and not your intent.
4. **Post one comment per reviewer.** Write the body to a file and post it with `gh api repos/margaux-faurie/culla/issues/$ARGUMENTS/comments -F body=@<file>`, never inline: findings quote names and diff text that the shell could expand. The first line is a machine-readable marker, then the findings in plain words:

   ```markdown
   <!-- culla-review agent=spec-reviewer sha=<head sha> verdict=approve -->
   **spec-reviewer** on `<short sha>`: approve

   - Findings, most severe first, each with file and line, or "No findings."
   ```

   `verdict` comes straight from the reviewer's first line: `APPROVE` gives `approve`, `CHANGES REQUESTED` gives `changes`. Copy the reviewer's findings; don't soften, merge or drop any. Put any quoted diff or file text in fenced code blocks, using a fence longer than the longest run of backticks inside (or `~~~`), escape `<` as `&lt;` in reviewer text outside fences so no HTML comment or `<details>` can hide a finding, and break every `@` mention (`@`, then a zero-width space, U+200B), so a review comment never pings anyone or triggers a bot. Never edit a review comment after posting it: an edited comment does not count.
5. **Fix and re-review.** A re-review needs a new commit: never run a reviewer again on the same SHA to get a different verdict. Fix every blocker and major finding in the same PR (minors too unless there is a reason not to, said in the PR), push, and run this skill again: the new comments carry the new head SHA. Old comments stay as the record.
6. **Merge only when** every reviewer picked in step 2 has an `approve` comment for the current head SHA, CI is green, code-owner review is in where the ruleset requires it (`.github/CODEOWNERS`: every protected path, `/.github/` and `/.claude/`), and, for PRs touching `src-tauri`, `winfs`, CI or dependencies, Margaux has said OK in chat. The comments are an audit trail, not a security control: they are posted under the PR author's identity.

Never post a verdict the reviewer did not give, and never edit or delete an earlier review comment.
