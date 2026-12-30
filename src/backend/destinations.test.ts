import { describe, expect, it } from "vitest";
import {
  EMPTY_MEMORY,
  parseMemory,
  proposedDestinationId,
  remember,
  rememberKeepMode,
} from "./destinations";

describe("destination memory (SPEC §2, US-21)", () => {
  it("proposes nothing on a first run", () => {
    expect(proposedDestinationId(EMPTY_MEMORY, "s1")).toBeNull();
  });

  it("proposes the last destination used anywhere for a new folder", () => {
    const memory = remember(EMPTY_MEMORY, "s1", "d1");
    expect(proposedDestinationId(memory, "s2")).toBe("d1");
  });

  it("restores a folder's own destination when it comes back", () => {
    const memory = remember(remember(EMPTY_MEMORY, "s1", "d1"), "s2", "d2");
    expect(proposedDestinationId(memory, "s1")).toBe("d1");
    expect(proposedDestinationId(memory, "s3")).toBe("d2");
  });

  it("never finds a destination on an inherited key", () => {
    expect(proposedDestinationId(EMPTY_MEMORY, "constructor")).toBeNull();
    expect(proposedDestinationId(EMPTY_MEMORY, "__proto__")).toBeNull();
    const memory = remember(EMPTY_MEMORY, "__proto__", "d1");
    expect(proposedDestinationId(memory, "__proto__")).toBe("d1");
    expect(proposedDestinationId(memory, "toString")).toBe("d1");
  });

  it("reads back what it stored and treats anything else as a first run", () => {
    const memory = remember(EMPTY_MEMORY, "s1", "d1");
    expect(parseMemory(JSON.stringify(memory))).toEqual(memory);
    expect(parseMemory(null)).toEqual(EMPTY_MEMORY);
    expect(parseMemory("not json")).toEqual(EMPTY_MEMORY);
    expect(parseMemory("[1]")).toEqual(EMPTY_MEMORY);
    expect(parseMemory('{"bySource":{"s1":4,"s2":"d2"},"lastUsed":7,"keepMode":"delete"}')).toEqual(
      { bySource: { s2: "d2" }, lastUsed: null, keepMode: "copy" },
    );
    // A memory stored before move or copy was remembered reads as the first run's copy.
    expect(parseMemory('{"bySource":{},"lastUsed":"d1"}')).toEqual({
      bySource: {},
      lastUsed: "d1",
      keepMode: "copy",
    });
  });

  it("remembers move or copy as the last choice, apart from the destinations", () => {
    expect(EMPTY_MEMORY.keepMode).toBe("copy");
    const memory = rememberKeepMode(remember(EMPTY_MEMORY, "s1", "d1"), "move");
    expect(memory.keepMode).toBe("move");
    expect(remember(memory, "s2", "d2").keepMode).toBe("move");
    expect(proposedDestinationId(memory, "s1")).toBe("d1");
    expect(parseMemory(JSON.stringify(memory))).toEqual(memory);
  });
});
