import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  demoFullImage,
  FULL_LONG,
  FULL_SHORT,
  PICTURE_COUNT,
  source2026,
} from "../src/backend/demo-photos";

const dir = fileURLToPath(new URL("../src/backend/demo-images/", import.meta.url));

/** The chunk names of a WebP file, and the size its VP8 frame header gives. */
function readWebp(bytes: Buffer) {
  expect(bytes.toString("latin1", 0, 4) + bytes.toString("latin1", 8, 12)).toBe("RIFFWEBP");
  const chunks: string[] = [];
  let size: [number, number] = [0, 0];
  for (let at = 12; at < bytes.length; ) {
    const name = bytes.toString("latin1", at, at + 4);
    const length = bytes.readUInt32LE(at + 4);
    chunks.push(name);
    if (name === "VP8 ") {
      size = [bytes.readUInt16LE(at + 14) & 0x3fff, bytes.readUInt16LE(at + 16) & 0x3fff];
    }
    at += 8 + length + (length % 2);
  }
  return { chunks, size };
}

// The author's photographs hold GPS and the body serial when they leave the camera: a file with
// anything but picture data must never be committed (threat model T17).
describe("demo image files", () => {
  const names = readdirSync(dir).filter((name) => name !== "LICENSE.txt");

  it("are one preview and one full image per photo, and nothing else", () => {
    const expected = ["full", "photo"].flatMap((kind) =>
      Array.from(
        { length: PICTURE_COUNT },
        (_, n) => `${kind}-${String(n + 1).padStart(2, "0")}.webp`,
      ),
    );
    expect(names.sort()).toEqual(expected.sort());
  });

  it("hold picture data only: no EXIF, XMP or colour profile", () => {
    for (const name of names) {
      expect(readWebp(readFileSync(dir + name)).chunks, name).toEqual(["VP8 "]);
    }
  });

  it("have the size and orientation the backend announces", () => {
    source2026().forEach((spec, n) => {
      const nn = String(n + 1).padStart(2, "0");
      const { width, height } = demoFullImage(spec, n);
      expect([Math.max(width, height), Math.min(width, height)]).toEqual([FULL_LONG, FULL_SHORT]);
      expect(readWebp(readFileSync(`${dir}full-${nn}.webp`)).size, nn).toEqual([width, height]);
      const preview = readWebp(readFileSync(`${dir}photo-${nn}.webp`)).size;
      expect(preview, nn).toEqual(width > height ? [1600, 1067] : [1067, 1600]);
    });
  });
});
