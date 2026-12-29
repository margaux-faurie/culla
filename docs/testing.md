# Test strategy

Status: draft, 24 Nov 2026. Scope: v1 (Windows). Requirements live in [nfr.md](nfr.md) (`NFR-PERF-xx`, `NFR-REL-xx`, `NFR-A11Y-xx`). File engine invariants live in [design/file-engine.md](design/file-engine.md) (`INV-xx`). Behaviour lives in [stories.md](stories.md) (`US-xx`). This document says how each of them is checked.

## 1. Principles

- The file engine is where data can be lost, so it gets most of the tests. A bug in the UI costs a re-swipe. A bug in apply costs a photo.
- Every `INV-xx` has at least one property test or one Windows integration test that names it in the test name or a doc comment.
- Crate split decides where a test runs. `crates/core` (package `culla-core`) is pure, with no I/O, so its tests run anywhere and use in-memory ports. `crates/adapters` (package `culla-adapters`) holds Windows file ops, parsers, decode and SQLite; its file-op tests run on `windows-latest`. `src-tauri` is wiring only and gets a smoke test, not logic tests.
- Tests run on Linux where possible (fast, cheap) and on `windows-latest` where Windows behaviour matters (rename semantics, locks, volumes, long paths, junctions).
- A test that needs real hardware is in the manual checklist (section 8), not skipped silently in CI.
- A bug fix starts with a failing test. A fuzz crash becomes a regression test.
- Scope of the removal and rename rules: clippy `disallowed-methods` (`std::fs::remove_*`, raw `std::fs::rename`) is enforced on `culla-core`, `culla-adapters`, `culla-cli` and `src-tauri` only. Test code, `xtask` and `culla-bench` are outside the rule, because they must create and clean up scratch data. They only ever do so inside temporary directories (`tempfile::TempDir`), never in a user folder ([ADR 0020](adr/0020-headless-cli-and-bench-crates.md)). (Pending: in practice `xtask` is inside the rules too, since it inherits the workspace lints; a decision superseding ADR 0020 on this is listed in SPEC §10.)

## 2. Pyramid

```mermaid
flowchart TB
  M["Manual on real hardware<br/>G14 + SD card + Nikon files<br/>per release"]
  E["End to end<br/>Playwright on web demo, incl. keyboard-only + axe<br/>tauri-driver smoke on Windows (later)"]
  I["Integration<br/>Windows file ops on windows-latest: cross-volume, locks,<br/>junctions, long paths, crash and resume"]
  P["Property + golden<br/>seeded plain loops instead of proptest (proposed, SPEC §10)<br/>on plan and decision log<br/>golden log fixtures shared by Rust and TS"]
  U["Unit<br/>culla-core (pure, in-memory ports)<br/>culla-adapters parsers and decode (tempfile)<br/>Vitest on reducer and UI logic"]
  F["Fuzz (nightly, off the PR path)<br/>cargo-fuzz on EXIF / IFD / embedded JPEG"]
  M --- E --- I --- P --- U
  F -.-> U
```

