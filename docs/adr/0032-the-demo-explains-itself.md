---
status: accepted
date: 2026-12-30
---

# The web demo explains itself, through one edition module

## Context and problem statement

The web demo opened on the app's own start screen: "What do you want to sort?", "Choose a folder" (which opened nothing, the demo picks its sample folder) and two made-up recent folders. A visitor could not tell what Culla is, that it was a demo, or whether their own files were at risk. On a phone the Keep button was below the fold. Margaux found the demo unintuitive. On 30 Dec 2026, in chat, she was shown an audit proposing real photos, a start screen that explains Culla in one sentence with a "Try with 24 sample photos" button, a phone version and an end screen, and answered "GO, sois indépendant là dessus". How do the demo's words and panels differ from the app's without forking screens or shipping demo assets in the app?

## Considered options

* `import.meta.env.MODE` checks inside the screens
* A separate landing page in front of the demo
* One module per build mode, `#edition`, aliased by Vite as `#backend-impl` is (ADR 0014)

## Decision outcome

Chosen option: "one module per build mode", because the differences sit in one place with a typed contract (`src/edition/edition.d.ts`), the screens stay shared, and the demo's images and copy never reach the app.

The direction is Margaux's; the details below were chosen by the agent under that delegation, to confirm (SPEC §10, "Clearer demo").

* The demo's start screen says what Culla is and that files are never touched, with one button, "Try it with 24 sample photos", and links to the video and the install page. The app keeps the start screen of ADR 0029.
* A first visit lists no recent folders; the visitor's own session appears once started. `?scenario=recent-folders` lists the two sample folders for tests.
* After an apply that left nothing to do, the demo offers "Start the demo again", which forgets what it stored, and a link to the install page.

### Consequences

* Good, because a first visitor knows what they are looking at before the first click.
* Bad, because the demo no longer shows the app's start screen as it is.
