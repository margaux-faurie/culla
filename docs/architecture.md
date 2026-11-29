# Culla architecture

Status: draft, 24 Nov 2026. Lean [arc42](https://docs.arc42.org/home/) with C4 diagrams in Mermaid. Section 4 (solution strategy) is left out: the decisions are in the [ADR index](#9-architecture-decisions).

Source of truth for product decisions: [SPEC.md](SPEC.md) and the [ADRs](adr/README.md). Files in [research/](research/) are historical input; where they disagree, SPEC and ADRs win. This document explains how the system is built. It links to the canonical owner of each topic instead of repeating it:

| Topic | Owner |
|---|---|
| Problem, users, scope, no-gos | [PRD.md](PRD.md) |
| Budgets and quality requirements | [nfr.md](nfr.md) |
| Data model, state machines, apply algorithm, resume rules | [design/file-engine.md](design/file-engine.md). Until it lands, SPEC §5.2 owns the journal states. |
| Assets, trust boundaries, STRIDE | [threat-model.md](threat-model.md) |
| Test strategy, Definition of Done | [testing.md](testing.md) |
| Screen flows, motion spec | [ux.md](ux.md) (planned) |
| Releases, updater key custody | [releasing.md](releasing.md) (planned) |

## 1. Introduction and quality goals

Culla is a Windows desktop app for culling a folder of Nikon photos (JPEG + NEF) one photo at a time with a swipe interface. Decisions go into a queue. Nothing touches the disk until the user reviews the queue and confirms. A browser demo runs the same UI against a simulated backend.

Top quality goals, in priority order. Measurable targets are in [nfr.md](nfr.md).

| # | Goal | What it means here |
|---|---|---|
| 1 | Data safety | No photo is ever lost or overwritten. The only removals are the source of a verified cross-volume move and Culla's own `*.culla-partial` files. |
| 2 | Recoverability | A session survives a restart and a drive-letter change. An interrupted apply rolls forward from its journal. |
| 3 | Responsiveness | First photo on screen in about a second on an SD card. Swipe to next is served from memory. Input never waits for an animation. |
| 4 | Accessibility | Keyboard-complete, visible Keep and Reject buttons as the non-drag alternative to a swipe, colour never the only signal, `prefers-reduced-motion` respected (WCAG 2.2 AA). |
| 5 | Privacy and least privilege | No network except the updater check. The webview cannot touch the file system directly. |

## 2. Constraints

| Constraint | Consequence |
|---|---|
| Windows 11 only; Windows 10 dropped (decided by Margaux, 27 Nov 2026). Target machine ROG Zephyrus G14 2024 (2880×1800 OLED) | WebView2 (evergreen Chromium). Windows file semantics drive the file engine (`rename` overwrites, sharing violations, `\\?\` paths). |
| Source folders often on SD cards or external drives | Storage is the bottleneck. No memory-mapping of removable media. Identity cannot depend on the drive letter. |
| GPL-3.0-only licence for the app | Dependencies must be GPL-3.0-compatible; `cargo-deny` keeps an explicit allowlist, with weak copyleft allowed per crate only. See [ADR 0017](adr/0017-mit-licence-and-cargo-deny-licence-allowlist.md) and [ADR 0026](adr/0026-gpl-3-0-only-licence-and-reserved-name.md). |
| Solo maintainer, open source | Small doc set, small dependency set, automated checks over manual process. |
| Offline by default | Fonts and assets self-hosted, nothing from a CDN. |
| No Windows code signing for v1 | SmartScreen warning. The updater uses its own signing key. See [ADR 0016](adr/0016-per-user-nsis-and-signed-updater-code-signing-deferred.md). |
| Portfolio Design System | Shared tokens, typeface and voice with margauxfaurie.com. |
| HE/HE\* NEFs have no open-source decoder | Previews and 100% zoom of those files use the embedded JPEG. |

## 3. Context

C4 level 1.

```mermaid
flowchart TB
  user["Photographer<br/>[Person]<br/>Culls Nikon shoots on a Windows laptop"]
  visitor["Portfolio visitor<br/>[Person]<br/>Tries the UI in a browser"]
  culla["Culla desktop app<br/>[Software system]<br/>Swipe, review, apply"]
  demo["Culla web demo<br/>[Software system]<br/>Same UI, simulated apply"]
  fs[("Windows file system<br/>[External]<br/>SD card, external drive, internal disk")]
  others["Lightroom, NX Studio, Explorer, Defender<br/>[External]<br/>Read the same files, hold handles"]
  gh["GitHub Releases<br/>[External]<br/>Installer, latest.json"]
  cf["Cloudflare Workers static assets<br/>[External]<br/>Hosts the demo"]

  user -->|"swipes, reviews, confirms"| culla
  culla -->|"reads photos; moves and copies on apply"| fs
  culla -->|"update check over HTTPS (only network call)"| gh
  others -. "share files and locks" .-> fs
  visitor -->|"opens in a browser"| demo
  demo -. "served by" .-> cf
```

| Neighbour | Interface | Notes |
|---|---|---|
| File system | Win32 via Rust std and the adapters | Removable media can disappear at any time. Other apps can lock files briefly. |
| Lightroom, NX Studio | Shared files only | Files moved outside Lightroom show as missing in its catalog (README warning). NX Studio edits live in `NKSC_PARAM/X.NEF.nksc` and follow the NEF. |
| GitHub Releases | HTTPS, signed `latest.json` | Updater only. No telemetry. |
| Cloudflare | Static hosting, builds, Access | Demo only. Workers Builds builds and deploys it from `main`; Access gates it until the portfolio opens. The "your folder" mode reads local files in the browser and uploads nothing. |

## 5. Building block view

### 5.1 Containers (C4 level 2)

```mermaid
flowchart TB
  user["Photographer"]

  subgraph app["Culla desktop app (one Windows process + WebView2)"]
    ui["UI<br/>[Container: React 19 + TS in WebView2]<br/>src/ — screens, card stack, decision reducer"]
    shell["Tauri shell<br/>[Container: Rust, Tauri 2]<br/>src-tauri/ — wiring only: commands, culla:// scheme, capabilities, updater"]
    core["Core<br/>[Container: Rust library, culla-core]<br/>crates/core/ — domain, ports, pure logic, services over ports. No I/O."]
    adapters["Adapters<br/>[Container: Rust library, culla-adapters]<br/>crates/adapters/ — Windows fs, EXIF/NEF, turbojpeg, SQLite"]
  end

  subgraph tools["Headless tools (not shipped in v1, ADR 0020)"]
    cli["CLI<br/>[Container: Rust binary, culla-cli]<br/>crates/cli/ — culla scan, culla preview (M1), culla plan (M2, dry run); apply, resume to come; wiring only"]
    bench["Bench<br/>[Container: Rust binary, culla-bench]<br/>crates/bench/ — benchmark harness; temp dirs only"]
  end

  db[("Session database<br/>[SQLite, one per source]<br/>event log, plan, journal")]
  cache[("Preview cache<br/>[files]<br/>%LOCALAPPDATA%\Culla\cache")]
  photos[("Photo folders<br/>[source, _rejected, destination]")]
  gh["GitHub Releases"]

  user --> ui
  ui -->|"invoke (typed commands, IpcError)"| shell
  ui -->|"GET http://culla.localhost/preview/…"| shell
  shell -->|"calls services, injects adapters"| core
  adapters -.->|"implement ports"| core
  cli -->|"calls services, injects adapters"| core
  bench -->|"drives services and adapters"| core
  adapters --> db
  adapters --> cache
  adapters -->|"read; move/copy on apply"| photos
  shell -->|"updater plugin, HTTPS"| gh
```

`culla scan <folder> [--no-subfolders] [--json]` resolves the folder (`winfs::resolve_folder`; off Windows the identity is reported as unavailable and the folder is scanned all the same), streams the scan with progress on stderr, groups each batch, reads each group's EXIF and prints the groups in capture-time order with the volume identity, the source key and the totals, as text or JSON. It writes nothing but stdout and stderr. Provisional, awaiting Margaux ([SPEC §10](SPEC.md#10-open-questions)): exit codes 0 done (also with metadata errors or held-back folders), 1 usage error, 2 folder refused, 3 folder unreadable; the off-Windows behaviour; the `--json` field set, unstable until M2 and marked `"schema": "unstable"`; std-only argument parsing and hand-written JSON.

`culla preview <folder> [--no-subfolders]` scans the same way, then asks the preview pipeline (`culla_adapters::pipeline`) for every group in capture-time order, one after another as fast as they come, and prints per photo the read, check, decode, resize, orient and encode times, the wait, the size and the bytes, then the totals (rate, wait p50 and p95, peak budgets, cache, cancellations). It reads the source only and writes nothing but stdout and stderr (ADR 0020, file-engine INV-03): each preview is measured and dropped, and a row keeps only its numbers, so memory does not grow with the number of photos. A `--out` option to write the previews was dropped (SPEC §10); `CULLA_PREVIEW_OUT` in the adapters' `real_samples` test writes them for a visual check. Provisional ([SPEC §10](SPEC.md#10-open-questions)).

`culla plan <folder> --decisions <log-file> [--keep move|copy --dest <folder>] [--raw-follows yes|no] [--no-subfolders] [--json]` is a dry run of apply (M2). It reads the decision log first (`culla_adapters::facts::read_text`: a regular file only, not a link or a cloud placeholder, at most 64 MiB, opened for reading), parses it in the core text form (`culla_core::decisions::codec`) and folds it, then scans like `culla scan`, with a destination inside the source left out of the scan (file-engine §3.2). Group ids are the positions `culla scan` prints (capture-time order from 1), since there is no session database yet. It takes a read-only snapshot of what exists under the destination and `_rejected` on the way to and inside the folders the decided groups would go into (`facts::snapshot_targets`: `symlink_metadata` per component and one `read_dir` per folder, never entering a link; a listing that fails or exceeds the per-folder cap marks the folder unreadable, so its groups are held), builds the plan (`culla_core::plan`), gathers the preflight facts with `facts::lookup` (each source, the folders between the source root and each source, the target folders, the folders above both roots, the two roots) and runs `culla_core::preflight`. Facts the adapters cannot look up yet stay unknown and fail closed, and the report lists them: free space (P5 blocks copies and cross-volume moves), the sync root (P17 warns), locks (P12, not checked: nothing is opened), and the mounted volumes (on Windows only the source's and destination's, by path; off Windows none, so P1 and P2 block, and with `--keep move` kept groups are planned as cross-volume moves). Culla's own preview pipeline is idle, since the process starts none (P16). It prints the operations, the groups held by the plan, missing members, the preflight blockers, holds, re-plans and warnings, and the totals, as text or JSON (`"schema": "unstable"`). It creates nothing (no `_rejected`, no destination, no session) and writes nothing but stdout and stderr (ADR 0020, file-engine INV-03). Provisional, awaiting Margaux ([SPEC §10](SPEC.md#10-open-questions)): flags, group ids, exit codes 0 to 5.

The web demo is the same `src/` build in demo mode with `DemoBackend`. It has no shell and no core. See [ADR 0014](adr/0014-backend-interface-with-build-time-implementations.md).

### 5.2 Core components (C4 level 3, hexagonal)

Three Rust crates, hexagonal ([ADR 0002](adr/0002-pure-rust-core-crate-without-tauri.md)):

- `crates/core` (`culla-core`): domain types, port traits, pure logic (grouping, decision log and `fold()`, `plan()`, journal state machine) and services that drive the ports (scan, session, apply executor). Until M2 the folder walk is called directly from `culla_adapters::scan`; it moves behind the `FileSystem` port then (ADR 0027). It does no I/O itself, has no Tauri dependency and uses `#![forbid(unsafe_code)]`. Tested on any OS with in-memory fakes.
- `crates/adapters` (`culla-adapters`): the real port implementations. Windows file operations, EXIF and NEF parsing, turbojpeg decode, the preview pipeline, SQLite store, disk cache. Win32 calls go through `windows-sys` 0.61 (MIT OR Apache-2.0), a Windows-only target dependency, used only in `winfs`. No Tauri dependency. Integration-tested on `windows-latest` (junctions, read-only files, locks, interrupted apply).
- `src-tauri`: wiring only (see 5.3).

```mermaid
flowchart LR
  subgraph core["crates/core (culla-core) — no I/O, no Tauri"]
    direction TB
    subgraph domain["Pure logic"]
      grouping["grouping<br/>basename pairing, sidecar rules"]
      decisions["decisions<br/>event log, fold()"]
      planner["plan<br/>targets, group suffixes"]
      journalsm["journal state machine"]
    end
    subgraph services["Services (generic over ports)"]
      scan["scan<br/>walk, EXIF order, reconcile"]
      session["session<br/>open, resume, record event"]
      preflight["preflight"]
      apply["apply executor"]
    end
    subgraph ports["Ports (traits)"]
      pfs["FileSystem"]
      pvol["VolumeIdentity"]
      pmeta["MetadataReader"]
      ppre["PreviewSource"]
      pstore["SessionStore"]
      pclock["Clock"]
    end
    fakes["in-memory fakes<br/>(test support)"]
  end

  subgraph adapters["crates/adapters (culla-adapters) — no Tauri"]
    afs["winfs<br/>no mmap, no link following,<br/>no-replace handle rename, create_new,<br/>remove_verified"]
    avol["winfs volume lookups<br/>GetVolumeInformationW, time zone"]
    ameta["metadata<br/>kamadak-exif, own IFD walker"]
    apre["preview pipeline<br/>reader threads, decode pool,<br/>LRU, disk cache, turbojpeg"]
    asql["store<br/>rusqlite, WAL"]
  end

  services --> domain
  services --> ports
  afs -.implements.-> pfs
  avol -.implements.-> pvol
  ameta -.implements.-> pmeta
  apre -.implements.-> ppre
  asql -.implements.-> pstore
  fakes -.implements.-> ports
```

| Component | Crate | Responsibility | Notes |
|---|---|---|---|
| `grouping` | core | Build groups (`primary`, `raw`, `sidecars`) by case-insensitive basename within one folder. Attach each sidecar to the file it describes. Collect unknown extensions for the review screen. Also decides which folders the walk enters and which entries are excluded, with the reason (`ScanPolicy::dir_action`, file-engine §3.2). Input is plain data (`ScanEntry`); `culla_core::names` holds `fold()` and name validation (§3.4). | [ADR 0007](adr/0007-pair-files-by-basename-within-one-folder.md), [0023](adr/0023-bare-sidecars-follow-the-nef.md), [0027](adr/0027-scan-edge-cases-left-out-of-grouping.md) |
| `decisions` | core | Events `Decided`, `Cleared`, `Undo`, `Redo` with their `cause` (user or reconcile), `fold(log) → Decisions` (group states and the undo and redo stacks; a log that breaks a precondition stops the fold and is reported as corrupt), the command methods that check the preconditions and locks and return the event to append, and `codec`, the text form of events and folds used by the golden fixtures. In (M2 slice A); the session store that persists events comes later in M2. | [ADR 0005](adr/0005-decision-state-as-append-only-event-log.md), [0006](adr/0006-arrow-keys-do-not-change-an-existing-decision.md), [0024](adr/0024-reconcile-event-for-a-file-joining-a-decided-group.md). Golden fixtures shared with the TS reducer. |
| `plan`, `preflight` | core | `plan()` is in (M2 slice B, `culla_core::plan`): pure over plain data (the session's groups and members, the decisions, the settings and a snapshot of what exists under the two target roots), it expands decided groups into operations with group-consistent suffixes and the kind per file-engine §7.2, and lists held groups and missing members. Preflight is in (M2 slice C, `culla_core::preflight`): the rules P1 to P17 as pure checks over the plan and a plain-data snapshot of facts the adapter gathers read-only, giving blockers, held groups, re-plans and warnings. The adapter that gathers the facts, and byte and time estimates, come later in M2. | Details in [file-engine.md](design/file-engine.md) §7 |
| journal state machine, apply executor | core | Legal transitions per operation; drive the operations through `FileSystem`, write each state through `SessionStore`, pause and cancel, roll forward on resume. In (M2 slice D, `culla_core::journal`): the states and edges of file-engine §9.2, the plan-to-journal mapping and replay, the recovery table of §10.2 as data, and `run`, one executor for apply and resume over a `Disk` port (one method per step of §9.3, implemented later in `winfs`) and a `Store` port (the journal table). `culla_core::applylog` renders the plain-text apply log from the journal (file-engine §9.8), escaping names with the shared set of `culla_core::text`. | [ADR 0010](adr/0010-journaled-apply-with-roll-forward-only.md) |
| `scan`, `session` | core | Drive the walk (exclude `_rejected/` and an in-source destination), stream groups in filename order, request capture-time order, reconcile with the stored session, append events. Until M2 the walk itself is `culla_adapters::scan` over `std::fs`, called directly; it moves behind the `FileSystem` port in M2 ([ADR 0027](adr/0027-scan-edge-cases-left-out-of-grouping.md)). | [ADR 0008](adr/0008-key-sessions-and-caches-by-volume-serial-and-relative-path.md) |
| `scan` | adapters | Read-only streamed walk with `std::fs::read_dir` only: entries described from the listing (`file_type`, non-following `metadata`, Windows attributes), no link it sees is entered, each folder re-checked with `symlink_metadata` just before it is listed (listing is still by path, so a swap in that window is left to preflight and apply until handle-relative listing in M2), listed completely or reported unlisted (never partially), one batch per folder with its `NKSC_PARAM`, folders depth-first in folded-name order, depth and entry caps. Asks `grouping` which folders to enter. Interim: moves into `winfs` behind the `FileSystem` port in M2 (ADR 0027). | [file-engine §3.1](design/file-engine.md), threat model T2, T2b |
| `winfs` | adapters | Open with `FILE_FLAG_OPEN_REPARSE_POINT` and refuse reparse points at each step, read into buffers (never mmap). Rename through the checked handle with no-replace semantics ([ADR 0022](adr/0022-rename-through-the-checked-handle.md)): an existing target is a hard error, and a cross-volume rename fails with `ERROR_NOT_SAME_DEVICE`. Copy with `create_new`; both verify reads (destination and source) use `FILE_FLAG_NO_BUFFERING` ([ADR 0021](adr/0021-unbuffered-source-re-read-for-hash-3.md)); hash the source while copying, fsync, read the destination back unbuffered, hash the source again. Owns `remove_verified`, the single audited removal function. In M1 it holds only read-only lookups: `resolve_folder` (refuses a chosen folder that is a link or a cloud placeholder, canonicalizes, validates every name, then `GetVolumePathNameW`, `GetVolumeNameForVolumeMountPointW`, `GetVolumeInformationW` on the GUID path, `GetDriveTypeW`) gives a folder's `VolumeInfo` and its `Source`, refusing network drives, GUID-only volumes and serial 0; the result is a session lookup key only, and M2 re-reads the serial by handle before any operation (file-engine §3.1), and `local_utc_offset_minutes` gives the PC's UTC offset at an instant for the file-time fallback ([ADR 0028](adr/0028-capture-time-sources-and-order.md)); off Windows the first returns "unsupported" and the offset is UTC. Interim: called directly, as free functions, until the `VolumeIdentity` port lands with the session service (M2). | [ADR 0004](adr/0004-never-delete-or-overwrite.md). `unsafe` for Win32 calls is confined here (`winfs/win32.rs`, checked by `check_lint_allows.py`). |
| `volume` | core | Volume identity, pure: `VolumeId` (serial), `VolumeInfo` (one lookup), `VolumeRecord` (the stored row, refreshed by `observe`), `Source` and `SourceKey` (serial + folded path from the volume root), the run binding `bind` and the GUID-based `relation` (file-engine §6.3), and the supported path forms (`classify_path`, `rel_under_root`). | [ADR 0008](adr/0008-key-sessions-and-caches-by-volume-serial-and-relative-path.md), story US-09 |
| `metadata` | adapters | `exif`: `kamadak-exif` 0.6 (`read_raw` only: the adapter checks the TIFF or JPEG magic bytes and extracts the JPEG's APP1 Exif payload itself, any other container is `NoExif`) on the first 128 KiB (`EXIF_HEAD_BYTES`) of the JPEG, or of the NEF of a lone NEF, read into memory with `continue_on_error`, so a MakerNote or GPS IFD past the cap is skipped and the rest kept; tags handed to `culla_core::exif` as plain data (`RawExif`), which parses times, orientation, lens and exposure into `PhotoMeta` and sorts groups with `capture_order` ([ADR 0028](adr/0028-capture-time-sources-and-order.md)). Only an I/O error fails a read; a parser panic is caught per file. Interim: called directly, as free adapter functions (`read_group_meta`, `read_photo_meta`), until the scan service and the `MetadataReader` port land, like the scan ([ADR 0027](adr/0027-scan-edge-cases-left-out-of-grouping.md)). Own TIFF/IFD walker (pure, in `culla_core::ifd`, fed by positioned reads from `metadata::nef_preview`) finds the largest embedded JPEG in a NEF. Fuzz targets. | [ADR 0011](adr/0011-own-ifd-walker-for-nef-previews-and-kamadak-exif.md) |
| preview pipeline | adapters | 1–2 reader threads, 2–4 decode workers, prefetch 5 ahead and 2 behind, memory LRU of about 12 screen previews, disk cache, orientation. In since M1 slice 5: one preview from JPEG bytes in memory, `preview::build_preview` (camera JPEG, or a lone NEF's embedded JPEG from `nef_preview::read_preview_bytes`). The sizes, the pixel cap and the orientation are pure code in `culla_core::preview`: the preview fits 2880×1800 in the photo's orientation without upscaling, decoded at the smallest `M/8` that covers it (1/2 for 24 MP, 3/8 for 45 MP). Culla's own frame check (`ifd::check_jpeg`, 100 MP, 25 MP for a multi-scan frame, 64 MiB, SOI, a scan header and EOI) runs before turbojpeg, whose header must agree; then scaled RGB decode, `fast_image_resize` Lanczos3, orientation, JPEG q88 4:2:0; a panic fails one preview (`catch_unwind`). Since M1 slice 7, `pipeline` runs it on reader threads and decode workers with prefetch and the in-memory cache (below), over the adapter-side `pipeline::PreviewSource` trait (`FolderSource` reads the scan's files); the disk cache comes later. | [ADR 0012](adr/0012-turbojpeg-scaled-decode-preview-pipeline.md) |
| `store` | adapters | One SQLite database per source: sessions, events, plans, journal. In (M2, `culla_adapters::store`): `SessionsDir` (the injected sessions folder, `<key>.sqlite` and `<key>.lock`), `SessionDb` (open with the checks and settings of file-engine §2.2, sessions, groups, members, the decision log through `record`, plans), `PlanStore` (the core's journal `Store` for one plan, under the source lock). | [ADR 0009](adr/0009-sqlite-per-source-for-sessions-and-journal.md) |

The port list is a starting point and may change during M0.

#### Preview pipeline, M1 slice 5

How [ADR 0012](adr/0012-turbojpeg-scaled-decode-preview-pipeline.md) is built so far: the decode step (slice 5) and the threads, prefetch and in-memory cache (slice 7, below); the disk cache comes later.

* **Sizes** (`culla_core::preview`, pure). The preview fits a box given as long × short edge (`PreviewBox::G14`, 2880×1800) in the photo's own orientation and is never upscaled: a 3:2 photo becomes 2700×1800, or 1800×2700 for a portrait, so it fills the G14's screen height (decided by Margaux, 27 Nov 2026; US-07). The DCT scale is the smallest `M/8` (passed reduced, as libjpeg-turbo matches factors exactly) whose output covers that size on both sides, so the resize only ever shrinks: 1/2 for 24 MP (3024×2016) and 3/8 for 45 MP (3096×2064). A JPEG already inside the box is decoded whole and not resized.
* **Guard before the decoder** (threat model T5). Culla's own frame-header parser (`ifd::check_jpeg`, the one the NEF walker uses) checks the bytes first: at most 64 MiB, SOI, EOI (so a truncated file is refused), an 8-bit baseline, extended or progressive frame followed by a valid scan header (SOS), and at most 100 MP declared. A multi-scan frame (`JpegFrame::multi_scan`: progressive, SOF2, or non-interleaved, a first scan with fewer components than the frame, Ns < Nf, even in SOF0 or SOF1) is capped lower, at 25 MP (`Limits::max_multi_scan_pixels`), because libjpeg-turbo then holds the whole image's coefficients whatever the scale (`has_multiple_scans` in jdinput.c); this is a provisional default (SPEC §10). turbojpeg's header must then report the same size. No pixel buffer is allocated before both checks. The decode and resize buffers and the oriented buffer (`preview::orient`) are reserved with `try_reserve_exact`, so a failed reservation fails that preview; the input, the encoded output and libjpeg-turbo's own working memory are not reserved that way.
* **Pipeline** (`culla_adapters::preview::build_preview`): RGB decode with `set_scaling_factor`, `fast_image_resize` Lanczos3 to the planned size, orientation applied after the resize (`culla_core::preview::orient`, all eight EXIF values), JPEG at q88 with 4:2:0 (4:4:4 is open, SPEC §10). The orientation comes from the EXIF reader; the output carries no EXIF and no ICC profile (accepted for v1, SPEC §9). One call holds the input (up to 25 MB for a 45 MP camera JPEG), a decode buffer (about 6 MP, 18 MB for 24 and 45 MP sources on the G14), the resized and turned buffers (5 MP, 15 MB each) and the output (about 1 MB), so about 50–60 MB at peak (NFR-PERF-09); a multi-scan JPEG (progressive or non-interleaved) also makes libjpeg-turbo hold the whole image's coefficients (Nikon bodies write interleaved baseline).
* **Isolation.** Each call creates its own turbojpeg handles and runs under `catch_unwind`, so a panic fails that preview only (`PreviewError::Panicked`). libjpeg-turbo reports its errors as return codes, which come back as `PreviewError::Decode`; a memory-safety bug inside the C library cannot be caught in-process.
* **Crates.** `turbojpeg` 1.x (MIT OR Unlicense) with `default-features = false, features = ["cmake"]` (no `image` integration), and `fast_image_resize` 5.x (MIT OR Apache-2.0) with `default-features = false`. `turbojpeg-sys` builds the bundled libjpeg-turbo (IJG, BSD-3-Clause and Zlib) with CMake; NASM is used for SIMD when it is on `PATH`, and without it the library builds as plain C, which decodes several times slower. Release and benchmark builds need NASM; CI needs CMake (on both GitHub runners) and should install NASM so the same code is tested (roadmap M6). libjpeg-turbo's licence asks binary distributions to credit the Independent JPEG Group and reproduce its BSD and Zlib notices; the installer's third-party notices must include them (roadmap M6).
* **Measured.** Timings come from B-06 and B-07 on the G14 ([benchmarks.md](benchmarks.md)); the real-sample test prints per-step timings but runs wherever the samples are.

#### Preview pipeline threads, prefetch and cache, M1 slice 7

* **Policy** (`culla_core::prefetch`, pure). `wanted(position, len, direction, window)` lists the positions to have ready, highest priority first: the current photo, then 5 ahead nearest first, then 2 behind; "ahead" follows the direction of travel, so moving backward prefetches earlier photos. `Scheduler` hands out the highest-priority wanted photo that is not cached, in flight, failed or refused by the cache since the window last changed, and reports in-flight work that left the window. `Lru` keeps the keys and sizes of the cache, capped at 12 previews and 48 MiB (`Capacity::DEFAULT`), and evicts least recently used outside the window first, then the window from its lowest priority up; a preview that would itself go first is not admitted. `Budget` is a byte counter with a hard limit; `Budgets::DEFAULT` is 128 MiB for files read and 256 MiB of working memory, 432 MiB with the cache. `Plan::working_bytes` is the largest step of one call (decode; decode and resize buffers; resize and turned buffers; turned buffer and the encoder's output buffer) plus 8 MiB for libjpeg-turbo (`DECODER_SLACK_BYTES`); the resize step also counts the intermediate image of a separable convolution, assumed `resized.width` × `decoded.height` × 3 bytes; about 58 MB for 24 MP and 59 MB for 45 MP on the G14. The budgets are hard caps on what is reserved; what libjpeg-turbo and `fast_image_resize` really allocate is estimated, not measured, until B-10; `coefficient_bytes` bounds a multi-scan frame's coefficients at 2 bytes per component sample (`JpegFrame::components`), about 150 MB at the 25 MP cap. All provisional (SPEC §10).
* **Threads** (`culla_adapters::pipeline`, std only: one `Mutex`, one `Condvar`, no new dependency). One reader thread by default takes the next photo from the scheduler, reserves its length in the input budget (waiting for room), reads it into a buffer through a `PreviewSource` (`FolderSource`: the camera JPEG, or a lone NEF's largest embedded JPEG; never mapped) and queues it. 2 to 4 decode workers take the queued photo of highest priority, run Culla's frame check and plan, take the single multi-scan slot if the frame is multi-scan, reserve the call's working bytes (and coefficients) in the working budget, and run the decoder (`build_preview`). While a job waits for working memory, no job of lower priority is admitted ahead of it, so small prefetches cannot starve the current photo. Known limit: a job still queued (read, not yet taken by a worker) does not hold back the workers' own jobs, so with every worker waiting on memory the current photo can sit in the queue until one of them is done. The result goes into the cache if the photo is still wanted; a preview the cache refuses is reported as `Status::NotAdmitted` (not made again until the window moves), and one larger than the whole cache fails (`TooLargeForCache`). A call larger than its whole budget fails that photo (`OverBudget`). Each job has a drop guard: if a thread unwinds outside the `catch_unwind` regions, the job's budgets are given back and the photo is marked failed, and the thread's loop is started again (`supervise`), so a single reader is never lost and the pipeline does not stall. An unwind with no job held (before a photo is taken) fails nothing. Restarts back off exponentially, from 10 ms (`RESTART_MIN`) doubling to 1 s (`RESTART_MAX`), back to 10 ms once a loop ran at least 1 s before unwinding, so a loop that keeps unwinding does not spin; the pause waits on the shared condition variable and ends at once on shutdown (provisional, SPEC §10). A multi-scan job that has waited for working memory stays in the waiting list while it then waits for the multi-scan slot, so it also holds back lower-ranked single-scan jobs until the running multi-scan decode is done (bounded by that one decode). `Pipeline::status` only looks (it does not touch the LRU); `wait` and `get` mark a ready preview as used. With the defaults four 45 MP calls run at once, and one 25 MP multi-scan call runs next to a 24 MP one but never next to a second multi-scan one, so the multi-scan worst case of NFR-PERF-09 (four at once, about 600 MB of coefficients) cannot happen.
* **Cancellation.** `show(position, direction)` or `set_wanted` replaces the wanted list and wakes every thread. Work on a photo that left it stops at its next check: before or while a reader waits for budget, when a worker picks from the queue, while it waits for budget or the slot; a decode already running finishes and its result is dropped, since libjpeg-turbo cannot be interrupted.
* **Isolation.** A panic in a source read, the frame check or the decoder fails that photo only (`PipelineError::Panicked`, or `Preview(Panicked)`); the thread goes on and the budgets are given back. The lock is taken back from a poisoned state: no foreign code runs while it is held. Dropping the pipeline stops and joins its threads.
* **Failures** are kept per photo until `retry`; the scheduler does not hand a failed photo out again, so a pulled card does not spin (NFR-REL-12).

### 5.3 Shell components (`src-tauri`, wiring only)

| Component | Responsibility |
|---|---|
| Commands | Thin `#[tauri::command]` wrappers: map arguments to core service calls, map errors to `IpcError`. They take opaque IDs (session, group, plan), never file paths from the webview. |
| `culla://` scheme handler | Async custom URI scheme. Serves previews by ID from the current scan only. See [ADR 0013](adr/0013-deliver-images-through-a-custom-uri-scheme.md). |
| App state | Registry of open sessions, the ID → path map of the current scan, the apply task handle (pause, cancel). |
| Composition root | Builds the `culla-adapters` implementations and injects them into the core services. |
| Capabilities and CSP | One capability for the `main` window, minimal `core:*` permissions, no fs or shell plugin, `AppManifest::commands` in `build.rs`, so each command needs an `allow-<command>` permission in the `main` capability. |
| Updater | `tauri-plugin-updater`, checks `latest.json` on GitHub Releases. |

The folder picker opens from Rust (dialog called by a command), so the webview never sends a path. This keeps the "IDs, not paths" rule without a dialog permission in the webview. To confirm during M0.

### 5.4 UI components (`src`)

| Component | Responsibility |
|---|---|
| Screens | Start, Swipe, Review, Apply ([ux.md](ux.md) (planned)). |
| Card stack | Motion `drag="x"`, at most 3 cards mounted, visible Keep and Reject buttons as the single-pointer alternative to dragging (WCAG 2.5.7), commit on offset or velocity threshold, `img.decode()` before a card enters. [ADR 0015](adr/0015-motion-for-swipe-physics.md) |
| Keyboard controller | Key map from SPEC §4.1. Ignores `event.repeat` on decision keys. Drives the same exit animation as a drag. |
| Decision store | Reducer over the event log. Commits first, then calls `Backend.recordEvent`. |
| `Backend` interface | `TauriBackend` (generated bindings + `culla://` URLs) or `DemoBackend` (bundled samples, simulated apply), chosen at build time. |
| Bindings | `src/bindings.ts`, generated from Rust. Never edited by hand. [ADR 0019](adr/0019-generate-typescript-bindings-with-tauri-specta.md) |
| Styles | `src/styles/tokens.css` from the design system. See [8.6](#86-design-tokens). |

## 6. Runtime view

Names of commands are illustrative. The exact journal states and transitions are owned by SPEC §5.2 until [file-engine.md](design/file-engine.md) lands, then by file-engine.md.

### 6.1 Open a folder and stream the scan

```mermaid
sequenceDiagram
  actor U as User
  participant UI as UI (src)
  participant SH as Shell (commands)
  participant C as Core (session, scan)
  participant FS as FileSystem / VolumeIdentity
  participant DB as SessionStore (SQLite)

  U->>UI: Choose source folder
  UI->>SH: open_source(options)
  SH->>SH: Native folder dialog (from Rust)
  SH->>C: open(path, options)
  C->>FS: volume serial + relative path
  C->>DB: find session for (serial, relpath)
  DB-->>C: existing session or none
  C-->>UI: SessionInfo {id, resumable, counts}
  opt Session exists
    U->>UI: Resume or start fresh
  end
  UI->>SH: start_scan(sessionId, channel)
  loop Walk folders (no link following, skip _rejected and in-source destination)
    C->>FS: read_dir
    C->>C: group by basename within the folder
    C-->>UI: GroupBatch (filename order)
  end
  Note over UI: First photo shown after the first batch
  C->>C: reconcile with session (missing flagged, new = undecided)
  par Background EXIF pass
    loop Each group
      C->>FS: read first ~128 KB
      C->>C: DateTimeOriginal, orientation
    end
    C-->>UI: CaptureOrder + EXIF summaries
  end
  alt No decision made yet
    UI->>UI: Re-sort by capture time
  else User has started swiping
    UI->>UI: Keep current order
  end
```

Streaming uses a Tauri IPC channel. Batches are small enough that the first one arrives within the first-photo budget.

### 6.2 Swipe decision and autosave

```mermaid
sequenceDiagram
  actor U as User
  participant K as Keyboard / drag
  participant R as Decision store (reducer)
  participant CS as Card stack (Motion)
  participant BE as Backend (TauriBackend)
  participant C as Core (session)
  participant DB as SQLite

  U->>K: Press → (or drag past threshold)
  K->>K: Ignore if event.repeat
  K->>R: decide(groupId, kept)
  alt Group already decided
    R-->>CS: shake + toast "Press U to undo"
    Note over K,R: Same rule for ←/→, drag and the Keep/Reject buttons (ADR 0006, confirmed 27 Nov 2026)
  else Undecided
    R->>R: append Decided {groupId, verdict}, clear redo stack, advance index
    R-->>CS: start exit animation (does not block input)
    R->>BE: recordEvent(event)
    BE->>C: record_event(sessionId, event)
    C->>DB: INSERT in one transaction (WAL)
    DB-->>C: ok
    C-->>BE: ok
    BE->>C: prefetch_hint(index)
    C->>C: schedule 5 ahead, 2 behind
  end
```

If `record_event` fails, the UI keeps its state and surfaces the `IpcError`. Retry and user messaging are specified in [ux.md](ux.md) (planned) (to decide).

### 6.3 Image preview through `culla://`

```mermaid
sequenceDiagram
  participant CS as Card stack
  participant WV as WebView2
  participant H as culla:// handler (async)
  participant P as Preview pipeline (adapters)
  participant M as Memory LRU (~12)
  participant DC as Disk cache
  participant IO as Reader thread (1–2)
  participant W as Decode workers (2–4)

  CS->>WV: img.src = http://culla.localhost/preview/{id}/screen
  WV->>H: GET
  H->>P: get(id, size)
  alt id not in current scan
    P-->>H: not found
    H-->>WV: 404
  else Memory hit
    P->>M: lookup
    M-->>H: JPEG bytes
  else Disk hit
    P->>DC: key (volume serial, path, size, mtime)
    DC-->>P: JPEG bytes
    P->>M: insert
  else Miss
    P->>IO: read file into buffer (never mmap)
    IO->>W: bytes
    alt NEF
      W->>W: IFD walk, largest embedded JPEG
    end
    W->>W: turbojpeg scaled decode, resize, orient, encode q85–90
    W->>M: insert
    W->>DC: write
  end
  H-->>WV: 200 image/jpeg, Cache-Control immutable
  CS->>CS: await img.decode(), then promote card
```

The 100% zoom view requests the full-size image on demand through the same scheme. Route and tiling are to decide in M1.

### 6.4 Apply with journal

```mermaid
sequenceDiagram
  actor U as User
  participant UI as Review / Apply screens
  participant C as Core services (plan, preflight, apply)
  participant DB as Journal (store adapter)
  participant FS as FileSystem (winfs adapter)

  U->>UI: Enter (open review)
  UI->>C: build_plan(sessionId)
  C->>C: plan() — pure, group-consistent suffixes
  C->>FS: preflight (writable, free space, paths, locks, links)
  C-->>UI: Plan + preflight results + bytes and ETA
  U->>UI: Apply, then confirm dialog with counts
  UI->>C: apply(planId, channel)
  C->>DB: write all operations as pending (one transaction)
  loop Each operation, in order
    C->>FS: refuse links on the path
    alt Move, same volume, or reject
      C->>DB: renaming
      C->>FS: no-replace rename via checked file and folder handles
      Note right of FS: existing target = hard error for the whole group
      C->>DB: committed (done when the plan closes)
    else Move across volumes, or copy
      C->>DB: copying (attempt, partial path)
      C->>FS: copy to *.culla-partial (create_new), hash source while copying, set times, fsync
      C->>DB: verifying (hash 1)
      C->>FS: unbuffered read-back of destination (hash 2), unbuffered re-read of source (hash 3)
      C->>C: all three hashes match? (no = failed, partial removed, source kept)
      C->>FS: rename partial into place via its handle, flush
      C->>DB: committed
      alt Copy
        C->>DB: done
      else Move, once every member of the group is committed
        C->>FS: remove_verified(source)
        C->>DB: source_removed, then done
      end
    end
    opt A member failed
      C->>DB: rest of the group failed, committed moves copied_source_kept
    end
    C-->>UI: progress
    opt Sharing violation
      C->>C: retry with backoff, then mark failed and continue
    end
  end
  C-->>UI: report + log file
```

Pause holds the loop between files. Cancel stops after the current file. States, edges and the recovery table are owned by [design/file-engine.md](design/file-engine.md) §9–§10. Undecided groups are never part of the plan.

### 6.5 Resume after a crash or a pulled card

```mermaid
sequenceDiagram
  participant App as Shell (startup)
  participant C as Core (apply executor)
  participant DB as Journal (store adapter)
  participant FS as FileSystem / VolumeIdentity
  participant UI as UI

  App->>C: check for unfinished applies
  C->>DB: operations not in done or failed
  DB-->>C: interrupted plan
  C-->>UI: notice "An apply was interrupted"
  C->>FS: source and destination volumes present, serials match?
  alt Volume missing
    C-->>UI: ask to reconnect the drive
  else Volumes present
    loop Each unfinished operation
      C->>FS: inspect source, partial and target
      C->>C: next step from journal state + what is on disk
      opt Stale *.culla-partial
        C->>FS: remove_verified(partial)
      end
      C->>FS: roll forward (never back)
      C->>DB: update state
    end
    C-->>UI: report + log file
  end
  Note over App,UI: The decision session resumes the same way: events replayed by fold()
```

The exact rule for each journal state is in [file-engine.md](design/file-engine.md). To decide: whether resume starts on its own or waits for a confirm (SPEC §5.2 says it rolls forward "the next time the app opens").

## 7. Deployment view

```mermaid
flowchart LR
  subgraph ci["GitHub Actions (windows-latest)"]
    rp["release-please tag"] --> ta["tauri-action<br/>NSIS + updater artefacts"]
  end
  ta -->|"draft release"| rel["GitHub Releases<br/>Culla_x.y.z_x64-setup.exe<br/>latest.json + .sig"]

  subgraph pc["User's Windows PC"]
    inst["Per-user install<br/>%LOCALAPPDATA% (no admin)"]
    wv["WebView2 runtime<br/>(downloadBootstrapper)"]
    data["%LOCALAPPDATA%\Culla<br/>cache\ + session databases"]
  end
  rel -->|"download"| inst
  inst -->|"updater check, HTTPS, signature verified"| rel

  subgraph cfw["Cloudflare Worker culla (static assets only)"]
    demo["Demo build of src/<br/>~25 photos AVIF/WebP + EXIF JSON"]
  end
  ci2["Workers Builds<br/>(push to main)"] -->|"pnpm build:demo, wrangler deploy"| demo
  acc["Cloudflare Access<br/>culla.margauxfaurie.com"] -->|"signed-in visitors only"| demo
```

| Node | Details |
|---|---|
| Installer | NSIS only, per-user, WebView2 through the default bootstrapper. Unsigned for v1 (SmartScreen note in README). |
| Updater | `tauri-plugin-updater`, its own signing key (private key in CI secret `TAURI_SIGNING_PRIVATE_KEY`, public key in config). Key loss strands installed users: custody in [releasing.md](releasing.md) (planned). |
| Local data | Preview cache in `%LOCALAPPDATA%\Culla\cache`. Session databases in `%LOCALAPPDATA%\Culla\sessions`, a small app-level settings store beside them (last move or copy choice, last destination used, destination per source folder; ADR 0029), apply logs in `%LOCALAPPDATA%\Culla\logs`. Nothing is written into the source folder except `_rejected/` on apply. |
| Web demo | Worker `culla`, static assets only, at `culla.margauxfaurie.com`, behind the site's Cloudflare Access policy until the portfolio opens (SPEC §2). No server code. Workers Builds builds and deploys it on every push to `main` (no preview URLs, decided by Margaux; no preview builds and workers.dev off are proposed, to confirm). Config in `wrangler.jsonc`, response headers (CSP and the rest) in `public-demo/_headers`, which Vite copies into `dist-demo/` in demo mode only. Settings: [deploy-demo.md](deploy-demo.md). |
| Later | winget manifest after v1; SignPath signing once v1 is released ([ADR 0016](adr/0016-per-user-nsis-and-signed-updater-code-signing-deferred.md)). |

## 8. Crosscutting concepts

### 8.1 Error model

- Core: one `thiserror` enum per module. No `anyhow` in library code.
- Commands return `Result<T, IpcError>`. Tauri requires the error to be `Serialize`. `IpcError` is tagged so TS gets a discriminated union:

```rust
#[derive(Debug, thiserror::Error, serde::Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum IpcError {
    #[error("not found")]            NotFound { id: String },
    #[error("volume not present")]   VolumeMissing { label: Option<String> },
    #[error("preflight failed")]     Preflight { checks: Vec<PreflightIssue> },
    #[error("file locked")]          Locked { group_id: String },
    #[error("i/o error")]            Io { message: String },
    #[error("cancelled")]            Cancelled,
}
```

  The variants above are a starting set, not a contract. Messages sent to the UI never contain raw OS paths outside the user's own folders.
- UI: `switch (err.kind)` with an exhaustive check. Copy follows the design system voice.
- Per-file apply errors do not abort the apply. They mark the operation `failed` and land in the report.

### 8.2 Type-safe IPC bindings

Rust types and commands are the source. `tauri-specta` generates `src/bindings.ts`, pinned to an exact RC version. CI regenerates and fails on `git diff --exit-code`. Fallback if tauri-specta stalls: `ts-rs` for types plus thin hand-written `invoke` wrappers. Decision event types are defined in Rust and exported, so the two reducers share one shape. See [ADR 0019](adr/0019-generate-typescript-bindings-with-tauri-specta.md).

### 8.3 Concurrency

| Work | Where |
|---|---|
| File reads for previews and EXIF | 1–2 sequential reader threads (SD cards and HDDs suffer under parallel reads); the preview pipeline uses 1 by default |
| Decode, resize, encode | 2–4 worker threads (std, `pipeline::default_workers`: half the logical CPUs), at most one multi-scan decode at a time, within the working-memory budget |
| Preview thread restarts | After an unwind outside the per-photo isolation, `supervise` restarts the loop after a pause of 10 ms doubling to 1 s (`RESTART_MIN`, `RESTART_MAX`, provisional, SPEC §10), reset once a loop ran 1 s; shutdown ends the pause at once |
| SQLite writes | One writer per session database |
| Apply | One task, sequential operations, pausable between files |
| UI | Never waits on I/O. Decisions commit in the reducer first. |

### 8.4 Logging

- Two logs, both local. No telemetry.
  - Apply log: a plain-text record of every operation and its outcome, written at the end of each run of a plan (an apply, a resume, a redo) to `%LOCALAPPDATA%\Culla\logs`, openable from the report. The text is rendered by `culla_core::applylog` (pure); the adapter writes it to a new file with `create_new`. Format in [file-engine.md](design/file-engine.md) §9.8.
  - Diagnostic log: rotating file in `%LOCALAPPDATA%\Culla\logs`, for bug reports. Library and level to decide (`tracing` is the usual choice).
- The decision event log in SQLite is data, not a log in this sense.

### 8.5 Security summary

Full analysis in [threat-model.md](threat-model.md). The main controls:

- The webview has no fs or shell plugin permissions. Commands take opaque IDs. `AppManifest::commands` limits what is callable: each command needs an `allow-<command>` permission in the `main` capability.
- Strict CSP, nothing remote. `img-src` allows only `'self'` and the `culla` scheme origin (`http://culla.localhost` on Windows).
- The scheme handler serves only IDs from the current scan.
- Every destination comes from `plan()` and is checked to sit under its root. No link following at scan time or at apply time; links on the path are refused at apply time too.
- No overwrite: renames go through the checked handle with no-replace semantics ([ADR 0022](adr/0022-rename-through-the-checked-handle.md)), so the OS refuses an existing target; copies use `create_new`. There is no check-then-rename step.
- `remove_verified` in `culla-adapters` is the single audited removal function. It removes only the source of a verified cross-volume move and Culla's own `*.culla-partial` files. `std::fs::remove_*` is banned outside `remove_verified`; `std::fs::rename` is banned everywhere (the adapters rename through the checked handle, ADR 0022). Both through clippy `disallowed-methods`.
- Parsers (EXIF, IFD walker, embedded JPEG) are fuzzed with `cargo-fuzz`, with decode size limits.
- Supply chain: cargo-deny, pnpm hardening, CodeQL, pinned or locked actions, Scorecard.
- Updater artefacts are signed and served over HTTPS.

To decide (ADR candidate): Tauri isolation pattern. Culla loads no remote content and the isolation iframe cannot load ES modules on Windows, so the research leans towards not using it.

### 8.6 Design tokens

- Tokens are copied from the Portfolio Design System `tokens.json` into `src/styles/tokens.css` as CSS variables, with a header comment naming the source version.
- Start, review and apply screens use the cream theme. Swipe and zoom screens use the Night theme (`paper` #0c0b0a, `ink` #f1e9d8), set by a theme attribute on the screen root.
- `orange` is the single accent (Apply, progress line). `keep` (sage, about #8fd3a8) is used only for keep feedback and the Kept badge. Reject has no colour.
- Bricolage Grotesque is self-hosted. No shadows, no gradients, dots for loading.
- Animations read `prefers-reduced-motion`.
- Both additions (`keep`, Night for photo surfaces) go back into the design system.

### 8.7 Paths and identity

- Inside the core, files are identified by (volume serial, relative path). Absolute paths are rebuilt from the current mount at use time. A source's key is `culla_core::volume::SourceKey` (serial and the path from the volume root, folded per component); the adapters resolve a folder to it with `winfs::resolve_folder`.
- Long paths: Rust std adds `\\?\` internally, but that does not cover raw Win32 calls. The adapters add the `\\?\` prefix themselves for `CreateFileW` and the rename calls. Deep mirrored destinations are covered by tests.
- Files on removable media are read into buffers, never memory-mapped, and handles are released before any move.
- The data root (`%LOCALAPPDATA%\Culla`, holding the per-source session databases in `sessions`, `cache`, `logs`, and a small app-level settings store beside them with the last move or copy choice, the destination used for each source folder and the last one used anywhere, which a new session starts with, ADR 0029) is not looked up inside the adapters. The composition root resolves it once (`SHGetKnownFolderPath(FOLDERID_LocalAppData)`) and injects it through config; `culla-cli`, `culla-bench` and tests pass their own root. This keeps every write location testable.

## 9. Architecture decisions

ADR 0000 records how decisions are written. Index with status: [adr/README.md](adr/README.md).

| ADR | Decision |
|---|---|
| [0001](adr/0001-use-tauri-2-rust-and-react.md) | Tauri 2 + Rust + React instead of Electron or a native UI |
| [0002](adr/0002-pure-rust-core-crate-without-tauri.md) | Pure core crate, separate adapters crate, no Tauri in either |
| [0003](adr/0003-stage-decisions-in-a-queue-until-explicit-apply.md) | Stage decisions in a queue; nothing touches the disk until an explicit apply |
| [0004](adr/0004-never-delete-or-overwrite.md) | Never delete or overwrite |
| [0005](adr/0005-decision-state-as-append-only-event-log.md) | Decision state as an append-only event log |
| [0006](adr/0006-arrow-keys-do-not-change-an-existing-decision.md) | Arrow keys don't change an existing decision |
| [0007](adr/0007-pair-files-by-basename-within-one-folder.md) | Pair files by case-insensitive basename within the same folder only |
| [0008](adr/0008-key-sessions-and-caches-by-volume-serial-and-relative-path.md) | Key sessions and caches by volume serial + relative path |
| [0009](adr/0009-sqlite-per-source-for-sessions-and-journal.md) | SQLite (rusqlite) per source for sessions and the journal |
| [0010](adr/0010-journaled-apply-with-roll-forward-only.md) | Journaled apply: copy, hash, fsync, verify, rename; roll forward only |
| [0011](adr/0011-own-ifd-walker-for-nef-previews-and-kamadak-exif.md) | Own TIFF/IFD walker for NEF previews; kamadak-exif for EXIF |
| [0012](adr/0012-turbojpeg-scaled-decode-preview-pipeline.md) | turbojpeg scaled decode + fast_image_resize; no mmap on removable media |
| [0013](adr/0013-deliver-images-through-a-custom-uri-scheme.md) | Deliver images through a custom URI scheme |
| [0014](adr/0014-backend-interface-with-build-time-implementations.md) | `Backend` interface with build-time Tauri and Demo implementations |
| [0015](adr/0015-motion-for-swipe-physics.md) | Motion for swipe physics; commit first, at most 3 cards mounted |
| [0016](adr/0016-per-user-nsis-and-signed-updater-code-signing-deferred.md) | Per-user NSIS + signed updater; code signing deferred |
| [0017](adr/0017-mit-licence-and-cargo-deny-licence-allowlist.md) | MIT licence + cargo-deny licence allowlist (licence superseded by 0026) |
| [0018](adr/0018-conventional-commits-and-release-please.md) | Conventional Commits + release-please |
| [0019](adr/0019-generate-typescript-bindings-with-tauri-specta.md) | TS bindings with tauri-specta pinned RC, ts-rs as fallback |
| [0020](adr/0020-headless-cli-and-bench-crates.md) | Headless CLI and bench crates |
| [0021](adr/0021-unbuffered-source-re-read-for-hash-3.md) | Unbuffered source re-read for hash 3 |
| [0022](adr/0022-rename-through-the-checked-handle.md) | Rename through the checked handle, with no-replace semantics |
| [0023](adr/0023-bare-sidecars-follow-the-nef.md) | Bare `X.xmp` and `X.pp3` follow the NEF |
| [0024](adr/0024-reconcile-event-for-a-file-joining-a-decided-group.md) | A new file joining a decided group makes it undecided (reconcile event) |
| [0025](adr/0025-lone-nef-preview-is-the-largest-valid-embedded-jpeg.md) | A lone NEF's preview is its largest valid embedded JPEG, by pixel count |
| [0026](adr/0026-gpl-3-0-only-licence-and-reserved-name.md) | GPL-3.0-only licence, reserved name and logo, no outside pull requests (supersedes the licence in 0017) |
| [0027](adr/0027-scan-edge-cases-left-out-of-grouping.md) | Never split a shot: ambiguous groups, held-back folders, scan caps, walk placement |
| [0028](adr/0028-capture-time-sources-and-order.md) | Capture time: DateTimeOriginal, then CreateDate, then the file time; camera-local order with filename tie-breaks |

Candidates not yet written: Tauri isolation pattern (8.5), Biome instead of ESLint + Prettier.

## 10. Quality scenarios

Brief. Targets and measurement live in [nfr.md](nfr.md) and [benchmarks.md](benchmarks.md).

| Goal | Scenario | Expected response |
|---|---|---|
| Data safety | A target name already exists in the destination | The whole group gets `_1`; nothing is overwritten; the review shows it |
| Data safety | The card is pulled during a cross-volume move | Source is still intact; an unverified partial file is never renamed into place; resume removes it and rolls forward once the card is back |
| Recoverability | The app is killed after 300 decisions | Reopening the folder restores all 300 decisions and the position |
| Recoverability | The SD card comes back as `F:` instead of `E:` | The same session is offered for resume |
| Responsiveness | Open a folder of 3,000 photos on a UHS-I card | First photo in about a second, filename order; capture order arrives later without re-sorting after the first decision |
| Responsiveness | Hold → for two seconds | One decision only; auto-repeat ignored |
| Accessibility | A user who cannot drag | Every action has a key, and the swipe screen has visible Keep and Reject buttons (WCAG 2.5.7) |
| Privacy | The app runs with the network monitored | Only the updater request to GitHub is seen |

## 11. Risks and technical debt

| Risk or debt | Impact | Mitigation |
|---|---|---|
| A raw `std::fs::rename` slips in (it replaces the target on Windows) | Overwrite, the worst failure | `std::fs::rename` banned by `disallowed-methods`; collision tests on `windows-latest`. |
| Verification re-reads each cross-volume file twice (destination unbuffered, source again; see ADR 0021) | Long applies get longer | The review estimate includes the extra reads; measure in [benchmarks.md](benchmarks.md). |
| Widening `remove_verified` beyond its two cases | Data loss | One function, two cases, property and integration tests, reviewer agent checks the invariant. |
| Performance numbers are estimates | Budgets may not hold on real SD cards | Benchmark on the G14 with a real card in M1 ([benchmarks.md](benchmarks.md)). Test whether the NEF's JpgFromRaw is a faster preview source. |
| tauri-specta v2 is still an RC | Breaking changes, abandonment | Exact pin, CI diff check, `ts-rs` fallback ([ADR 0019](adr/0019-generate-typescript-bindings-with-tauri-specta.md)) |
| `turbojpeg` builds libjpeg-turbo (CMake, NASM) | Slower, more fragile CI | Cache builds; `zune-jpeg` is the pure-Rust fallback without scaled decode |
| HE/HE\* NEFs | 100% zoom shows the embedded JPEG only | Documented limit |
| Colour on the wide-gamut OLED in WebView2 | Previews may look wrong (AdobeRGB, P3) | Test with tagged JPEGs. Previews carry no ICC profile in v1: the author shoots sRGB, so tagged AdobeRGB or P3 JPEGs showing wrong is an accepted known limit (SPEC §9, decided 27 Nov 2026) |
| Volume serial is 32-bit and changes on reformat | Wrong session matched, or session lost after reformat | Reconcile on open flags mismatches; to review in [threat-model.md](threat-model.md) |
| Renamed files not detected | Shown as one missing + one new | Accepted for v1 |
| Dual-slot setups (RAW and JPEG on two cards) | "RAW follows JPEG" does nothing | v2 candidate; warn if detected (to decide) |
| Unsigned installer | SmartScreen friction, fewer installs | README note; SignPath after v1 |
| Updater key loss | Installed users can no longer update | Backup and custody in [releasing.md](releasing.md) (planned) |
| Lightroom catalogs | Moved files show as missing | README warning |
| Windows-only behaviour (junctions, locks, read-only) | Not covered by Linux CI | Adapter integration tests on `windows-latest` |
| Two reducers (Rust and TS) | Drift | Shared golden fixtures run by `cargo test` and Vitest |

## 12. Glossary

| Term | Meaning |
|---|---|
| Source | The folder the user opens. Scanned recursively. |
| Group | The unit the user decides on: a primary, an optional raw and its sidecars, paired by basename in one folder. |
| Primary | The file shown for a group: the JPEG if there is one, otherwise the NEF (via its embedded JPEG). |
| Raw | The NEF of a group, if any. Moves with the group only when "RAW follows JPEG" is on. |
| Lone NEF | A group with a NEF and no JPEG. |
| Sidecar | A file that follows the file it describes. Bare `X.xmp` and `X.pp3` follow the NEF if the group has one, otherwise the primary (ADR 0023). `X.JPG.xmp` and `NKSC_PARAM/X.JPG.nksc` follow the JPEG. `X.NEF.xmp` and `NKSC_PARAM/X.NEF.nksc` follow the NEF, so they and the bare sidecars stay put when "RAW follows JPEG" is off. A collision suffix is applied inside sidecar names too. |
| Session | The stored state of one source: options, groups, decision events, plans and journal. Keyed by volume identity. |
| Volume identity | Volume serial number + path relative to the volume root. Independent of the drive letter. |
| Decision event | One appended record with a `seq`: `Decided {groupId, verdict}`, `Cleared {groupId}` (U), `Undo {targetSeq}` or `Redo {targetSeq}`. The current state is the fold of all events. |
| Undo / redo | Ctrl+Z undoes the most recent `Decided` or `Cleared` not yet undone and jumps to that photo. Ctrl+Shift+Z redoes the most recently undone. A new `Decided` or `Cleared` empties the redo stack. |
| Plan | The list of operations derived from the decisions and session options. Pure output of `plan()`. |
| Operation | One file action in a plan: same-volume move, cross-volume move or copy, with a source and a target. |
| Preflight | Checks run before any operation: writable source, free space, target not inside `_rejected`, path length, locks, links. |
| Journal | Per-operation state rows in the session database, written ahead of each step, used to resume. |
| Apply | Execution of a confirmed plan. |
| Resume (apply) | Rolling an interrupted apply forward from the journal. No rollback in v1. |
| Partial file | `*.culla-partial`, the temporary target of a copy until it is verified. |
| `remove_verified` | The single audited removal function, in `culla-adapters`. Removes only the source of a verified cross-volume move, or Culla's own partial file. |
| Verified | A copy whose destination was fsynced and read back unbuffered, and whose source was hashed a second time, with all three hashes equal (see ADR 0021). |
| `_rejected/` | Folder at the source root that receives rejected groups, mirroring subfolders. Excluded from scans. |
| Destination | Folder chosen per session for kept groups. Excluded from scans when it sits inside the source. |
| Preview | Screen-sized JPEG made by the preview pipeline and served by `culla://`. |
| Backend | The TS interface the UI talks to. `TauriBackend` in the app, `DemoBackend` in the web demo. |
