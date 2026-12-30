import { useReducedMotion } from "motion/react";
import { type Dispatch, useEffect, useMemo, useRef, useState } from "react";
import { SWIPE_NOTE } from "#edition";
import { useBackend } from "../backend/context";
import type { SessionInfo, SessionPhoto } from "../backend/types";
import type { GroupState, Verdict } from "../decisions/events";
import { CheckIcon, CrossIcon } from "../route/icons";
import { stayVerb } from "../route/staying";
import { ExifOverlay } from "./ExifOverlay";
import { HelpDialog } from "./HelpDialog";
import { type Command, commandFor } from "./keys";
import { alreadyDecidedToast, decidedNote } from "./route-text";
import { StartOverDialog } from "./StartOverDialog";
import { Card, type CardOffset, ExitCard, SwipeCard } from "./SwipeCard";
import {
  counts,
  currentPhoto,
  type Feedback,
  type SwipeAction,
  type SwipeState,
  stateAt,
} from "./session";
import { type Zoom, ZoomLayer } from "./ZoomLayer";
import { cssSize, type PanDirection, type Point, pan, panBy, zoomOffset } from "./zoom";

export interface SwipeScreenProps {
  readonly session: SessionInfo;
  readonly state: SwipeState;
  readonly dispatch: Dispatch<SwipeAction>;
  readonly onReview: () => void;
  /** Asks to go back to the start screen, where the folder resumes; it waits for the last save. */
  readonly onLeave: () => void;
  /** Shown when autosave failed; the decision stays in the reducer either way. */
  readonly saveError: boolean;
  /**
   * "Start over" on a resumed session (US-37, proposed in SPEC §10): asks first, then puts the
   * decisions aside. Absent on a new session.
   */
  readonly onStartOver?: (() => Promise<void>) | undefined;
}

/** How long a toast stays. */
const TOAST_MS = 4000;

/**
 * Swipe screen (SPEC §4.2, US-22 to US-32, US-42) on the Night theme. Every decision is committed to
 * the reducer at once; the exit animation catches up and never blocks input, and at most 3 cards
 * are mounted: the one leaving, the current one and the next one underneath (ADR 0015).
 *
 * A drag on the card (`SwipeCard`, Motion), the arrows and the Keep and Reject buttons all go
 * through `decide`, and the leaving card starts its exit from wherever the current card is.
 */
