import type { DestinationSummary, KeepMode } from "../backend/types";

/** The Kept branch's place on the apply screen. */
export function keptPlace(destination: DestinationSummary | null, keepMode: KeepMode): string {
  const where =
    destination === null || !destination.available
      ? "the destination you choose"
      : destination.folder.path;
  return `${keepMode === "copy" ? "Copied" : "Moved"} to ${where}`;
}

/** Under "n left in place": undecided photos, and held-back ones when the plan held some. */
export const leftInPlaceNote = (held: number): string =>
  held > 0
    ? "Undecided and held-back photos are not touched."
    : "Undecided photos are not touched.";
