// Contract of `#edition`: the few words and panels that differ between the app and the web demo
// (ADR 0032). Vite resolves the module to desktop.tsx or demo.tsx (vite.config.ts), so the demo's
// sample images and copy never reach the app; tsconfig.json maps it here for tsc.
import type { ReactNode } from "react";

/** The start screen's words. */
export declare const START: {
  readonly title: string;
  readonly lead: string;
  readonly action: string;
};
/** The note beside the folder on the swipe screen. */
export declare const SWIPE_NOTE: string;
/** Shown when there are no recent folders; null hides the whole section. */
export declare const NO_RECENTS: string | null;
/** Beside the start screen's words: a picture of what the app does, or nothing. */
export declare function StartPicture(): ReactNode;
/** Under the start screen, after its main content. */
export declare function StartFooter(): ReactNode;
/** The report's button back to the start screen. */
export declare const LEAVE_REPORT: string;
/** After the report of an apply that finished with every photo done. */
export declare function AfterReport(): ReactNode;