export function SwipeScreen(props: SwipeScreenProps) {
  const { session, state, dispatch, onReview } = props;
  const backend = useBackend();
  const rootRef = useRef<HTMLElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  // Where the pointer is, for zoom at the cursor (client coordinates), or null off the stage.
  const pointerRef = useRef<Point | null>(null);
  const [zoom, setZoomState] = useState<Zoom | null>(null);
  const zoomRef = useRef<Zoom | null>(null);
  const setZoom = (next: Zoom | null) => {
    zoomRef.current = next;
    setZoomState(next);
  };
  // Zoom and the photo details say when they change, in their own live region.
  const [viewStatus, setViewStatus] = useState("");
  // The EXIF overlay (US-40): open until I or Esc, from photo to photo (proposed).
  const [exifOpen, setExifOpen] = useState(false);
  const [zoomNote, setZoomNote] = useState<string | null>(null);
  const [helpOpen, setHelpOpen] = useState(false);
  const [startOverOpen, setStartOverOpen] = useState(false);
  const byId = useMemo(() => new Map(session.photos.map((p) => [p.id, p])), [session.photos]);
  const photo = byId.get(currentPhoto(state) ?? "");
  const next = byId.get(state.photos[state.index + 1] ?? "");
  const decision: GroupState = photo === undefined ? "undecided" : stateAt(state, state.index);
  const tally = counts(state);
  const reducedMotion = useReducedMotion() === true;
  // The current card's place, and where the card that just got a decision was at that moment.
  const cardOffset = useRef<CardOffset | null>(null);
  const exitFrom = useRef<ExitFrom | null>(null);
  // The photo on screen as of the last render: a drag's release may come from a card that is gone.
  const shownRef = useRef<string | undefined>(undefined);
  shownRef.current = photo?.id;

  /**
   * Keep or reject the current photo, by key, button or drag. On a decided photo the reducer
   * refuses it (ADR 0006): it shakes and explains, and zoom stays. Answers whether it was taken.
   * `photoId` (a drag) names the photo the gesture was made on; the reducer ignores it otherwise.
   */
  const decide = (verdict: Verdict, photoId?: string): boolean => {
    const taken = photo !== undefined && decision === "undecided";
    if (taken) {
      // From the buttons while zoomed: decide, leave zoom and show the next photo (proposed).
      endZoom();
      const offset = cardOffset.current?.photoId === photo.id ? cardOffset.current : null;
      exitFrom.current = {
        photoId: photo.id,
        x: offset?.x() ?? 0,
        width: offset?.width() ?? 0,
      };
    }
    dispatch(
      photoId === undefined
        ? { type: "decide", verdict, now: Date.now() }
        : { type: "decide", verdict, now: Date.now(), photoId },
    );
    return taken;
  };

  /** Zoom to 100 % on the current photo (US-39): the preview stays until the full image is in. */
  const startZoom = (held: boolean) => {
    const stage = stageRef.current;
    const img = stage?.querySelector<HTMLImageElement>(".card-current img");
    if (photo === undefined || zoomRef.current !== null || stage == null || img == null) {
      return;
    }
    const box = stage.getBoundingClientRect();
    const fit = img.getBoundingClientRect();
    const pointer = pointerRef.current;
    const loading: Zoom = {
      phase: "loading",
      photoId: photo.id,
      held,
      view: { w: stage.clientWidth, h: stage.clientHeight },
      fitted: { x: fit.left - box.left, y: fit.top - box.top, w: fit.width, h: fit.height },
      pointer: pointer === null ? null : { x: pointer.x - box.left, y: pointer.y - box.top },
    };
    setZoom(loading);
    setZoomNote(null);
    backend.fullImage(photo.id).then(
      (image) => {
        const now = zoomRef.current;
        if (now?.phase !== "loading" || now.photoId !== loading.photoId) return;
        const size = cssSize({ w: image.width, h: image.height }, window.devicePixelRatio);
        const offset = zoomOffset(now.view, size, now.fitted, now.pointer);
        setZoom({
          phase: "shown",
          photoId: now.photoId,
          held: now.held,
          view: now.view,
          image,
          size,
          offset,
        });
        setViewStatus("Zoomed to 100 %");
      },
      () => {
        const now = zoomRef.current;
        if (now?.phase !== "loading" || now.photoId !== loading.photoId) return;
        setZoom(null);
        setZoomNote("Could not read the full image. The preview stays.");
      },
    );
  };

  /** Back to the fitted preview; the full image is released with the layer (proposed, US-39). */
  const endZoom = () => {
    if (zoomRef.current === null) return;
    const wasShown = zoomRef.current.phase === "shown";
    setZoom(null);
    if (wasShown) setViewStatus("Back to the whole photo");
  };

  const panZoom = (move: (z: Extract<Zoom, { phase: "shown" }>) => Point) => {
    const z = zoomRef.current;
    if (z?.phase === "shown") setZoom({ ...z, offset: move(z) });
  };
  const panTo = (direction: PanDirection) =>
    panZoom((z) => pan(z.view, z.size, z.offset, direction));

  const toggleExif = () => {
    setViewStatus(exifOpen ? "Photo details hidden" : "Photo details shown");
    setExifOpen(!exifOpen);
  };

  const run = (command: Command) => {
    const now = Date.now();
    switch (command) {
      case "keep":
      case "reject":
        decide(command);
        return;
      case "clear":
      case "undo":
      case "redo":
        dispatch({ type: command, now });
        return;
      case "next":
      case "prev":
        // Browsing ends zoom, even at the first or last photo (proposed, US-39).
        endZoom();
        dispatch({ type: command });
        return;
      case "nextUndecided":
        dispatch({ type: command });
        return;
      case "filter":
        dispatch({ type: "cycleFilter" });
        return;
      case "help":
        // Space up would land in the key list, so a zoom held by Space ends here.
        if (zoomRef.current?.held === true) endZoom();
        setHelpOpen(true);
        return;
      case "review":
        onReview();
        return;
      case "escape":
        // Zoom first, then the photo details, then the toast.
        if (zoomRef.current !== null) {
          endZoom();
          return;
        }
        if (exifOpen) {
          toggleExif();
          return;
        }
        dispatch({ type: "dismissFeedback" });
        return;
      case "exif":
        toggleExif();
        return;
      case "zoom":
        if (zoomRef.current === null) startZoom(false);
        else endZoom();
        return;
      case "zoomHold":
        startZoom(true);
        return;
      case "panLeft":
        panTo("left");
        return;
      case "panRight":
        panTo("right");
        return;
      case "panUp":
        panTo("up");
        return;
      case "panDown":
        panTo("down");
        return;
    }
  };

  // Shortcuts listen on the swipe view only, so single keys act only while it has focus (2.1.4).
  const runRef = useRef(run);
  runRef.current = run;
  useEffect(() => {
    const root = rootRef.current;
    if (root === null) {
      return;
    }
    root.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      // A held Enter on a focused Keep, Reject or Undo button would press it again and again.
      const enter = event.code === "Enter" || event.code === "NumpadEnter";
      if (
        event.repeat &&
        enter &&
        event.target instanceof HTMLButtonElement &&
        root.contains(event.target)
      ) {
        event.preventDefault();
        return;
      }
      // Space on a focused button presses that button and does not zoom (proposed, US-39); on the
      // swipe view itself it never scrolls the page, held or not.
      const space = event.code === "Space";
      if (space && event.target !== root) {
        return;
      }
      // With Alt, Ctrl or the Windows key, Space belongs to the system or the browser.
      if (space && !event.altKey && !event.ctrlKey && !event.metaKey) {
        event.preventDefault();
      }
      const command = commandFor(event, zoomRef.current !== null);
      if (command === null) {
        return;
      }
      // Enter on a focused button presses that button, not the review shortcut.
      if (command === "review" && event.target !== root) {
        return;
      }
      event.preventDefault();
      runRef.current(command);
    };
    // A zoom held by Space ends when Space is let go wherever focus is, or when the window loses
    // focus meanwhile.
    const endHeld = () => {
      if (zoomRef.current?.held === true) endZoomRef.current();
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.code === "Space") endHeld();
    };
    // The view's size and the fitted photo change with the window: zoom ends rather than show a
    // stale geometry.
    const onResize = () => endZoomRef.current();
    root.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", endHeld);
    window.addEventListener("resize", onResize);
    return () => {
      root.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", endHeld);
      window.removeEventListener("resize", onResize);
    };
  }, []);

  // Zoom belongs to one photo: a decision, browsing or the review ends it.
  const endZoomRef = useRef(endZoom);
  endZoomRef.current = endZoom;
  const shownId = photo?.id;
  // The note on a full image that could not be read belongs to its photo too.
  useEffect(() => {
    if (zoomRef.current !== null && zoomRef.current.photoId !== shownId) {
      endZoomRef.current();
    }
    setZoomNote(null);
  }, [shownId]);

  // The note on a full image that could not be read hides itself like a toast, its time counted
  // from when it shows.
  useEffect(() => {
    if (zoomNote === null) return;
    const timer = window.setTimeout(() => setZoomNote(null), TOAST_MS);
    return () => window.clearTimeout(timer);
  }, [zoomNote]);

  // A focused button can unmount with the state (Undo once the photo is undecided, Jump to
  // undecided once the end card goes, Keep or Reject once the end card comes). Focus would fall to
  // the body, where the shortcuts do not listen, so it goes back to the swipe view. Runs after
  // every render.
  useEffect(() => {
    const root = rootRef.current;
    if (helpOpen || startOverOpen || root === null) {
      return;
    }
    if (!root.contains(document.activeElement)) {
      root.focus();
    }
  });

  // The toast hides itself after a while; a newer one restarts the clock.
  const { feedback, nonce } = state;
  useEffect(() => {
    if (feedback === null) {
      return;
    }
    const timer = window.setTimeout(() => dispatch({ type: "dismissFeedback" }), TOAST_MS);
    return () => window.clearTimeout(timer);
  }, [feedback, dispatch]);

  const [exit, clearExit] = useExit(state, byId, exitFrom);
  const folderPath = photo === undefined ? session.source.folder.path : photo.route.folder;
  const position = Math.min(state.index + 1, tally.total);
  const progress = tally.total === 0 ? 0 : ((tally.kept + tally.rejected) / tally.total) * 100;

  return (
    <>
      <main
        ref={rootRef}
        className="swipe"
        data-theme="night"
        tabIndex={-1}
        aria-label="Sort photos"
      >
        <div className="progress" aria-hidden="true">
          <div className="progress-fill" style={{ width: `${progress}%` }} />
        </div>
        <header className="swipe-header">
          <div className="swipe-where">
            <h1 className="brand">Culla</h1>
            <span className="muted">{folderPath}</span>
            <span className="visually-hidden">. </span>
            <span className="pill pill-quiet">{SWIPE_NOTE}</span>
            {/* A decision that could not be saved lives only here: no leaving until it is. */}
            <button
              type="button"
              className="button button-quiet button-small"
              disabled={props.saveError}
              onClick={props.onLeave}
            >
              Change folder
            </button>
            {props.onStartOver !== undefined && (
              <button
                type="button"
                className="button button-quiet button-small"
                onClick={() => setStartOverOpen(true)}
              >
                Start over
              </button>
            )}
          </div>
          <div className="swipe-tally">
            <span className="strong">
              {position} / {tally.total}
            </span>
            <span className="tally-item">
              <span className="dot dot-keep" aria-hidden="true" />
              {tally.kept} kept
            </span>
            <span className="tally-item">
              <span className="dot dot-reject" aria-hidden="true" />
              {tally.rejected} rejected
            </span>
            <span className="muted">{tally.undecided} undecided</span>
            <button
              type="button"
              className="button button-quiet button-small"
              aria-keyshortcuts="F"
              onClick={() => run("filter")}
            >
              Showing {state.filter === "all" ? "all" : state.filter}
            </button>
            <button
              type="button"
              className={
                tally.kept + tally.rejected === 0
                  ? "button button-quiet button-small"
                  : "button button-primary button-small"
              }
              aria-keyshortcuts="Enter"
              onClick={onReview}
            >
              Review
            </button>
          </div>
        </header>

        {props.saveError && (
          <p className="save-error" role="alert">
            Could not save the last decision. It is kept on screen; keep sorting and it is saved
            again with the next one.
          </p>
        )}
        <div className="toast-slot">
          {feedback !== null && (
            <p className="toast" key={nonce}>
              {toastText(feedback, byId)}
            </p>
          )}
          {feedback === null && state.log.length === 0 && (
            <p className="first-hint">
              Drag the photo right to keep, left to reject
              <span className="first-hint-keys">, or use the arrow keys</span>.
            </p>
          )}
        </div>

        <div
          ref={stageRef}
          className="stage"
          onPointerMove={(event) => {
            pointerRef.current = { x: event.clientX, y: event.clientY };
          }}
          onPointerLeave={() => {
            pointerRef.current = null;
          }}
        >
          {photo === undefined ? (
            <EndCard
              undecided={tally.undecided}
              kept={tally.kept}
              rejected={tally.rejected}
              onJump={() => run("nextUndecided")}
              onReview={onReview}
            />
          ) : (
            <>
              {next !== undefined && (
                <Card photo={next} state="undecided" className="card card-next" hidden />
              )}
              <SwipeCard
                key={photo.id}
                photo={photo}
                state={decision}
                className={cardClass(decision, feedback, photo.id, nonce)}
                draggable={zoom === null && !helpOpen && !startOverOpen}
                reducedMotion={reducedMotion}
                offsetRef={cardOffset}
                onSwipe={(photoId, verdict) =>
                  photoId === shownRef.current && decide(verdict, photoId)
                }
              />
            </>
          )}
          {exit !== null && (
            <ExitCard
              key={`exit-${exit.nonce}`}
              photo={exit.photo}
              verdict={exit.verdict}
              fromX={exit.from.x}
              cardWidth={exit.from.width}
              reducedMotion={reducedMotion}
              onDone={() => clearExit(exit.nonce)}
            />
          )}
          {/* Its own slot over the photo, so a toast never hides it. Mounted empty, so the alert
              is announced when it fills. */}
          <div className="zoom-note-slot" role="alert">
            {zoomNote !== null && <p className="toast">{zoomNote}</p>}
          </div>
          {zoom !== null && photo !== undefined && zoom.photoId === photo.id && (
            <ZoomLayer
              zoom={zoom}
              photo={photo}
              onDrag={(dx, dy) => panZoom((z) => panBy(z.view, z.size, z.offset, dx, dy))}
            />
          )}
          {exifOpen && photo !== undefined && <ExifOverlay key={photo.id} photo={photo} />}
        </div>

        {photo !== undefined && <Actions photo={photo} decision={decision} onCommand={run} />}

        <p className="hints">
          <span>
            <kbd>U</kbd> undo
          </span>
          <span>
            <kbd>?</kbd> all keys
          </span>
        </p>

        {/* A repeated refusal has the same words; the alternating no-break space makes it a
            change, so it is announced again (NFR-A11Y-09). The nonce moves with every refusal. */}
        <output className="visually-hidden">
          {state.announcement}
          {state.nonce % 2 === 1 ? "\u00a0" : ""}
        </output>
        <output className="visually-hidden">{viewStatus}</output>
      </main>
      <HelpDialog open={helpOpen} onClose={() => setHelpOpen(false)} />
      {props.onStartOver !== undefined && (
        <StartOverDialog
          open={startOverOpen}
          decided={tally.kept + tally.rejected}
          onCancel={() => setStartOverOpen(false)}
          onConfirm={props.onStartOver}
        />
      )}
    </>
  );
}

