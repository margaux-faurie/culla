import {
  animate,
  type MotionValue,
  motion,
  type PanInfo,
  useDragControls,
  useMotionValue,
  useTransform,
} from "motion/react";
import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { SessionPhoto } from "../backend/types";
import type { GroupState, Verdict } from "../decisions/events";
import { CheckIcon, CrossIcon } from "../route/icons";
import { dragLean, dragRotation, exitMotion, releaseOutcome, snapBack } from "./drag";

/**
 * The swipe cards (ADR 0015): the one being decided follows a horizontal drag with Motion, the one
 * that just got a decision leaves, and the next one waits underneath. At most 3 are mounted.
 */

interface CardProps {
  readonly photo: SessionPhoto;
  readonly state: GroupState;
  readonly className: string;
  /** Hidden cards (the next one, the one leaving) are decoration for assistive tech. */
  readonly hidden?: boolean;
}

/** The next card, under the current one. Still. */
export function Card({ photo, state, className, hidden = false }: CardProps) {
  return (
    <figure className={className} aria-hidden={hidden ? true : undefined}>
      <CardBody photo={photo} state={state} hidden={hidden} />
    </figure>
  );
}

function CardBody({ photo, state, hidden }: Omit<CardProps, "className">) {
  return (
    <>
      <img
        src={photo.previewUrl}
        alt={hidden === true ? "" : photo.alt}
        draggable={false}
        decoding="async"
      />
      {hidden !== true && (
        <figcaption className="card-caption">
          <Badge state={state} />
          <span className="pill pill-photo">
            {photo.name} · {photo.kind}
          </span>
        </figcaption>
      )}
    </>
  );
}

/** Label and shape as well as colour (NFR-A11Y-08): filled for kept, outline for rejected. */
function Badge({ state }: { state: GroupState }) {
  switch (state) {
    case "kept":
      return (
        <span className="badge badge-kept">
          <CheckIcon />
          Kept
        </span>
      );
    case "rejected":
      return (
        <span className="badge badge-rejected">
          <CrossIcon />
          Rejected
        </span>
      );
    case "undecided":
      return <span className="badge badge-undecided">Undecided</span>;
  }
}

/**
 * The cue toward keep or reject while the card is dragged: a keep outline with a filled "Keep", or a
 * dimmed photo with an outlined "Reject", full where letting go would commit. Decoration: the live
 * region announces the decision itself.
 */
function Lean({
  keep,
  reject,
}: {
  readonly keep: MotionValue<number> | number;
  readonly reject: MotionValue<number> | number;
}) {
  return (
    <>
      <motion.span className="card-lean card-lean-keep" style={{ opacity: keep }} aria-hidden>
        <span className="badge badge-kept">
          <CheckIcon />
          Keep
        </span>
      </motion.span>
      <motion.span className="card-lean card-lean-reject" style={{ opacity: reject }} aria-hidden>
        <span className="badge badge-rejected">
          <CrossIcon />
          Reject
        </span>
      </motion.span>
    </>
  );
}

/** The current card's place, for the exit to start from it. */
export interface CardOffset {
  readonly photoId: string;
  readonly x: () => number;
  readonly width: () => number;
}

export interface SwipeCardProps {
  readonly photo: SessionPhoto;
  readonly state: GroupState;
  readonly className: string;
  /** False while zoomed (a drag pans the full image instead, US-39) or while a dialog is open. */
  readonly draggable: boolean;
  readonly reducedMotion: boolean;
  /** Where the card is now, read by the screen when a decision makes it leave. */
  readonly offsetRef: RefObject<CardOffset | null>;
  /**
   * A drag that commits. Answers whether the decision was taken: a decided photo refuses it (ADR
   * 0006) and the card goes back.
   */
  readonly onSwipe: (photoId: string, verdict: Verdict) => boolean;
}

