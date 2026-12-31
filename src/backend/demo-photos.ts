/// <reference types="vite/client" />
/**
 * Sample photos for the web demo: 24 of the author's own photographs (© Margaux Faurie, all rights
 * reserved, outside the GPL: demo-images/LICENSE.txt). `demo-images/photo-NN.webp` is the preview
 * (1600 px) and `full-NN.webp` what zoom shows (2400 px). They are files, bundled by Vite under
 * /assets/, because the demo's CSP allows images from its own origin only (`img-src 'self'`,
 * public-demo/_headers). They carry no metadata at all (tests/demo-images.test.ts).
 */
import type { DemoMeta } from "./demo-exif";
import { type DemoGroup, kindOf, type Sidecar } from "./demo-routes";
import type { FullImage, PhotoSummary } from "./types";

interface Picture {
  readonly alt: string;
  readonly portrait: boolean;
  // The settings the photo was really taken with.
  readonly shutterDen: number;
  readonly apertureTenths: number;
  readonly iso: number;
  readonly focal: number;
  readonly compensationThirds: number;
}

// In the order of `source2026`: 4 at the root, 10 in Animals, 10 in Walks.
const PICTURES: readonly Picture[] = [
  {
    alt: "A stone church above the red roofs of Hyères",
    portrait: false,
    shutterDen: 400,
    apertureTenths: 71,
    iso: 100,
    focal: 60,
    compensationThirds: 0,
  },
  {
    alt: "A bird, tiny in a grey sky",
    portrait: false,
    shutterDen: 500,
    apertureTenths: 63,
    iso: 180,
    focal: 200,
    compensationThirds: 0,
  },
  {
    alt: "Red sunset over the sea",
    portrait: false,
    shutterDen: 640,
    apertureTenths: 71,
    iso: 100,
    focal: 155,
    compensationThirds: 0,
  },
  {
    alt: "A red wooden house under a blue sky",
    portrait: false,
    shutterDen: 200,
    apertureTenths: 110,
    iso: 200,
    focal: 39,
    compensationThirds: 0,
  },
  {
    alt: "A peacock with its tail spread",
    portrait: true,
    shutterDen: 250,
    apertureTenths: 63,
    iso: 2000,
    focal: 170,
    compensationThirds: 0,
  },
  {
    alt: "The same peacock, head turned",
    portrait: true,
    shutterDen: 250,
    apertureTenths: 63,
    iso: 2200,
    focal: 200,
    compensationThirds: 0,
  },
  {
    alt: "A tabby cat looking up",
    portrait: true,
    shutterDen: 80,
    apertureTenths: 63,
    iso: 3200,
    focal: 130,
    compensationThirds: 0,
  },
  {
    alt: "The same tabby cat, head tilted",
    portrait: true,
    shutterDen: 80,
    apertureTenths: 63,
    iso: 3200,
    focal: 130,
    compensationThirds: 0,
  },
  {
    alt: "A flamingo feeding in a lagoon",
    portrait: false,
    shutterDen: 250,
    apertureTenths: 110,
    iso: 200,
    focal: 200,
    compensationThirds: -2,
  },
  {
    alt: "The same flamingo in the shade",
    portrait: false,
    shutterDen: 500,
    apertureTenths: 63,
    iso: 100,
    focal: 200,
    compensationThirds: -2,
  },
  {
    alt: "A flamingo standing in still blue water",
    portrait: true,
    shutterDen: 500,
    apertureTenths: 63,
    iso: 100,
    focal: 200,
    compensationThirds: -2,
  },
  {
    alt: "A French bulldog running on snow with a stick",
    portrait: true,
    shutterDen: 250,
    apertureTenths: 80,
    iso: 250,
    focal: 110,
    compensationThirds: 0,
  },
  {
    alt: "Four swans on blue water",
    portrait: false,
    shutterDen: 500,
    apertureTenths: 100,
    iso: 200,
    focal: 200,
    compensationThirds: 0,
  },
  {
    alt: "Two swans on blue water",
    portrait: false,
    shutterDen: 640,
    apertureTenths: 63,
    iso: 100,
    focal: 200,
    compensationThirds: 0,
  },
  {
    alt: "The front of Notre-Dame in Paris",
    portrait: true,
    shutterDen: 320,
    apertureTenths: 63,
    iso: 100,
    focal: 37,
    compensationThirds: 0,
  },
  {
    alt: "The roofs of Paris from above",
    portrait: false,
    shutterDen: 250,
    apertureTenths: 110,
    iso: 110,
    focal: 96,
    compensationThirds: 0,
  },
  {
    alt: "Daisies in the grass",
    portrait: false,
    shutterDen: 400,
    apertureTenths: 63,
    iso: 100,
    focal: 200,
    compensationThirds: 0,
  },
  {
    alt: "The same daisies, closer",
    portrait: false,
    shutterDen: 400,
    apertureTenths: 63,
    iso: 100,
    focal: 200,
    compensationThirds: 0,
  },
  {
    alt: "A castle on a small island in a loch",
    portrait: true,
    shutterDen: 500,
    apertureTenths: 63,
    iso: 180,
    focal: 150,
    compensationThirds: 0,
  },
  {
    alt: "A gull on a lamp post under grey clouds",
    portrait: false,
    shutterDen: 500,
    apertureTenths: 63,
    iso: 110,
    focal: 200,
    compensationThirds: 0,
  },
  {
    alt: "A fish in murky water",
    portrait: false,
    shutterDen: 400,
    apertureTenths: 63,
    iso: 400,
    focal: 200,
    compensationThirds: 0,
  },
  {
    alt: "A waterfall crashing on a rock",
    portrait: false,
    shutterDen: 320,
    apertureTenths: 63,
    iso: 400,
    focal: 200,
    compensationThirds: 2,
  },
  {
    alt: "A dark hill under low cloud",
    portrait: false,
    shutterDen: 200,
    apertureTenths: 110,
    iso: 200,
    focal: 37,
    compensationThirds: 0,
  },
  {
    alt: "A tall standing rock",
    portrait: true,
    shutterDen: 250,
    apertureTenths: 110,
    iso: 200,
    focal: 54,
    compensationThirds: 0,
  },
];

