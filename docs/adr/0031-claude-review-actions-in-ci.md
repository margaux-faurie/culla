---
status: proposed
date: 2026-12-28
---

# Claude review actions run in CI on own-branch PRs only

## Context and problem statement

The project's reviewer agents run in the same sessions that write the code. Anthropic publishes two GitHub Actions, `claude-code-security-review` (a security pass over a PR's diff) and `claude-code-action` (Claude on request in a PR), that would add a pass the authoring session did not run. Both need an API key, and neither is hardened against prompt injection. Margaux approved adding them, with the key, in outline on 28 Dec 2026, in chat; the trigger and permission design here is proposed by the agent.

## Considered options

* No CI review actions
* Both actions, on every PR and on `@claude` mentions
* Both actions, own-branch PRs only, the on-request one behind a protected environment

## Decision outcome

Chosen option: "both actions, own-branch PRs only, the on-request one behind a protected environment", because it adds an independent pass without letting fork code, Dependabot runs or agent comments reach the key.

* Details and the settings to make: [hardening-plan.md](../hardening-plan.md) B1, B2; threat model T12e.
* The security review never runs on fork PRs or Dependabot PRs (checked on the PR author, not only the actor) and may only read and comment.
* The on-request action runs only after Margaux approves its environment, which holds the key; a login check would not do, because agents post under her login. It cannot push.

### Consequences

* Good, because each PR gets a security pass from outside the authoring session.
* Bad, because runs are billed per use and the key is one more secret to keep (dedicated, spend-capped, rotated on exposure).
* Bad, because model reviews can miss things or be steered by text in the diff: they add to the agent reviews and code-owner review, they never replace them.