function cardClass(
  decision: GroupState,
  feedback: Feedback | null,
  photoId: string,
  nonce: number,
): string {
  const classes = ["card", "card-current", `card-${decision}`];
  if (feedback?.kind === "already-decided" && feedback.photoId === photoId) {
    classes.push(nonce % 2 === 0 ? "card-shake-a" : "card-shake-b");
  }
  return classes.join(" ");
}

/** Where a decided card was when it left, so its exit starts there. */
interface ExitFrom {
  readonly photoId: string;
  readonly x: number;
  readonly width: number;
}

interface Exit {
  readonly photo: SessionPhoto;
  readonly verdict: Verdict;
  readonly nonce: number;
  readonly from: ExitFrom;
}

/**
 * The card that just got a decision, mounted until its exit animation ends (one at a time: a newer
 * decision replaces it, so at most 3 cards are mounted).
 */
function useExit(
  state: SwipeState,
  byId: ReadonlyMap<string, SessionPhoto>,
  exitFrom: { readonly current: ExitFrom | null },
) {
  const [exit, setExit] = useState<Exit | null>(null);
  const { exit: leaving, nonce } = state;
  useEffect(() => {
    const photo = leaving === null ? undefined : byId.get(leaving.photoId);
    if (leaving === null || photo === undefined) {
      setExit(null);
      return;
    }
    const recorded = exitFrom.current;
    const from =
      recorded?.photoId === leaving.photoId ? recorded : { photoId: photo.id, x: 0, width: 0 };
    setExit({ photo, verdict: leaving.verdict, nonce, from });
  }, [leaving, nonce, byId, exitFrom]);
  const clear = (done: number) => setExit((now) => (now?.nonce === done ? null : now));
  return [exit, clear] as const;
}