export const PICTURE_COUNT = PICTURES.length;

const picture = (n: number): Picture => PICTURES[n % PICTURE_COUNT] as Picture;

/** The size of a full image: its long and short edge, in pixels. */
export const FULL_LONG = 2400;
export const FULL_SHORT = 1600;

// Vite emits each file under /assets/ with a hashed name and gives its URL.
const IMAGE_URLS: Readonly<Record<string, string>> = import.meta.glob<string>(
  "./demo-images/*.webp",
  { eager: true, query: "?url", import: "default" },
);

function imageUrl(kind: "photo" | "full", n: number): string {
  const name = `${kind}-${String((n % PICTURE_COUNT) + 1).padStart(2, "0")}.webp`;
  const url = IMAGE_URLS[`./demo-images/${name}`];
  if (url === undefined) {
    throw new Error(`missing demo image ${name}`);
  }
  return url;
}

/**
 * The full image zoom loads for photo `n` (US-39). A lone NEF shows its largest embedded JPEG, not
 * RAW pixels (ADR 0011).
 */
export function demoFullImage(spec: DemoPhotoSpec, n: number): FullImage {
  const { portrait } = picture(n);
  return {
    url: imageUrl("full", n),
    width: portrait ? FULL_SHORT : FULL_LONG,
    height: portrait ? FULL_LONG : FULL_SHORT,
    embeddedPreview: spec.lone === true,
  };
}

export interface DemoPhotoSpec {
  readonly name: string;
  readonly folder: readonly string[];
  readonly lone?: boolean;
  readonly jpegOnly?: boolean;
  readonly sidecars?: readonly Sidecar[];
  readonly cameraProtected?: boolean;
}