| Layer | Tool | Where it runs | What it covers | Trigger |
|---|---|---|---|---|
| Unit (Rust, core) | `cargo test -p culla-core`, `insta` for plan snapshots, in-memory `FileSystem` port | anywhere | IFD walker (in-memory bytes), grouping, sidecar matching, volume identity (`volume/tests.rs`: a drive-letter change, a verbatim path, other case and a folder mount keep the source key (US-09), two cards with the same folders get two keys, run binding and same-volume by GUID, path forms, GUID path parsing, the v1 refusals: network drives, invalid roots, serial 0, a chosen folder that is a link, a placeholder or a file, invalid names below the drive), the file time at the PC's offset (`exif/tests.rs`), preview sizing (`preview/tests.rs`: the fit to 2880×1800 in every orientation, the smallest covering `M/8` scale for 24 and 45 MP, no upscaling, invariants over a grid of sizes and boxes, the pixel and byte caps and frame-check refusals before any decode, every EXIF orientation by pixel position and by the EXIF row and column definition, the working bytes of one call per step and bounded over a grid of sizes, a multi-scan frame's coefficient bytes), prefetch policy (`prefetch/tests.rs`: the window in both directions and clipped at both ends, the scheduler's priority, cancellation of stale work, failures kept until retried, a preview the cache refused held back until the window moves; the LRU's eviction order outside and inside the window, the byte and entry caps, refusal of the lowest-ranked entry, and a seeded run of 200 random sequences that never exceeds the capacity and evicts in the stated order; the budgets, and the default budgets against 45 MP, 24 MP and 25 MP multi-scan calls), decision log (`decisions/tests.rs`: every command and its refusals (INV-17: keep or reject on a decided group, U on an undecided one, undo and redo with an empty stack, any change to a locked group), undo of U restoring the verdict, the redo stack emptied by a new decision, the reconcile clear leaving both stacks (ADR 0024), seq gaps, every corrupt-log reason stopping the fold at the bad event with the fold before it, and the strict text form of events and folds), plan, preflight rules (`preflight/tests.rs`: each rule P1 to P17 on a plan built by `plan()` with a snapshot of facts that matches it, then one fact changed: volumes missing, ambiguous or refused, the destination root missing or its parent only, a write-protected card with renames, keep by copy only and camera-protected rejects, a read-only destination, free space with whole clusters, the margin, an unknown volume, one volume for both roots, the destination equal to the source, inside it, inside a `_rejected`, a placeholder, a link or a file, the three P7 bugs, deep paths, partial names that do not fit and the volume's own name limit, links and placeholders on sources, their folders, target folders and `_rejected`, missing, resized, non-file and re-timed sources with the DST hour on exFAT only, targets taken and blocked, read-only since planning, a changed volume relation, locks, long paths, a sync root, files over 4 GiB to FAT32, a busy preview pipeline; held groups left out of the volume checks; the first hold in rule order; and `prop_one_changed_fact_gives_one_finding`, a seeded run where a clean snapshot gives an empty report and one changed fact gives exactly its finding), journal state machine, resume logic, session reconcile | every PR |
| Unit (Rust, adapters) | `cargo test -p culla-adapters`, temp folders | Linux + Windows | EXIF fields (`tests/exif.rs`: every synthetic variant, a MakerNote past the read cap, every truncation and byte flip of four fixtures), NEF preview reads, preview pipeline (`tests/preview.rs`: JPEGs made in the test with four coloured quadrants decoded at 3/8, resized and turned for all eight orientations and checked by quadrant colour; caps and a frame header patched to 900 MP refused before decoding; truncated, empty, foreign and damaged bytes fail one preview each; the synthetic JPEGs with their EXIF orientation and the lone NEF's embedded JPEG), preview threads and cache (`tests/pipeline.rs`, a fake source and a fake decoder over JPEG frame headers: the window prefetched in both directions, the swipe order, stale prefetches cancelled on a jump (the running decode held at a gate in the test decoder, so only it finishes, and is dropped), a waiting current photo admitted before a lower-priority job, a preview the cache refused reported as `NotAdmitted` rather than pending, `status` leaving the eviction order alone, both budgets back to 0 after panics, cancellations and over-budget failures, a panic in the source and in the decoder failing one photo each while the pool goes on, one multi-scan decode at a time while single-scan ones run in parallel, the working budget limiting parallel decodes, work over a budget failing its photo, the cache keeping its capacity while swiping, a failure kept until retried, an unknown photo, a broken JPEG refused before the decoder, threads joined on drop; inline unit tests of the per-job drop guard (budgets given back and the photo failed when a thread unwinds outside `catch_unwind`); then the real decoder on the synthetic pair JPEG and lone NEF, a missing file and a JPEG that is not a NEF), SQLite store, scan over a real tree (`tests/scan.rs`: the synthetic tree and trees built under `std::env::temp_dir()`; symlinks, a folder swapped for a link mid-scan and non-Unicode names on Unix; caps), `winfs` lookups (`tests/winfs.rs`: on every OS a missing folder and a file refused before any lookup, on Unix a symlinked folder refused; on Linux the "unsupported" stub and a UTC offset; on `windows-latest` the volume of `std::env::temp_dir()` (non-zero serial, GUID path, mount point, file system, not read-only, fixed or removable), a subfolder one component deeper on the same volume, the volume root with an empty path, and the PC's UTC offset in range for winter, summer and now, `None` before 1601; no admin, no VHDX). Junctions, mount points and the Windows attributes (read-only, hidden, system, `RECALL_ON_*`, `OFFLINE`) are covered by the `windows-it` suite in M2, not here | every PR |
| Integration (CLI) | `cargo test -p culla-cli`, the `culla` binary run as a process | Linux + Windows | `tests/scan.rs`: `culla scan` on the synthetic tree and on trees built under `std::env::temp_dir()` (pair with sidecars and `NKSC_PARAM`, lone NEF in a subfolder, unknown files, `_rejected`, hidden file, partial copy, ambiguous pair, `--no-subfolders`, an empty folder; on Unix a linked folder, a link inside the folder and names with escape sequences and bidi controls), exit codes 0 to 3, text lines and JSON fields (read back by a small parser in the test), progress on stderr, and every file's bytes, size, mtime and read-only flag unchanged after the run; `help` and `--version`. `tests/plan.rs`: `culla plan` on trees built under `std::env::temp_dir()` with the decision log in a separate temp folder: keep by copy and rejects with collision suffixes against an existing `_rejected` file and destination file, RAW follows off (the NEF and its bare sidecar stay), a missing `_rejected` and destination that are not created, a destination inside the source left out of the scan, decisions for unknown group ids, exit codes 1 to 5 (no log, a folder as log, a bad line, no final newline, a corrupt fold, not UTF-8, kept photos with no destination, a missing folder); on Unix a destination that is a link (refused), a log that is a link (refused), a link inside `_rejected` (not entered, the group held as `link`) and bidi controls escaped in text and JSON. Every run checks that the source, the destination and the log folder are unchanged (bytes, size, mtime, read-only flag, file list). `tests/preview.rs`: `culla preview` on a built card (a pair and a lone NEF in a subfolder): both previews made and nothing written anywhere in the temp tree; a broken JPEG is listed as failed and the others go on, still writing nothing; `--out` is an unknown option (exit 1, nothing written); exit codes 2 and 3; help. Unit tests in `src/` for argument parsing, JSON escaping, terminal escaping and wait quantiles | every PR |
| Property | seeded plain loops instead of proptest (proposed, SPEC §10; `proptest` is not a dependency of the core, whose dependency list is protected) | Linux | plan building, decision log fold (section 3). Grouping: `prop_*` in `grouping/tests.rs`, 500 cases each. Decision log: `prop_*` in `decisions/tests.rs`; plan: `prop_*` in `plan/tests.rs`; preflight: `prop_*` in `preflight/tests.rs`; 300 cases each by default, `CULLA_PROP_CASES=10000` for a long run, and `prop_fold_10k`, `prop_plan_10k` (ignored, 10,000 cases) | every PR (default case count), nightly (high case count, once a nightly workflow exists) |
| Golden | JSONL fixtures in `testdata/event-log/`, written by `cargo xtask golden` | Linux (Rust and Node) | Rust and TS reducers give the same state for the same log (`crates/core/tests/golden.rs`; Vitest from M3) | every PR |
| Golden apply log | `testdata/apply-log/mixed.txt`, written by hand | Linux (Node; Rust to follow) | the demo's port of `culla_core::applylog::render` renders the core's mixed plan byte for byte (`tests/apply-log.test.ts`); the core's `whole_log_for_a_mixed_plan` still holds the same text inline, and should read this file from an integration test under `crates/core/tests/` (`include_str!` is allowed only there) | every PR |
| Unit (TS) | Vitest, against `DemoBackend` | Linux | reducer, keyboard map, key-repeat filter, swipe threshold logic, filters, end-of-list | every PR |
| Video freshness (per pull request, decided by Margaux 28 Nov 2026; the mechanism proposed, SPEC §10) | Vitest, `tests/video-freshness.test.ts` over `docs/assets/video/hash.mjs` | Linux | the screens the demo video films (`docs/assets/video/screens.json`) hash as at the last render, or as a pull request acknowledged with `hash.mjs --pending` (its line in `docs/assets/video/pending.md`); every pattern still matches a file ([videos.md](videos.md#keeping-the-video-current)) | every PR |
| Integration (Windows) | `cargo test -p culla-adapters --features windows-it` on `windows-latest` | Windows | nothing-before-Apply checks (section 4), real file ops (section 5), crash and resume (section 6) | every PR touching `crates/core`, `crates/adapters`, `crates/cli` or `src-tauri`, and nightly |
| End to end | Playwright + `@axe-core/playwright` on the demo build | Linux (Chromium, plus Firefox and WebKit for the demo) | swipe loop, keyboard-only flows, click-only flow with the Keep and Reject buttons, review screen, a11y | every PR touching `src/` |
| Installer | NSIS silent install and uninstall on `windows-latest` | Windows | per-user install, "remove my Culla data" option (section 5.3) | from M6, on release PRs |
| Desktop smoke | `tauri-driver` on Windows | Windows | app starts, opens a fixture folder, shows a photo through `culla://` | from M3, nightly |
| Fuzz | `cargo-fuzz` (nightly toolchain, libFuzzer) | Linux | parsers (section 7) | nightly |
| Manual | checklist in section 8 | G14 | real media, colour, feel | before each release |

## 3. Property tests

### 3.1 Plan building (`plan()`)

In `crates/core/src/plan/tests.rs` (M2 slice B), with a seeded generator rather than proptest; the properties below are checked on every case (`check_invariants`), and the test asserts that every situation came up at least once in the run (suffixes, suffix above 1, a suffix skipped only because a target would take the name of a planned folder, which the generator provides with a photo in a folder `100NIKON/X_1.JPG` next to `100NIKON/X.JPG`, camera-protected copies, missing members, each held reason, each kind, a decision cleared again, a plan refused for `NoDestination` and a rejects-only plan with no destination), so a generator change cannot make it vacuous. Each held reason is justified on its own from the expected members: a blocked folder is worked out again (only an existing file can block it: the folder reservation keeps any earlier target off a planned folder, so the "claimed by an earlier operation" arm cannot fire and stays as defence), and `NoFreeSuffix` is accepted only when every suffix `0..=9999` clashes. The expected members of each group are worked out again in the test from §7.1, separately from `plan()`. Plans hold no removal: removals belong to apply (§9.7 of file-engine), so the property "every removal targets a verified source or a partial" is checked with the executor in M2, not here. Plans are compared field by field rather than with `insta` snapshots.

Generators: a random folder tree (depth 0–4, Unicode and mixed-case names), random groups (JPEG only, NEF only, pair, pair with each sidecar kind, `NKSC_PARAM/*.nksc`), random group ids (unrelated to the plan order), random decisions (undecided, kept, rejected, decided then cleared), random session options (keep = move or copy, no destination chosen, RAW follows on or off, same or other volume), pre-existing files at the destination to force collisions (now and then every suffix of a member), a stem at the 255-unit name limit, and now and then a member whose name lost its stem (inconsistent session data, `NameMismatch`). Destination inside the source is a preflight check (P6), not a `plan()` input.

Properties, each linked to its invariant in [design/file-engine.md](design/file-engine.md):

| Property | INV family |
|---|---|
| No two operations share a destination path. | no overwrite |
| No destination equals an existing file. | no overwrite |
| Every destination is under the chosen destination root or under `<source>/_rejected/`. | path containment |
| All members of a group get the same target stem (same suffix `_1`, `_2`…). | group consistency |
| Undecided groups produce no operation. | undecided untouched |
| With RAW follows off, no operation touches a NEF that has a JPEG primary. | RAW pairing |
| Each sidecar follows the file it describes ([SPEC.md](SPEC.md) section 3.1): `X.NEF.xmp` and `NKSC_PARAM/X.NEF.nksc` follow the NEF, `X.JPG.xmp` and `NKSC_PARAM/X.JPG.nksc` follow the JPEG, bare `X.xmp` and `X.pp3` follow the NEF if the group has one and otherwise the primary ([ADR 0023](adr/0023-bare-sidecars-follow-the-nef.md)). With RAW follows off, the NEF's sidecars, bare `X.xmp` and `X.pp3` included, stay with the NEF. | group consistency |
| A collision suffix is applied inside sidecar names too (`X_1.NEF.xmp`, `NKSC_PARAM/X_1.NEF.nksc`). | group consistency |
| Every removal in a plan targets either a verified cross-volume source or a Culla `*.culla-partial` file. | never delete |
| Subfolder structure is mirrored (relative path preserved). | path containment |
| `plan()` is deterministic: same input, same plan, whatever the order of groups and members. | determinism |
| The suffix is the smallest free one: every smaller suffix clashes with an existing entry, an earlier operation or a folder the plan's targets go into. | group consistency |
| No target takes the name of a folder the plan's targets go into, sits under a file, or has a name Windows refuses (length included). | no overwrite |
| Groups in plan order (rejects first, then folder key, then stem key), each group's operations contiguous, members by rank, then folder and name (§9.5 of file-engine). | determinism |
| Held groups (ambiguous, applied, locked, nothing present, target folder blocked, name mismatch, target name invalid, no free suffix) get no operations and are listed, each reason justified on its own; missing members that would have moved are listed. | undecided untouched |
| `NoDestination` exactly when a kept group would get operations and no destination is chosen. | undecided untouched |

If `proptest` is adopted for `plan()`, its shrunk failures are saved in `proptest-regressions/` and committed. The seeded plain loops used now have no shrink files: a failure names its case number, which fixes its seed, so it can be rerun and pinned as a named test.

### 3.2 Decision log

Generators: random sequences of decide, undo-current (`U`), global undo (Ctrl+Z), redo (Ctrl+Shift+Z) and reconcile clears over one to six groups, with groups locked and unlocked at random and seq gaps (`random_session` in `crates/core/src/decisions/tests.rs`, a seeded xorshift; 300 cases per property by default, `CULLA_PROP_CASES` to change it).

Properties:
- The state after `fold(log)` equals the state from a naive model (a map updated step by step).
- Undo followed by redo returns the same state.
- A new decision after undo clears the redo stack.
- Folding any prefix of the log gives a valid state (this is what makes resume after a crash safe).
- Decide on a group that already has a decision is rejected (the SPEC rule "undo first"), and the log is unchanged. More generally, every command the model refuses is refused with the same reason and appends nothing, locked groups included (INV-17).
- After a reconcile clear, no event on either stack targets the group, and other groups keep their state (ADR 0024).
- Every prefix folds to the state the session had at that point, and the text form round-trips.
- A valid log with one bad event inserted (each corrupt reason) stops the fold at that event, with the fold of the events before it.

### 3.3 Golden fixtures shared by Rust and TS

- Files: `testdata/event-log/<case>.jsonl` (input events) and `<case>.expected.json` (derived state and undo/redo cursor).
- The event schema is the one defined in [design/file-engine.md](design/file-engine.md), exported from Rust to TS. This doc does not define it.
- `cargo test` and Vitest both load every case. A case that passes in one language and fails in the other fails CI.
- Timing: the Rust side and the fixtures land in M2 (US-10). The TS reducer, and so the Vitest half of the golden tests, lands in M3 (US-27).
- The format is in the `culla_core::decisions::codec` module docs: one flat JSON object per line with the `decision_event` columns as keys (`seq`, `ts`, `cause`, `type`, `group_id`, `verdict`, `target_seq`), and the expected fold with `state` (decided groups only), `done`, `undone` (stacks, bottom first) and, for a log that breaks a precondition, `corrupt` (`seq`, `reason`).
- The cases are written by `cargo xtask golden` (`xtask/src/golden_cases.rs`), never by the code under test: hand-written logs with hand-written expectations (undo and redo, U and its undo, reconcile clears, seq gaps, group order, and one case per corrupt reason), plus `generated-01` to `generated-04`, 60-command random sessions folded by xtask's own model, so the TS reducer is checked against generated logs too. `golden` writes only missing files and refuses if an existing file differs (delete it by hand to regenerate).
- `cargo xtask golden --check` writes nothing: it checks that every case has both files, that each log line is a JSON object, that the expected file has `state`, `done`, `undone` and a well-formed optional `corrupt`, that every file is exactly what the generator writes with no other file in the folder, and that every case is listed in `crates/core/tests/golden.rs`. It does not fold the logs.
- `crates/core/tests/golden.rs` compiles the cases in with `include_str!` (the core does no file I/O, tests included), parses each log, checks it is in canonical form, folds it and compares the text with the expected file byte for byte; it also folds every prefix.
- `tests/golden.test.ts` (Vitest) reads the folder instead, so no case can be left out, and fails on a log without its expected file or the reverse. It does the same checks with the TS port of the codec (`src/decisions/codec.ts`) and reducer (`src/decisions/log.ts`): canonical log, fold text byte for byte, every prefix before a bad event.

### 3.4 Apply log

- `culla_core::applylog` (file-engine §9.8) is tested in `crates/core/src/applylog/tests.rs`: the whole text for a plan holding every outcome a run can leave (pinned byte for byte, inline in the test), one line per kind (`rename`, `copy`, `xmove`, `finish`) and outcome with the summary count, every way a run ends, an empty redo plan without a destination, escaping of hostile names and display strings (no unescaped control, bidi or invisible character, no extra line, quotes always paired), determinism (the same inputs, and a journal rebuilt from the same entries, give the same bytes), and the field names, so a new field (and anything NFR-PRIV-06 keeps out, such as EXIF or a serial) is a deliberate change.
- Not a golden file: `cargo xtask golden` is std only and would have to reimplement the renderer to write one (proposed, SPEC §10). The check against the journal (NFR-REL-14) comes with the adapter that writes the file.

## 4. Nothing touches the disk before Apply

This is the first invariant in `CLAUDE.md` and [ADR 0003](adr/0003-stage-decisions-in-a-queue-until-explicit-apply.md). It is tested at three levels.

| Test | Where | Assertion |
|---|---|---|
| Recording `FileSystem` port | `culla-core`, anywhere | A `RecordingFs` wraps the in-memory port and logs every call. Drive a whole session through it: scan, EXIF pass, decisions with undo and redo, filters, review (plan building), preflight. The log contains zero mutating calls (create, write, rename, remove, set-times, set-attributes) on any path under the source or the destination. Mutating calls happen only after the explicit `apply` call. |
| Source tree hash | `culla-adapters`, Windows integration | Hash every file and record every mtime and attribute under the source (on the exFAT VHDX) and the destination before a session. Run scan, preview generation, decisions, review and preflight through the real adapters, then close the app without applying. Hashes, mtimes, attributes and the file list are unchanged. Also after a session that ends with "start fresh". |
| Write locations | `culla-adapters`, Windows integration | The data root is injected through config, not read from the environment (`SHGetKnownFolderPath` ignores a changed `%LOCALAPPDATA%`), see [architecture.md](architecture.md) section 8.7. First assert that the composition root passes the injected root to every adapter that writes (session store, cache, log), and that no adapter resolves a known folder itself. Then inject a temp dir as the root. After a full session without Apply, every file created or modified on the test volumes (`C:` workspace, `T:`, `U:`) is under the injected root (`sessions`, `cache`, `logs`). Nothing is written on the card, in the source or in the destination (no session database, no thumbnails, no temp files). Checked by diffing a full listing of the test volumes before and after. Owed by the wiring PR (src-tauri composition root, M3): the session store takes its folder from `SessionsDir::new` and never resolves it, so this test lands with the code that passes the data root; until then `crates/adapters/tests/store.rs` only uses temp folders. |

## 5. Windows integration tests

Run on `windows-latest`. They use the real `culla-adapters` file ops, not the in-memory `FileSystem` port.

### 5.1 Getting a second volume on a GitHub-hosted runner

The cross-volume path (copy, hash, fsync, rename, delete source) only runs when source and destination are on different volumes. Options checked:

| Option | Separate volume? | Verdict |
|---|---|---|
| `subst X: <dir>` | No. Same device and same volume serial, so `rename` succeeds and the copy path is never hit. | Use only to test that identity ignores drive letters. |
| `D:` temp disk | Present on some standard images, absent on others (larger runners, some newer images). | Do not rely on it. |
| VHDX created and mounted in the job | Yes. Real volume, own serial, any file system. | **Use this.** |

How: `scripts/ci/vhdx.ps1` (usage in [scripts/ci/README.md](../scripts/ci/README.md)) creates a small VHDX with `diskpart` (`create vdisk`, `attach vdisk`, `create partition primary`, `format quick fs=<fs>`, `assign letter=<L>`). The runner has admin rights. `diskpart` avoids a dependency on the Hyper-V `New-VHD` cmdlet. The `samypr100/setup-dev-drive` action does the same job and supports `NTFS`, `exFAT`, `FAT32` and `ReFS` on `windows-2022` and later; it is an option if the script proves flaky (pin by SHA).

Volumes per job:
- `T:` exFAT, 256 MB, stands in for an SD card (FAT-family timestamps, no ACLs).
- `U:` NTFS, 64 MB, small on purpose so the free-space preflight can be hit.
- The runner's `C:` workspace (NTFS) as the "internal disk".

The card-pull case uses `Dismount-DiskImage` or `diskpart detach vdisk` in the middle of an apply. The write-protect case uses `diskpart attributes volume set readonly`.

**M0 spike:** detaching a VHDX while the test process still holds open handles on it may be refused or may block. Prove in M0 that the detach works mid-apply on a hosted runner, with handles open. Fallbacks if it does not: `mountvol <L>: /p` (removes the mount point and takes the volume offline), or the `setup-dev-drive` action's volume handling. Record the method that works in `scripts/ci/README.md`.

### 5.2 Cases

| Case | Expectation | Links |
|---|---|---|
| Same-volume move | single rename, no copy, source gone, target present | INV, NFR-REL |
| Cross-volume move C: → T: and T: → C: | partial file, hash of the source during the copy, fsync, destination read back with `FILE_FLAG_NO_BUFFERING`, source re-read with `FILE_FLAG_NO_BUFFERING` for a second hash, all three hashes equal, rename, then source removal; mtime kept | INV, NFR-REL |
| Verify reads bypass the OS cache | the adapter opens both the destination (hash 2) and the source (hash 3) for verify with `FILE_FLAG_NO_BUFFERING`, asserted through a flag-recording wrapper around the open call. Without it on the source, the standby cache would answer and hash 3 would only repeat hash 1. | INV never delete, NFR-REL-04 |
| Unbuffered reads with odd sizes | verify on files of 1 byte, sector size − 1, sector size + 1 and a typical photo size, on exFAT and NTFS VHDX volumes: the aligned read loop and the final partial sector produce the right hash, no `ERROR_INVALID_PARAMETER` | NFR-REL-04 |
| Read-back mismatch (test adapter flips a byte in the destination after fsync, or the source changes during the copy) | verify fails, source is kept, the op is marked failed, the bad partial is cleaned up | INV never delete |
| `remove_verified`, direct calls | refuses a path that is not a journalled, verified cross-volume source and not a Culla `*.culla-partial`: an unverified source, a kept original, a file in `_rejected/`, a user file named `*.culla-partial` outside the journal, a junction target | INV never delete |
| Copy across volumes | source kept, mtime kept (±2 s on FAT32, 10 ms on exFAT, exact on NTFS) | INV |
| Target appears between plan and execute (same volume) | the rename goes through the checked handle without replace-if-exists (ADR 0022); the existing target is a hard error, the op is marked failed, the existing file is byte-identical afterwards | INV no overwrite |
| Target appears between plan and execute (cross volume or copy, at the final rename of the partial) | same hard error; the partial is removed through `remove_verified`, the op ends `failed`, the source is kept, and the file that appeared is byte-identical afterwards | INV no overwrite, never delete |
| Rename across volumes with the checked rename | fails with `ERROR_NOT_SAME_DEVICE` (no silent copy, since copy-allowed is not set); the operation ends `failed (plan_stale)` and is never turned into a copy (the kind is fixed at plan time, [file-engine §7.2](design/file-engine.md)) | INV no overwrite |
| Raw `std::fs::rename` not used | enforced by clippy `disallowed-methods`; the checked rename is the only path | INV no overwrite |
| `create_new` on copy target | fails if target exists | INV no overwrite |
| File held open with no sharing by another process | retries with backoff, then marked failed, apply continues | NFR-REL |
| Transient sharing violation (handle released after 300 ms) | retry succeeds | NFR-REL |
| Read-only volume | caught by preflight, nothing executes | NFR-REL |
| Read-only file attribute (camera protect) in a kept or rejected group | the whole group is planned as `copy`; after apply the originals are at their source, unchanged and still read-only, and verified copies are at the targets | INV never delete, NFR-REL |
| Destination inside a OneDrive sync root (manual, on the G14) | preflight shows the cloud-sync warning; apply runs and every file verifies | NFR-REL |
| Not enough free space on `U:` | caught by preflight for copy and for cross-volume move | NFR-REL |
| Junction and symlink inside the source (`mklink /J`, `mklink`) | not followed by scan, refused by preflight | INV path containment |
| Path longer than 260 characters after mirroring | works with `\\?\` | NFR-REL |
| Unicode and mixed-case names, `DSC_0001.JPG` + `dsc_0001.nef` | paired | INV |
| Same basename in two DCIM folders | not paired across folders | INV |
| Destination inside the source, `_rejected/` present | both excluded from the rescan | INV |
| Volume remounted under another letter | session and cache found by volume serial (the key rule is unit-tested in `culla_core::volume`; this row needs the session store, M2) | NFR-REL |
| No `remove_*` outside `remove_verified` | enforced by clippy `disallowed-methods` on `culla-core`, `culla-adapters`, `culla-cli` and `src-tauri`, plus a CI grep that `remove_verified` is the only caller of the underlying call | INV never delete |
| `X.NEF.xmp` with RAW follows off | NEF and its `.NEF.xmp`, `.nksc`, `X.xmp` and `X.pp3` stay; JPEG, `X.JPG.xmp` and `NKSC_PARAM/X.JPG.nksc` move | INV group consistency |
| Bare `X.xmp` and `X.pp3` in a JPEG-only group | both follow the JPEG | INV group consistency |

### 5.3 Installer and uninstaller (from M6)

`scripts/ci/installer-test.ps1` installs the NSIS build silently for the current user, seeds `%LOCALAPPDATA%\Culla` with a fixture session database, cache entries and a log, next to a fixture source with `_rejected/` and a destination, then:
- uninstalls with "remove my Culla data" off: `%LOCALAPPDATA%\Culla` is kept, the app files are gone;
- reinstalls and uninstalls with the option on: `%LOCALAPPDATA%\Culla` is gone;
- in both cases the fixture source, its `_rejected/` and the destination are byte-identical to before (the uninstaller never touches photos).

The NSIS option name used for the silent run is to confirm when the installer hook is written.

## 6. Interrupted apply and crash simulation

Four levels, from cheap to realistic.

1. **Fault injection in core (anywhere).** In since M2 slice D as `FakeDisk` and `FakeStore` in `crates/core/src/journal/fake.rs`, behind the executor's `Disk` and `Store` ports. The fake models durability (§1 of file-engine: user renames, source removals and partial removals stay unflushed while the plan is open; a crash reverts any of them, newest first) and asserts on every call that a source is removed only with a proof from the same run, with its group all committed and none failed, that a partial is removed only if recorded and with its source there, that only the operation's own paths change, that no foreign or undecided file changes, and INV-11 on the durable view. `journal/tests.rs` runs every kind, state and (S, P, F) of the recovery table, with P and F matching H1 or not, and `prop_crash_loop_reaches_the_end_state` (300 cases, `CULLA_PROP_CASES`, and the ignored `prop_crash_loop_10k`): random groups of renames, copies and cross-volume moves, foreign files at targets (before and at the rename), locked sources and flaky reads, up to six crashes at random calls (before, half-way through or after the step), each followed by a restart from the stored journal; it checks the end state per kind below, no stray file, the stored and live journals equal, and a second resume changing nothing. Torn FAT renames are left to the table test. As first planned: The fault fires at a chosen step of a chosen op: after the partial copy, before fsync, after the hash check, after rename, before the source removal, during the journal write (the write is lost or half-applied). The test keeps only what the in-memory journal had durably committed, drops everything else, and runs resume. A proptest variant picks the op and step at random. No SQLite and no disk here.
2. **Journal persistence (`culla-adapters`).** The SQLite journal is closed abruptly (connection dropped without commit, process killed between statements) and reopened. Every committed row reads back with its state; an uncommitted transition is not visible. In since the session store (`crates/adapters/tests/store.rs`, Linux and Windows): every journal state written and read back, the stored journal compared with the live one after each append; the core's executor run through the SQLite store with the volume lost at a different call each run and the database reopened before each resume; a write left uncommitted by another connection and a crash image of the files taken during it, both reopened without it; a batch with an illegal entry kept whole or not at all; a damaged, foreign, newer or tampered file refused and left byte for byte as it was; two writers serialized and the source lock exclusive. The settings proposed in [ADR 0009](adr/0009-sqlite-per-source-for-sessions-and-journal.md) and NFR-REL-10 (WAL, `synchronous=FULL`) are applied and read back on every open, which fails if they do not take; still to confirm by Margaux (SPEC §10). Killing the process mid-write is level 3.
3. **Process kill (Windows).** The test spawns `culla apply` ([ADR 0020](adr/0020-headless-cli-and-bench-crates.md), from M2) on a fixture plan and kills it with `TerminateProcess` after a random delay. Repeat 50 times per nightly run (5 per PR). Then run `culla resume`.
4. **Volume loss (Windows).** Detach the `T:` VHDX during a cross-volume apply with `diskpart detach vdisk` (method proven in the M0 spike, section 5.1 and [scripts/ci/README.md](../scripts/ci/README.md)). Reattach under a different letter. Resume. The VHDX detach models a forced dismount, not a pulled card: held handles fail with `ERROR_NOT_READY` (21), paths with `ERROR_PATH_NOT_FOUND` (3), and in the spike even unsynced data survived. So this level proves error handling and resume. It does not prove behaviour under data loss or torn writes; those are covered by fault injection at the `FileSystem` port (level 1).

### 6.1 Expected end state per op kind

After resume has finished, each op is `done` or `failed` ([SPEC.md](SPEC.md) section 5.2 states). The checker asserts, per op kind:

| Op kind | `done` | `failed` |
|---|---|---|
| Keep, move, same volume | at destination only, original hash | at source only, original hash |
| Keep, move, cross volume | at destination only, original hash; source removed by `remove_verified` | at source only, original hash; no partial left (removed through `remove_verified`), including when the target appeared at the final rename |
| Keep, copy (same or cross volume) | at **both** source and destination, identical hashes; source mtime and attributes unchanged | at source only; no partial left (removed through `remove_verified`), including when the target appeared at the final rename |
| Reject, move to `<source>/_rejected/` (always same volume as the source) | in `_rejected/` only, original hash | at source only, original hash |

For every op, in every case:
- the file is never missing from both places, and never present at both places for a move;
- no `*.culla-partial` file is left;
- no file outside the plan was touched (hash and listing of both trees before and after);
- running resume a second time changes nothing (idempotent).

### 6.2 Roll forward past `verifying`

- An op whose journal row was `verifying` (with a partial matching H1) or `committed` at the time of the crash ends `done` after resume: the rename into place and, for a cross-volume move, the source removal are completed. It is never rolled back and never re-copied (asserted with the recording port: no copy call for that op during resume).
- An op that was `pending` or `copying` is started again from its beginning; its leftover partial is removed through `remove_verified`.
- If the destination is not what the journal expects (missing, or a different hash), the op ends `failed` and the source is kept.
- A `done` rename that the durability-modelling fake reverts after the plan closed: the next launch lists it as `reverted_move` and changes nothing; after a simulated confirm, a redo plan (`purpose = 'redo'`) with one `rename` per reverted member, same targets, runs and is journaled; a crash during it recovers like any plan; a target taken meanwhile ends `failed (conflict)` with both files intact.
- A `done` `xmove` whose source removal the fake reverts after the plan closed: the next launch lists it as `reverted_move`; after confirmation the redo plan's `finish` op re-verifies (H2, H3 = H1) and removes the source; with a corrupted F it ends `failed (verify_mismatch)` and both files stay.
- If the final target name was taken by another file in the meantime, the partial is removed through `remove_verified` and the op ends `failed` (the same rule as during a normal apply).

The exact transitions and resume rules are owned by [design/file-engine.md](design/file-engine.md); the checker reads them from there.

## 7. Fuzzing

- Targets in `fuzz/` (cargo-fuzz, `arbitrary` for structure-aware input):
  1. `tiff_ifd_walk`: IFD0, SubIFDs, MakerNote PreviewIFD, offsets and counts out of range, loops between IFDs.
  2. `nef_preview_extract`: picks the largest embedded JPEG; must never read past the buffer or allocate more than the configured limit.
  3. `exif_fields`: the fields Culla reads through `kamadak-exif` (DateTimeOriginal, Orientation, LensModel, LensSpecification).
  4. `jpeg_header`: the decode-size guard in front of turbojpeg (decompression bombs): `culla_core::preview::plan_for_jpeg` in every orientation; an accepted input is under the pixel cap (and the lower 25 MP cap when its frame is multi-scan: progressive or non-interleaved), fits the box and is never decoded larger than it is.
- Seed corpus: the synthetic fixtures (section 9) plus the stripped real samples.
- Schedule: nightly GitHub Actions job, 10 minutes per target, corpus cached between runs. `practices.md` suggested weekly; nightly is cheap at this size.
- A crash opens an issue, and the minimized input is added to `testdata/fuzz-regressions/` with a unit test that runs on every PR.
- Pass bar: no panic, no timeout above 1 s per input, no allocation above the limit.
- Setup: `rustup toolchain install nightly` and `cargo install cargo-fuzz --locked`. `fuzz/` is its own Cargo workspace (excluded from the root one), so stable `cargo` commands never build it. `tiff_ifd_walk` runs `culla_core::ifd::walk` on its input (M1) and asserts that every valid candidate lies inside it; `nef_preview_extract` is covered by the same call until the decode guard lands. `exif_fields` runs `culla_adapters::metadata::exif::meta_from_head` (kamadak-exif, then `culla_core::exif`) and the core value parsers on its input. `fuzz/Cargo.lock` is created on the first run and committed with it.

## 8. Manual checklist (real hardware)

Run on the ROG Zephyrus G14 2024 before each release, and once at the end of M1, M2 and M3. The author does this.

- [ ] `pnpm tauri dev` starts the app with hot reload, and styles load under the dev CSP (if Tauri adds hashes to `style-src`, `'unsafe-inline'` stops working). First time: end of M0.
- [ ] Real SD card (UHS-I) in a USB reader, and a microSD in the built-in reader, with real Nikon Z JPEG + NEF files (Z6/Z7/Z8/Z9 family, [SPEC.md](SPEC.md) section 2).
- [ ] First photo appears in 1.5 s or less (est., `NFR-PERF`) on a cold UHS-I card (card freshly inserted), 3,000-file folder.
- [ ] Next photo appears in 50 ms or less at p95 (est.) when prefetched. Memory stays at 1 GB or less (est.) during a 200-photo cull.
- [ ] Swipe 200 photos at full speed by keyboard. No dropped or doubled decisions. Holding → decides one photo only.
- [ ] Drag with the trackpad: commit on flick, spring back on a short drag.
- [ ] Portrait photos are upright (EXIF orientation).
- [ ] Lone NEF shows its embedded preview. An HE/HE\* NEF shows its preview (no RAW decode expected).
- [ ] Colour: an sRGB JPEG and an AdobeRGB JPEG look right on the OLED in WebView2 compared with a colour-managed viewer.
- [ ] Zoom to 100 % (Z and held Space) on real 24 MP and 45 MP files: the full image is sharp enough to judge focus, it appears within 1.0 s from a UHS-I card, and panning with the arrows is smooth (NFR-PERF-07, US-39).
- [ ] Night theme on the swipe and zoom screens, cream elsewhere. Keep colour readable on both.
- [ ] Windows "Reduce animations" (maps to `prefers-reduced-motion`) turns off the swipe physics.
- [ ] Narrator reads the decision state and counts on the swipe and review screens.
- [ ] Apply a real session: move pairs to the NVMe, rejects to `_rejected/`. Compare file counts and hashes with a script.
- [ ] Pull the card during a cross-volume apply, reinsert (drive letter may change), restart the app, resume completes.
- [ ] Flip the SD write-protect switch: preflight blocks apply with a clear message.
- [ ] Open the same card in Lightroom or Explorer during apply: sharing violations are retried, and failures are reported.
- [ ] Installer: per-user install without admin, SmartScreen warning matches the README text, updater finds a test release.
- [ ] Demo video current (proposed, SPEC §10): `docs/assets/video/pending.md` is empty and the video was re-rendered from the release commit ([videos.md](videos.md#keeping-the-video-current)).
- [ ] Uninstall without ticking "remove my Culla data": `%LOCALAPPDATA%\Culla` is kept. Reinstall, uninstall with the box ticked: it is removed. Photos, `_rejected/` and destinations are untouched in both cases.

## 9. Test data

| Set | Content | Where | Licence |
|---|---|---|---|
| Synthetic | Small JPEGs (64–512 px) with chosen EXIF (each Orientation value, DateTimeOriginal, LensModel present or absent), and minimal NEF-shaped TIFFs: IFD0 + SubIFDs + MakerNote PreviewIFD with embedded JPEGs of different sizes, plus broken variants (bad offsets, IFD loops, truncated files). Sidecars of each kind. Folder trees for pairing and collision cases. | Generated by `cargo xtask fixtures` into `testdata/synthetic/`, committed (small, a few MB in total). CI runs `cargo xtask fixtures --check`, which rebuilds them in memory and compares them byte for byte with the committed files (stale extra files fail too). | GPL-3.0-only, same as the code. |
| Real samples | 5–10 of the author's own files (pending): JPEG + NEF pairs from her Nikon Z bodies (24 MP Z6 class and 45 MP Z7/Z8/Z9 class), one lossless and one lossy NEF, one lone NEF, one HE/HE\* NEF, one portrait, one NX Studio edit with `NKSC_PARAM`. | `testdata/real/` in Git LFS (decided by Margaux, 27 Nov 2026). | CC BY 4.0 (decided by Margaux, 27 Nov 2026), stated in `testdata/real/LICENSE`. GPS and body serial stripped before commit. |
| Benchmark sets | Full cards of real photos (thousands). | Never committed. Local only. See [benchmarks.md](benchmarks.md). | n/a |

The generator writes TIFF and EXIF structures with its own minimal writer, not with the parser under test, so a parser bug cannot hide in the fixtures.

The generator follows the workspace file rules like product code: it only creates new files (`create_new`) and never truncates, overwrites or removes one. `cargo xtask fixtures` therefore refuses to run when a target file exists; to regenerate, delete `testdata/synthetic/` by hand first. The M1 set: `pair/` (an 8x8 greyscale JPEG with Exif IFD0, Orientation only, and a big-endian NEF), `lone/` (the same NEF little-endian), and `broken/` (`ifd-loop.NEF`, `truncated.NEF`). Each NEF has IFD0 with the baseline tags (ImageWidth/Length, BitsPerSample, Compression, Photometric, so PIL opens it) and an 8x8 thumbnail, SubIFD0 with the largest JPEG (48x32, JPEGInterchangeFormat, as on a Z6III), SubIFD1 with a JPEG strip, SubIFD2 with stand-in raw data, and a Nikon type 3 MakerNote in the other byte order whose PreviewIFD holds a 32x24 JPEG. No RAW decode is possible. `exif/` (EXIF slice): `DSC_0101.JPG` with every tag Culla reads and Orientation 6, `DSC_0102.JPG` big-endian with Orientation 8, `CreateDate` only and `LensSpecification` only, `DSC_0103.JPG` without EXIF, `DSC_0104.JPG` with Orientation 9 and unusable times, and `DSC_0105.NEF`, a lone NEF with Orientation 8, EXIF times and lens, and its MakerNote stored last. The other Orientation values are covered in `culla-core`'s unit tests; the preview pipeline (US-07) checks all eight on JPEGs it builds in the test, so no fixture per value is committed. The format limits are listed in `xtask/src/fixtures.rs`. Sidecars are not committed fixtures: grouping cases are plain data in `culla-core`, and the scan tests build their sidecars in temp folders.

Until they are stripped and committed, the author's samples stay outside the repository. `crates/adapters/tests/real_samples.rs` reads them only when `CULLA_REAL_SAMPLES` names their folder (`cargo test -p culla-adapters --test real_samples -- --ignored --nocapture`): NEF previews, a scan that must find every NEF as a pair's raw or a lone NEF, and EXIF: every group has a `DateTimeOriginal`, an orientation of 1, 6 or 8 and a lens, each pair's NEF agrees with its JPEG, and the capture order is sorted. Previews: each group's primary (camera JPEG, or a lone NEF's embedded JPEG) is decoded at 1/2 to 2700×1800, or 1800×2700 for a portrait, checked again from the encoded header, with per-step timings printed. Set `CULLA_PREVIEW_OUT` to a folder outside the repository to write the previews there for a visual check (never replacing a file). It is ignored otherwise. `crates/cli/tests/scan.rs` has the same gate for `culla scan` (`cargo test -p culla-cli --test scan -- --ignored`): on the 9 samples (8 Z6III pairs and 1 lone NEF) it checks 9 groups, every capture time from `DateTimeOriginal` and in order, an orientation of 1, 6 or 8, a lens, no GPS in the output, and the samples unchanged; `crates/cli/tests/plan.rs` has the same gate for `culla plan` (a log keeping two groups and rejecting one, by copy and by move, text and JSON, into a temp destination: the samples, the destination and the log unchanged, no `_rejected` created); `crates/cli/tests/preview.rs` has the same gate for `culla preview` (9 previews, each 2700×1800 or 1800×2700, no GPS shown, the samples unchanged, per-step timings printed; nothing written). What the Z6III embeds is in [z6iii-nef-layout.md](research/z6iii-nef-layout.md).

Privacy for real samples: before committing, strip GPS, owner name and body serial number from the files (a local `exiftool` run is fine; it is a dev tool, not shipped). Check that each stripped NEF still parses and still yields its preview. The same rule applies to the web demo photos.

## 10. Coverage

- Measured with `cargo llvm-cov` on `culla-core` (Linux) and `culla-adapters` (Windows job), reported on PRs.
- Setup: `cargo install cargo-llvm-cov --locked` and `rustup component add llvm-tools-preview`. Not wired into CI yet.
- Gate: line coverage of the file engine modules in `culla-core` (plan, preflight, journal, apply, resume) at 90 % or more, the rest of `culla-core` at 80 % or more. The fs-op module of `culla-adapters` (checked rename, copy, verify, audited removal) at 90 % or more on the Windows job.
- No gate on the UI or on `src-tauri`. Vitest coverage is reported for the reducer and keyboard logic only.
- Coverage is a floor, not the goal. A PR that lowers it on the file engine needs a reason in the description.

## 11. Commands

These are the commands; the ones marked with a milestone land with it. `CLAUDE.md` is kept in sync. Packages: `culla-core` (`crates/core`), `culla-adapters` (`crates/adapters`), `culla-cli` (`crates/cli`, binary `culla`) and `culla-bench` (`crates/bench`), see [ADR 0020](adr/0020-headless-cli-and-bench-crates.md).

| Purpose | Command |
|---|---|
| Fast check (Stop hook) | `cargo check -p culla-core -p culla-adapters --quiet`, `python3 scripts/ci/check_lint_allows.py` and, when `node_modules` exists, `pnpm check` (Biome + `tsc --noEmit`) |
| All Rust tests | `cargo test --workspace` |
| One Rust test | `cargo test -p culla-core <name>` or `cargo test -p culla-adapters <name>` |
| Property tests, long run | `CULLA_PROP_CASES=10000 cargo test -p culla-core prop_` |
| Windows integration | `pwsh scripts/ci/vhdx.ps1 -Action mount ...` then `cargo test -p culla-adapters --features windows-it` (Windows only, admin) |
| Crash loop | `cargo xtask crash-loop --iterations 50` (Windows only, from M2; drives `culla apply` and `culla resume`; until then it prints a notice and exits 0) |
| Installer test | `pwsh scripts/ci/installer-test.ps1` (Windows only, from M6) |
| Lint Rust | `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` and `cargo deny check` |
| All TS tests | `pnpm test` |
| One TS test file | `pnpm test <file>` |
| End to end | `pnpm build:demo` then `pnpm e2e` (Playwright, includes axe; serves `dist-demo/` with `pnpm preview:demo` on port 4173). First time: `pnpm exec playwright install chromium` |
| Headless scan of a folder | `cargo run -p culla-cli -- scan <folder> [--no-subfolders] [--json]` (read-only; exit codes in `culla help`) |
| Dry-run plan and preflight | `cargo run -p culla-cli -- plan <folder> --decisions <log-file> [--keep move\|copy --dest <folder>] [--raw-follows yes\|no] [--no-subfolders] [--json]` (read-only: nothing is moved, copied or created; exit codes in `culla help`) |
| Benchmarks (M1) | `cargo build --release -p culla-bench`, then `culla-bench scan\|preview\|swipe\|io-baseline <folder> [--json]` and `culla-bench report <result.json>...` (read-only, writes nothing but stdout; the campaign is in [benchmarks.md](benchmarks.md) §7). `cargo test -p culla-bench` runs the measurement logic and every benchmark on the synthetic fixtures (timings not checked) |
| Golden fixtures | `cargo xtask golden --check` |
| Synthetic fixtures up to date | `cargo xtask fixtures --check` |
| Regenerate fixtures | delete `testdata/synthetic/` by hand, then `cargo xtask fixtures` (it never overwrites) |
| Coverage | `cargo llvm-cov -p culla-core -p culla-adapters --html` (setup in section 10) |
| Fuzz one target | `cargo +nightly fuzz run tiff_ifd_walk -- -max_total_time=60` (setup in section 7) |


Agents run the fast check after each change, the relevant test file before saying a task is done, and paste the command and its output as evidence. Windows-only tests are left to CI when the agent runs on Linux; the agent says so in the PR.

## 12. Definition of Done (per PR)

Copy of the PR template checklist.

- [ ] Linked to a story (`US-xx`) or an issue. Acceptance criteria met.
- [ ] Tests added or changed first, and failing before the fix (for bug fixes).
- [ ] Any change to plan, preflight, journal, apply or resume has property or integration tests naming the `INV-xx` it protects.
- [ ] Any change to scan, preview, session or review code keeps the "nothing touches the disk before Apply" tests (section 4) green.
- [ ] `pnpm check`, `pnpm test`, `cargo test --workspace`, clippy `-D warnings`, `cargo fmt --check` and `cargo deny check` are green.
- [ ] Windows integration job green when `crates/core`, `crates/adapters`, `crates/cli` or `src-tauri` changed.
- [ ] Playwright and axe green when `src/` changed. New UI is reachable by keyboard.
- [ ] Coverage gates on `culla-core` and the `culla-adapters` fs-op module hold.
- [ ] Generated bindings are up to date (`git diff --exit-code` after `pnpm gen:bindings`).
- [ ] No new `std::fs::remove_*` or raw `std::fs::rename` in `culla-core`, `culla-adapters`, `culla-cli` or `src-tauri`; no I/O and no `unsafe` in `crates/core`; test and bench code remove only their own temp dirs; no new Tauri command without a capability entry.
- [ ] No network call added (privacy rule in [nfr.md](nfr.md)).
- [ ] If a decision changed: ADR added or updated in `docs/adr/`. If a budget moved: [nfr.md](nfr.md) updated.
- [ ] `CLAUDE.md` updated if a command, the layout, an invariant or a convention changed.
- [ ] Read-only reviewer agent pass (correctness, safety invariants, spec consistency) with findings fixed in the same PR; each verdict posted on the PR for the head commit (`review-pr` skill).
- [ ] Conventional Commit title.
