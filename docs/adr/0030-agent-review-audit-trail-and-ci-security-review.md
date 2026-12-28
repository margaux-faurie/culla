---
status: accepted
date: 2026-12-28
---

# Agent reviews leave an audit trail on the PR; Claude security review runs on own-branch PRs

## Context and problem statement

Every PR gets read-only reviewer agents (spec, safety, security), but they ran inside agent sessions and left no record in GitHub. An audit could not tell which reviewer read which commit, or what it found. Anthropic also publishes GitHub Actions for Claude review and security review that the repository did not use. Margaux approved the hardening plan on 28 Dec 2026, in chat.

## Considered options

* Keep reviews inside sessions, no record
* Post each verdict on the PR, gate merges on it in CI, and add Anthropic's review actions
* Replace the session agents with the CI actions only

## Decision outcome

Chosen option: "post each verdict on the PR, gate merges on it in CI, and add Anthropic's review actions", because it keeps the project's own reviewers (which know the spec and invariants) and adds a record and a second, independent pass.

* The `review-pr` skill posts one comment per reviewer, its first line a marker with the agent, the head SHA and the verdict.
* A CI check (`Agent reviews`, [hardening-plan.md](../hardening-plan.md) A2) counts only unedited first-line markers from an allowlisted login for the head SHA, reports through a commit status, and never runs PR code.
* `claude-code-security-review` runs on PRs from this repository only; `claude-code-action` runs on `@claude` mentions by Margaux on such PRs only; both with `permissions: {}` at the top and least privilege per job.

### Consequences

* Good, because each merge shows which reviewers read which commit and what they found.
* Good, because the CI security review is a pass the authoring session did not run.
* Bad, because the comments are posted under the author's own identity: they are an audit trail, not proof of independence. Code-owner review stays the gate.
* Bad, because the CI actions are billed per run and need a `CLAUDE_API_KEY` secret.
