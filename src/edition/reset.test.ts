import { describe, expect, it } from "vitest";
import { forgetDemo } from "./reset";

describe("forgetDemo", () => {
  it("removes the demo's own keys and nothing else", () => {
    const removed: string[] = [];
    forgetDemo({ removeItem: (key) => removed.push(key) });
    expect(removed).toEqual(["culla-demo:destinations", "culla-demo:sessions"]);
  });

  it("treats a storage that throws as empty", () => {
    expect(() =>
      forgetDemo({
        removeItem: () => {
          throw new Error("blocked");
        },
      }),
    ).not.toThrow();
  });
});
