/** The app's edition of `#edition` (contract in edition.d.ts, ADR 0032). */
export const START = {
  title: "What do you want to sort?",
  lead: "Nothing moves until you review and apply.",
  action: "Choose a folder",
} as const;

export const SWIPE_NOTE = "No files have moved yet";

export const NO_RECENTS = "Folders you sort appear here.";

export const LEAVE_REPORT = "Sort another folder";

export const StartPicture = () => null;

export const StartFooter = () => null;

export const AfterReport = () => null;
