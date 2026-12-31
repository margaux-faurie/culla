import { describe, expect, it } from "vitest";
import {
  demoFullImage,
  demoPhoto,
  FULL_LONG,
  FULL_SHORT,
  PICTURE_COUNT,
  source2026,
  sourceAlps,
  sourceCard,
} from "./demo-photos";

// The files themselves (size, no metadata) are checked in tests/demo-images.test.ts.
describe("demo photos", () => {
  it("cover every photo of every demo source", () => {
    expect(source2026().length).toBe(PICTURE_COUNT);
    for (const specs of [sourceAlps(), sourceCard()]) {
      expect(specs.length).toBeLessThanOrEqual(PICTURE_COUNT);
    }
  });

  it("give each photo of a source its own preview and full image (US-39)", () => {
    const specs = source2026();
    const previews = specs.map((spec, n) => demoPhoto(`p-${n}`, spec, n).previewUrl);
    const images = specs.map((spec, n) => demoFullImage(spec, n));
    expect(new Set([...previews, ...images.map((i) => i.url)]).size).toBe(2 * specs.length);
    expect([images[0]?.width, images[0]?.height]).toEqual([FULL_LONG, FULL_SHORT]);
    // The fifth photo is upright.
    expect([images[4]?.width, images[4]?.height]).toEqual([FULL_SHORT, FULL_LONG]);
    expect(images.map((i) => i.embeddedPreview)).toEqual(specs.map((s) => s.lone === true));
  });

  it("describe each photo in its own words", () => {
    const alts = source2026().map((spec, n) => demoPhoto(`p-${n}`, spec, n).alt);
    expect(new Set(alts).size).toBe(alts.length);
  });
});