/** The current card: dragged left to reject, right to keep (US-25). */
export function SwipeCard(props: SwipeCardProps) {
  const { photo, reducedMotion, offsetRef } = props;
  const ref = useRef<HTMLElement>(null);
  const x = useMotionValue(0);
  const width = useRef(0);
  const dragging = useRef(false);
  const controls = useDragControls();
  const rotate = useTransform(x, (v) => dragRotation(v, width.current, reducedMotion));
  const keep = useTransform(x, (v) => Math.max(0, dragLean(v, width.current)));
  const reject = useTransform(x, (v) => Math.max(0, -dragLean(v, width.current)));

  // offsetWidth ignores the tilt, so the card measures the same mid-drag.
  const measure = () => {
    width.current = ref.current?.offsetWidth ?? 0;
  };
  useLayoutEffect(() => {
    width.current = ref.current?.offsetWidth ?? 0;
    const own: CardOffset = { photoId: photo.id, x: () => x.get(), width: () => width.current };
    offsetRef.current = own;
    return () => {
      if (offsetRef.current === own) offsetRef.current = null;
    };
  }, [photo.id, x, offsetRef]);

  const goBack = () => {
    animate(x, 0, snapBack(reducedMotion));
  };

  // Leaving the window mid-drag (Alt+Tab) may never send the pointer up: the drag stops there and
  // the card goes back, without a decision.
  const goBackRef = useRef(goBack);
  goBackRef.current = goBack;
  useEffect(() => {
    const onBlur = () => {
      if (!dragging.current) return;
      dragging.current = false;
      controls.cancel();
      goBackRef.current();
    };
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, [controls]);

  // A card that goes mid-drag (Shift+→, N, a key decision, Ctrl+Z, the review) takes its drag with
  // it: the release must not decide whichever photo is on screen by then. A layout cleanup, so it
  // runs before anything the release could schedule.
  useLayoutEffect(
    () => () => {
      dragging.current = false;
      controls.cancel();
    },
    [controls],
  );

  // Zoom, the key list or the start over dialog opening mid-drag stops the drag too.
  useEffect(() => {
    if (!props.draggable && dragging.current) {
      dragging.current = false;
      controls.cancel();
      goBackRef.current();
    }
  }, [props.draggable, controls]);

  const onDragEnd = (event: PointerEvent | MouseEvent | TouchEvent, info: PanInfo) => {
    if (!dragging.current) return;
    dragging.current = false;
    const verdict = releaseOutcome({
      offsetX: info.offset.x,
      velocityX: info.velocity.x,
      cardWidth: width.current,
      cancelled: event.type === "pointercancel",
    });
    if (verdict === null || !props.onSwipe(photo.id, verdict)) {
      goBack();
    }
  };

  return (
    <motion.figure
      ref={ref}
      className={props.className}
      style={{ x, rotate }}
      drag={props.draggable ? "x" : false}
      dragControls={controls}
      dragMomentum={false}
      onDragStart={() => {
        measure();
        dragging.current = true;
      }}
      onDragEnd={onDragEnd}
    >
      <CardBody photo={photo} state={props.state} />
      <Lean keep={keep} reject={reject} />
    </motion.figure>
  );
}

export interface ExitCardProps {
  readonly photo: SessionPhoto;
  readonly verdict: Verdict;
  /** Where the card was let go: 0 for a key or a button. */
  readonly fromX: number;
  readonly cardWidth: number;
  readonly reducedMotion: boolean;
  readonly onDone: () => void;
}

/**
 * The card that just got a decision, mounted for its exit only. The decision is already in the
 * reducer: nothing waits for this (ADR 0015).
 */
export function ExitCard(props: ExitCardProps) {
  // Planned once, so a later render (the next decision's state) never restarts the exit.
  const [plan] = useState(() => ({
    ...exitMotion(
      props.verdict,
      props.fromX,
      props.cardWidth,
      window.innerWidth,
      props.reducedMotion,
    ),
    lean: Math.abs(dragLean(props.fromX, props.cardWidth)),
  }));
  const { from, to, duration, ease, lean } = plan;
  return (
    <motion.figure
      className="card card-exit"
      aria-hidden
      initial={from}
      animate={to}
      transition={{ duration, ease }}
      onAnimationComplete={props.onDone}
    >
      <CardBody photo={props.photo} state={props.verdict === "keep" ? "kept" : "rejected"} hidden />
      <Lean
        keep={props.verdict === "keep" ? lean : 0}
        reject={props.verdict === "reject" ? lean : 0}
      />
    </motion.figure>
  );
}