interface ActionsProps {
  readonly photo: SessionPhoto;
  readonly decision: GroupState;
  readonly onCommand: (command: Command) => void;
}

/**
 * Visible Keep and Reject buttons (US-42, WCAG 2.5.7). Where photos go is on the review screen
 * (decided by Margaux 30 Dec 2026). On a decided photo the buttons stay clickable but only explain
 * (ADR 0006), and a line says where the photo will go.
 */
function Actions({ photo, decision, onCommand }: ActionsProps) {
  const decided = decision !== "undecided";
  const { staying } = photo.route;
  return (
    <div className={decided ? "actions actions-decided" : "actions"}>
      <div className="action-row">
        <div className="action">
          <button
            type="button"
            className="button button-reject"
            aria-label="Reject"
            aria-keyshortcuts="ArrowLeft"
            onClick={() => onCommand("reject")}
          >
            <CrossIcon />
            Reject
            <kbd>←</kbd>
          </button>
        </div>
        <div className="action">
          <button
            type="button"
            className="button button-keep"
            aria-label="Keep"
            aria-keyshortcuts="ArrowRight"
            onClick={() => onCommand("keep")}
          >
            <CheckIcon />
            Keep
            <kbd>→</kbd>
          </button>
        </div>
        {decided && (
          <button
            type="button"
            className="button button-undo"
            aria-keyshortcuts="U"
            onClick={() => onCommand("clear")}
          >
            Undo
            <kbd>U</kbd>
          </button>
        )}
      </div>
      {decided && (
        <p className="action-note">
          {decidedNote(photo.route, decision === "kept" ? "kept" : "rejected")} Arrows never change
          a decision. Undo first, then decide again.
        </p>
      )}
      {staying !== null && (
        <p className="action-note">
          RAW and edit files do not follow: {staying.name} {staying.extensions} {stayVerb(staying)}{" "}
          in {photo.route.folder}.
        </p>
      )}
    </div>
  );
}

