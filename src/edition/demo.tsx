/**
 * The web demo's edition of `#edition` (contract in edition.d.ts, ADR 0032): a visitor who has never
 * heard of Culla learns what it is, that this is a demo, and what to do next.
 */
import keepScene from "../backend/demo-scenes/scene-02.svg";
import nextScene from "../backend/demo-scenes/scene-04.svg";
import rejectScene from "../backend/demo-scenes/scene-06.svg";
import { CheckIcon, CrossIcon } from "../route/icons";
import { resetDemo } from "./reset";

export const START = {
  title: "Sort a photo shoot with a swipe",
  lead: "Culla is a Windows app for photographers. Swipe right to keep, left to reject, then review and apply it all in one go. This demo uses sample photos and never touches your files.",
  action: "Try it with 24 sample photos",
} as const;

export const SWIPE_NOTE = "Demo with sample photos";

export const NO_RECENTS = null;

export const LEAVE_REPORT = "Back to the start";

/** One photo going each way and the next one between them. Decorative: the lead says it in words. */
export function StartPicture() {
  return (
    <div className="start-picture" aria-hidden="true">
      <figure className="start-card start-card-reject">
        <img src={rejectScene} alt="" />
        <figcaption className="badge badge-rejected">
          <CrossIcon /> Reject
        </figcaption>
      </figure>
      <figure className="start-card start-card-keep">
        <img src={keepScene} alt="" />
        <figcaption className="badge badge-kept">
          <CheckIcon /> Keep
        </figcaption>
      </figure>
      <figure className="start-card start-card-next">
        <img src={nextScene} alt="" />
      </figure>
    </div>
  );
}

export function StartFooter() {
  return (
    <footer className="start-footer">
      <a href="/install#videos">Watch the 30 s video</a>
      <a href="/install">About the Windows app</a>
    </footer>
  );
}

/** The end of the demo: try again from the start, or read about the app. */
export function AfterReport() {
  return (
    <section className="after-report" aria-labelledby="after-report-title">
      <h2 id="after-report-title" className="panel-title">
        That was the whole demo
      </h2>
      <p className="after-report-text">
        The Windows app will do this with your own folders, JPEG and RAW together. It is not
        released yet.
      </p>
      <div className="report-actions">
        <button type="button" className="button button-outline" onClick={resetDemo}>
          Start the demo again
        </button>
        <a className="button button-outline" href="/install">
          About the Windows app
        </a>
      </div>
    </section>
  );
}
