import { describe, expect, it } from "vitest";
import {
  commitDistance,
  dragLean,
  dragOutcome,
  dragRotation,
  exitMotion,
  MAX_ROTATION_DEG,
  REDUCED_EXIT_S,
  releaseOutcome,
  snapBack,
} from "./drag";

describe("drag commit rule (US-25)", () => {
  it("commits past the offset threshold, right to keep and left to reject", () => {
    expect(dragOutcome(300, 0, 1000)).toBe("keep");
    expect(dragOutcome(-300, 0, 1000)).toBe("reject");
  });

  it("uses at least 120 px on a narrow card", () => {
    expect(commitDistance(300)).toBe(120);
    expect(commitDistance(1000)).toBe(250);
    expect(dragOutcome(110, 0, 300)).toBeNull();
    expect(dragOutcome(120, 0, 300)).toBe("keep");
  });

  it("commits on a flick in the drag's direction", () => {
    expect(dragOutcome(40, 900, 1000)).toBe("keep");
    expect(dragOutcome(-40, -900, 1000)).toBe("reject");
  });

  it("springs back below both thresholds, on a flick against the drag, or on a tiny flick", () => {
    expect(dragOutcome(100, 100, 1000)).toBeNull();
    expect(dragOutcome(100, -900, 1000)).toBeNull();
    expect(dragOutcome(10, 2000, 1000)).toBeNull();
    expect(dragOutcome(0, 2000, 1000)).toBeNull();
  });
});

describe("release", () => {
  const far = { offsetX: 400, velocityX: 0, cardWidth: 800, cancelled: false };

  it("decides as the commit rule says", () => {
    expect(releaseOutcome(far)).toBe("keep");
    expect(releaseOutcome({ ...far, offsetX: -400 })).toBe("reject");
    expect(releaseOutcome({ ...far, offsetX: 50 })).toBeNull();
  });

  it("never decides when the browser cancelled the pointer, however far the card went", () => {
    expect(releaseOutcome({ ...far, cancelled: true })).toBeNull();
    expect(releaseOutcome({ ...far, velocityX: 3000, cancelled: true })).toBeNull();
  });

  it("never decides on a card it could not measure", () => {
    expect(releaseOutcome({ ...far, cardWidth: 0 })).toBeNull();
    expect(releaseOutcome({ ...far, cardWidth: Number.NaN })).toBeNull();
  });
});

describe("lean and tilt while dragging", () => {
  it("leans from 0 at rest to full at the commit distance, and no further", () => {
    expect(dragLean(0, 800)).toBe(0);
    expect(dragLean(100, 800)).toBe(0.5);
    expect(dragLean(-200, 800)).toBe(-1);
    expect(dragLean(900, 800)).toBe(1);
  });

  it("tilts toward the drag, up to the maximum at a full card width", () => {
    expect(dragRotation(400, 800, false)).toBe(MAX_ROTATION_DEG / 2);
    expect(dragRotation(-1600, 800, false)).toBe(-MAX_ROTATION_DEG);
  });

  it("does not tilt with reduced motion, or before the card is measured", () => {
    expect(dragRotation(400, 800, true)).toBe(0);
    expect(dragRotation(400, 0, false)).toBe(0);
  });
});

describe("exit and return", () => {
  it("leaves off the side of its verdict, from where it was let go", () => {
    const keep = exitMotion("keep", 200, 800, 1280, false);
    expect(keep.from).toEqual({ x: 200, rotate: 3, opacity: 1 });
    expect(keep.to.x).toBeGreaterThan(1280 * 0.6);
    expect(keep.to.rotate).toBe(MAX_ROTATION_DEG);
    expect(keep.to.opacity).toBe(0);
    const reject = exitMotion("reject", 0, 800, 1280, false);
    expect(reject.from).toEqual({ x: 0, rotate: 0, opacity: 1 });
    expect(reject.to.x).toBe(-1280 * 0.6);
    expect(reject.to.rotate).toBe(-MAX_ROTATION_DEG);
  });

  it("with reduced motion fades where it is, in at most 150 ms, without a tilt", () => {
    const exit = exitMotion("keep", 180, 800, 1280, true);
    expect(exit.from).toEqual({ x: 180, rotate: 0, opacity: 1 });
    expect(exit.to).toEqual({ x: 180, rotate: 0, opacity: 0 });
    expect(exit.duration).toBe(REDUCED_EXIT_S);
    expect(exit.duration).toBeLessThan(0.15 + 1e-9);
  });

  it("springs back, or returns at once with reduced motion", () => {
    expect(snapBack(false)).toEqual({ type: "spring", stiffness: 500, damping: 38 });
    expect(snapBack(true)).toEqual({ duration: 0 });
  });
});
