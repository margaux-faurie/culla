import { MEMORY_KEY } from "../backend/demo";
import { SESSIONS_KEY } from "../backend/demo-sessions";

/** Forgets what the demo remembers. A storage that throws is treated as none, as in demo.ts. */
export function forgetDemo(storage: Pick<Storage, "removeItem">): void {
  for (const key of [MEMORY_KEY, SESSIONS_KEY]) {
    try {
      storage.removeItem(key);
    } catch {
      // Nothing is stored then, so there is nothing to forget.
    }
  }
}

/** Starts the demo from the beginning, every sample photo undecided again. */
export function resetDemo(): void {
  try {
    forgetDemo(window.localStorage);
  } catch {
    // Reading `localStorage` itself can throw when storage is blocked.
  }
  window.location.assign("/");
}
