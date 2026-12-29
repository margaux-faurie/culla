---
status: accepted
date: 2026-12-28
---

# Agent reviews leave an audit trail on the PR, checked in CI

## Context and problem statement

Every PR gets read-only reviewer agents (spec, safety, security), but they ran inside agent sessions and left no record in GitHub. An audit could not tell which reviewer read which commit, or what it found. Margaux approved the hardening plan in outline on 28 Dec 2026, in chat; the details here are proposed by the agent.

## Considered options

* Keep reviews inside sessions, no record
* Post each verdict on the PR and check it in CI
* Replace the session agents with CI review actions only (ADR 0031 adds those as a second pass)

## Decision outcome

Chosen option: "post each verdict on the PR and check it in CI", because it keeps the project's own reviewers, which know the spec and invariants, and adds a record.

* The `review-pr` skill posts one comment per reviewer, its first line a marker with the agent, the head SHA and the verdict.
* A CI check, `Agent reviews`. Its trust rules are proposed details in [hardening-plan.md](../hardening-plan.md) A2, to confirm when it is built: it counts only unedited first-line markers from an allowlisted login for the head SHA, runs its script from the default branch, never runs PR code, and reports through a commit status the ruleset expects from GitHub Actions.

### Consequences

* Good, because each merge shows which reviewers read which commit and what they found.
* Bad, because the comments are posted under the author's own identity: they are an audit trail, not proof of independence. Code-owner review stays the gate.
* Bad, because agents and Margaux share a login until a bot account exists, so the check cannot tell who posted.
