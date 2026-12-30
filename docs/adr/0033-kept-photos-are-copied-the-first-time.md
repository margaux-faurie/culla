---
status: accepted
date: 2026-12-30
---

# Kept photos are copied until the user chooses to move them

## Context and problem statement

ADR 0029 starts move or copy as last chosen and, the first time, leaves both unset: Apply stays disabled until one is picked. In the UX audit of 30 Dec 2026 this was the step where a first user got stuck, in front of a disabled Apply and two dashed options that looked disabled too. Margaux was shown that audit in chat, which proposed, among other things, to preselect Copy the first time ("the safest choice"), and answered "GO, sois indépendant là dessus". This refines ADR 0029.

## Considered options

* Nothing chosen the first time (ADR 0029)
* Copy the first time
* Move the first time

## Decision outcome

Chosen option: "copy the first time", because it is the safest default: the originals stay where they are, and it is one click to change.

* From then on move or copy is the last choice, as ADR 0029 decided. The rest of ADR 0029 stands: nothing is asked at the start, and a destination is still needed before kept photos can be applied.
* `culla plan` keeps asking for `--keep` and `--dest` together: a command line has no last choice to show.

### Consequences

* Good, because the first review can be applied as soon as a destination is set.
* Bad, because a user who expects a move finds the originals still on the card, and needs room for both.