function EndCard(props: {
  readonly undecided: number;
  readonly kept: number;
  readonly rejected: number;
  readonly onJump: () => void;
  readonly onReview: () => void;
}) {
  return (
    <section className="end-card" aria-labelledby="end-title">
      <h2 id="end-title" className="panel-title">
        End of the list
      </h2>
      <p className="muted">
        {props.kept} kept, {props.rejected} rejected, {props.undecided} undecided.
      </p>
      <p className="muted">No files have moved yet.</p>
      <div className="action-row">
        {props.undecided > 0 && (
          <button type="button" className="button button-quiet" onClick={props.onJump}>
            Jump to undecided ({props.undecided})
          </button>
        )}
        <button type="button" className="button button-primary" onClick={props.onReview}>
          Review
        </button>
      </div>
    </section>
  );
}

function toastText(feedback: Feedback, byId: ReadonlyMap<string, SessionPhoto>): string {
  switch (feedback.kind) {
    case "already-decided": {
      const photo = byId.get(feedback.photoId);
      if (photo === undefined || feedback.state === "undecided") {
        return "Press U to undo.";
      }
      return alreadyDecidedToast(photo.route, feedback.state);
    }
    case "already-undecided":
      return "This photo has no decision to undo.";
    case "nothing-to-undo":
      return "Nothing to undo.";
    case "nothing-to-redo":
      return "Nothing to redo.";
    case "no-undecided":
      return "No undecided photos left.";
    case "resumed":
      return `Picked up where you left off: ${feedback.decided} of ${feedback.total} photos decided.`;
  }
}
