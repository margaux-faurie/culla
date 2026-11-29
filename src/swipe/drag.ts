/**
 * The swipe gesture's rules (SPEC §4.1, US-25), pure so they are tested without Motion: when a
 * horizontal drag commits, how far the card leans while it is dragged, and how it leaves or comes
 * back. The swipe card feeds them Motion's `info.offset.x` and `info.velocity.x` from `onDragEnd`
 * (ADR 0015); keys and buttons use the same exit.
 *
 * Values proposed by the agent and awaiting Margaux (SPEC §10): a commit past a quarter of the card
 * width, at least 120 px, or on a flick of 800 px/s in the drag's direction after at least 24 px; a
 * lean of up to 12° at a full card width; a 300 ms exit, or a 120 ms fade in place with reduced
 * motion (NFR-A11Y-05: at most 150 ms), and an instant return instead of the spring.
 */
import type { Verdict } from "../decisions/events";

export const OFFSET_FRACTION = 0.25;
export const MIN_OFFSET_PX = 120;
export const VELOCITY_PX_PER_S = 800;
export const MIN_FLICK_PX = 24;
/** The card's tilt at a full card width of drag, and at the end of its exit. */
export const MAX_ROTATION_DEG = 12;
export const EXIT_S = 0.3;
export const REDUCED_EXIT_S = 0.12;

/** How far the card must travel to commit on distance alone. */
export function commitDistance(cardWidth: number): number {
  return Math.max(MIN_OFFSET_PX, cardWidth * OFFSET_FRACTION);
}

export function dragOutcome(offsetX: number, velocityX: number, cardWidth: number): Verdict | null {
  const verdict: Verdict = offsetX > 0 ? "keep" : "reject";
  if (Math.abs(offsetX) >= commitDistance(cardWidth)) {
    return verdict;
  }
  const sameWay = Math.sign(velocityX) === Math.sign(offsetX);
  const flick = sameWay && Math.abs(velocityX) >= VELOCITY_PX_PER_S;
  return flick && Math.abs(offsetX) >= MIN_FLICK_PX ? verdict : null;
}

/** How a drag ended, as `onDragEnd` reports it. */
export interface DragRelease {
  readonly offsetX: number;
  readonly velocityX: number;
  readonly cardWidth: number;
  /** The browser took the pointer (`pointercancel`: a scroll, a system gesture): never a decision. */
  readonly cancelled: boolean;
}

/** The decision a release asks for, or null when the card goes back. */
export function releaseOutcome(release: DragRelease): Verdict | null {
  if (release.cancelled || !(release.cardWidth > 0)) {
    return null;
  }
  return dragOutcome(release.offsetX, release.velocityX, release.cardWidth);
}

const clamp = (value: number) => Math.min(1, Math.max(-1, value));

/**
 * Toward keep (positive) or reject (negative), from 0 at rest to 1 at the commit distance: the
 * strength of the keep or reject cue, full exactly where letting go would commit.
 */
export function dragLean(x: number, cardWidth: number): number {
  return clamp(x / commitDistance(cardWidth));
}

/** The card's tilt in degrees; none with reduced motion. */
export function dragRotation(x: number, cardWidth: number, reducedMotion: boolean): number {
  if (reducedMotion || !(cardWidth > 0)) {
    return 0;
  }
  return clamp(x / cardWidth) * MAX_ROTATION_DEG;
}

/** A card's position and look at one end of its exit (Motion's `initial` and `animate`). */
// A type, not an interface, so it fits Motion's targets (an interface has no index signature).
export type CardPose = {
  readonly x: number;
  readonly rotate: number;
  readonly opacity: number;
};

export interface ExitMotion {
  readonly from: CardPose;
  readonly to: CardPose;
  readonly duration: number;
  readonly ease: "easeIn" | "linear";
}

/**
 * The exit of a decided card from where it was let go (0 for a key or a button): off the side of its
 * verdict with a tilt, or with reduced motion a short fade where it is, with no tilt.
 */
export function exitMotion(
  verdict: Verdict,
  fromX: number,
  cardWidth: number,
  viewWidth: number,
  reducedMotion: boolean,
): ExitMotion {
  const from: CardPose = {
    x: fromX,
    rotate: dragRotation(fromX, cardWidth, reducedMotion),
    opacity: 1,
  };
  if (reducedMotion) {
    return { from, to: { ...from, opacity: 0 }, duration: REDUCED_EXIT_S, ease: "linear" };
  }
  const side = verdict === "keep" ? 1 : -1;
  const to: CardPose = {
    x: side * (Math.abs(fromX) + viewWidth * 0.6),
    rotate: side * MAX_ROTATION_DEG,
    opacity: 0,
  };
  return { from, to, duration: EXIT_S, ease: "easeIn" };
}

/** How a card that was not committed goes back to rest: a spring, or at once with reduced motion. */
export type SnapBack =
  | { readonly type: "spring"; readonly stiffness: number; readonly damping: number }
  | { readonly duration: 0 };

export function snapBack(reducedMotion: boolean): SnapBack {
  return reducedMotion ? { duration: 0 } : { type: "spring", stiffness: 500, damping: 38 };
}