/** The file facts of a spec, which only the backend sees. */
export function demoGroup(spec: DemoPhotoSpec): DemoGroup {
  const lone = spec.lone === true;
  const raw = lone || spec.jpegOnly === true ? null : ".NEF";
  // The camera's protect marks the JPEG and the NEF it wrote.
  const written = [lone ? ".NEF" : ".JPG", ...(raw === null ? [] : [raw])];
  return {
    name: spec.name,
    folder: spec.folder,
    primary: lone ? ".NEF" : ".JPG",
    raw,
    sidecars: spec.sidecars ?? [],
    readOnly: spec.cameraProtected === true ? written : [],
  };
}

/** What the UI gets for a spec: display data and an opaque id. */
export function demoPhoto(id: string, spec: DemoPhotoSpec, n: number): PhotoSummary {
  const { alt } = picture(n);
  const group = demoGroup(spec);
  return {
    id,
    name: group.name,
    kind: kindOf(group),
    cameraProtected: group.readOnly.length > 0,
    previewUrl: imageUrl("photo", n),
    alt: spec.lone === true ? `${alt}, from the NEF's embedded preview` : alt,
  };
}

/** 14 Nov 2026, 09:00:00, in the camera's local time. */
const FIRST_SHOT = Date.UTC(2026, 10, 14, 9, 0, 0);

/**
 * A photo's metadata as the core's EXIF pass gives it, pre-extracted for the demo (SPEC §5.5): the
 * real settings, with made-up names and capture times. The JPEG-only MGF_7004 has no lens and no
 * capture time of its own, so it shows "Not recorded" and the file time (ADR 0028).
 */
export function demoMeta(spec: DemoPhotoSpec, n: number): DemoMeta {
  const p = picture(n);
  const noExifTime = spec.name === "MGF_7004";
  // As the core names a lens with no LensModel, from LensSpecification.
  const lens = spec.lone === true ? "24-200mm f/4-6.3" : "NIKKOR Z 24-200mm f/4-6.3 VR";
  return {
    camera: "NIKON Z 6_3",
    lens: noExifTime ? null : lens,
    shutter: { num: 1, den: p.shutterDen },
    aperture: { num: p.apertureTenths, den: 10 },
    iso: p.iso,
    focalLength: { num: p.focal, den: 1 },
    exposureCompensation: { num: p.compensationThirds, den: 3 },
    captured: { localMs: FIRST_SHOT + n * 37_000, fromFile: noExifTime },
  };
}

/** Photos of the demo's main source: 4 at its root, then Animals and Walks. */
export function source2026(): DemoPhotoSpec[] {
  const specs: DemoPhotoSpec[] = [
    { name: "MGF_7001", folder: [] },
    { name: "MGF_7002", folder: [], sidecars: [{ suffix: ".xmp", follows: "raw" }] },
    { name: "MGF_7003", folder: [], lone: true },
    { name: "MGF_7004", folder: [], jpegOnly: true },
  ];
  for (let i = 0; i < 10; i += 1) {
    specs.push({
      name: `MGF_${7270 + i}`,
      folder: ["Animals"],
      ...(i === 3 ? { sidecars: [{ suffix: ".xmp", follows: "raw" } as const] } : {}),
      ...(i === 6 ? { cameraProtected: true } : {}),
    });
  }
  for (let i = 0; i < 10; i += 1) {
    specs.push({
      name: `MGF_${8040 + i}`,
      folder: ["Walks"],
      ...(i === 2 ? { sidecars: [{ suffix: ".NEF.xmp", follows: "raw" } as const] } : {}),
    });
  }
  return specs;
}

export function sourceAlps(): DemoPhotoSpec[] {
  return Array.from({ length: 6 }, (_, i) => ({ name: `MGF_${5100 + i}`, folder: [] }));
}

export function sourceCard(): DemoPhotoSpec[] {
  return Array.from({ length: 8 }, (_, i) => ({ name: `DSC_${1200 + i}`, folder: [] }));
}
