import { expect, type Page, test } from "@playwright/test";
import { blockingViolations, startSorting, tally, withDemoCsp } from "./helpers";

const position = (page: Page) => page.locator(".swipe-tally .strong");
const card = (page: Page) => page.locator(".card-current");

/** The middle of the current card, where a drag starts. */
async function grip(page: Page) {
  const box = await card(page).boundingBox();
  if (box === null) throw new Error("no current card");
  // Whole pixels, so the offsets the card reports are exactly the ones moved.
  return {
    x: Math.round(box.x + box.width / 2),
    y: Math.round(box.y + box.height / 2),
    width: box.width,
  };
}

/**
 * Drags the current card by `dx` with the mouse, in `steps` moves `msPerStep` apart, so the speed
 * is known (Motion measures the velocity over the last 100 ms of moves). Lets go unless `hold`.
 */
async function dragCard(page: Page, dx: number, { steps = 12, msPerStep = 40, hold = false } = {}) {
  const { x, y } = await grip(page);
  await page.mouse.move(x, y);
  await page.mouse.down();
  for (let i = 1; i <= steps; i += 1) {
    await page.mouse.move(x + (dx * i) / steps, y);
    await page.waitForTimeout(msPerStep);
  }
  if (!hold) await page.mouse.up();
}

/** The current card's inline transform, as Motion writes it ("none" at rest). A string, as below. */
const transform = (page: Page) =>
  page.evaluate(
    `document.querySelector(".card-current")?.style.transform ?? "no card"`,
  ) as Promise<string>;

/**
 * Records the inline transform of every exit card as it is mounted: the exit lasts 120 to 300 ms,
 * too short to catch by polling. A string, so the e2e tsconfig needs no DOM types.
 */
async function recordExits(page: Page) {
  await page.evaluate(`(() => {
    window.__exits = [];
    new MutationObserver(() => {
      for (const el of document.querySelectorAll(".card-exit")) {
        if (!el.__seen) { el.__seen = true; window.__exits.push(el.style.transform); }
      }
    }).observe(document.querySelector(".stage"), { childList: true, subtree: true });
  })()`);
}
const exits = (page: Page) => page.evaluate("window.__exits") as Promise<string[]>;

test.describe("drag to decide (US-25)", () => {
  test("a drag to the right past a quarter of the card keeps, to the left rejects", async ({
    page,
  }) => {
    await startSorting(page);
    const { width } = await grip(page);
    await recordExits(page);
    await dragCard(page, Math.max(width * 0.4, 160));
    await expect(tally(page, "kept")).toHaveText("1 kept");
    await expect(position(page)).toHaveText("2 / 24");
    await expect(page.getByRole("status").filter({ hasText: "Kept, 1 of 24" })).toBeAttached();
    // The leaving card starts where it was let go, tilted, and is gone once it has left.
    await expect.poll(() => exits(page)).toHaveLength(1);
    expect((await exits(page))[0]).toMatch(/translateX\(\d+(\.\d+)?px\) rotate\(\d/);
    await expect(page.locator(".card-exit")).toHaveCount(0);
    expect(await page.locator(".stage figure").count()).toBeLessThanOrEqual(3);
    // The new current card starts at rest.
    expect(await transform(page)).toBe("none");
    await dragCard(page, -Math.max(width * 0.4, 160));
    await expect(tally(page, "rejected")).toHaveText("1 rejected");
    await expect(position(page)).toHaveText("3 / 24");
  });

  test("a short slow drag springs back without deciding", async ({ page }) => {
    await startSorting(page);
    await dragCard(page, 80, { hold: true });
    // While held, the card follows the pointer and leans toward keep.
    expect(await transform(page)).toMatch(/translateX\(80px\) rotate\(/);
    await page.mouse.up();
    await expect.poll(() => transform(page)).toBe("none");
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
    await expect(position(page)).toHaveText("1 / 24");
    // A click on the card, or a move of a few pixels, decides nothing either.
    await card(page).click();
    await dragCard(page, -10, { steps: 2, msPerStep: 5 });
    await expect.poll(() => transform(page)).toBe("none");
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
    expect(await blockingViolations(page)).toEqual([]);
  });

  test("a quick flick commits below the distance", async ({ page }) => {
    // A smaller photo: Motion measures speed per frame, and CI draws a large one in software, so
    // slowly that the flick would read as a slow drag.
    await page.setViewportSize({ width: 1000, height: 640 });
    await startSorting(page);
    const { x, y } = await grip(page);
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x - 6, y);
    await page.waitForTimeout(20);
    // 76 px is short of the 120 px minimum, so only the speed can commit it.
    await page.mouse.move(x - 76, y);
    await page.mouse.up();
    await expect(tally(page, "rejected")).toHaveText("1 rejected");
    await expect(position(page)).toHaveText("2 / 24");
  });

  test("a drag on a decided photo is refused like the arrows (ADR 0006)", async ({ page }) => {
    await startSorting(page);
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Shift+ArrowLeft");
    await dragCard(page, -240);
    await expect(page.locator(".toast")).toContainText("Already kept");
    await expect(page.locator(".toast")).toContainText("Press U to undo");
    await expect(tally(page, "kept")).toHaveText("1 kept");
    await expect(tally(page, "rejected")).toHaveText("0 rejected");
    await expect(position(page)).toHaveText("1 / 24");
    await expect.poll(() => transform(page)).toBe("none");
  });

  test("a cancelled pointer or leaving the window mid-drag decides nothing", async ({ page }) => {
    await startSorting(page);
    // The browser takes the pointer (a scroll or a system gesture): pointercancel.
    await dragCard(page, 260, { hold: true });
    await page.evaluate(
      `window.dispatchEvent(new PointerEvent("pointercancel", { pointerType: "mouse", isPrimary: true, button: 0 }))`,
    );
    await page.mouse.up();
    await expect.poll(() => transform(page)).toBe("none");
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
    // Alt+Tab while dragging: the pointer may never come up.
    await dragCard(page, 260, { hold: true });
    await page.evaluate(`window.dispatchEvent(new Event("blur"))`);
    await page.mouse.up();
    await expect.poll(() => transform(page)).toBe("none");
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
    await expect(position(page)).toHaveText("1 / 24");
  });

  test("the keys and the buttons use the same exit as a drag", async ({ page }) => {
    await startSorting(page);
    await recordExits(page);
    await page.keyboard.press("ArrowRight");
    await page.getByRole("button", { name: "Reject", exact: true }).click();
    await expect.poll(() => exits(page)).toHaveLength(2);
    // From rest: no offset and no tilt to start from.
    expect(await exits(page)).toEqual(["none", "none"]);
    await expect(page.locator(".card-exit")).toHaveCount(0);
  });

  test("with reduced motion the card follows without a tilt and fades where it is let go", async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await startSorting(page);
    await recordExits(page);
    await dragCard(page, 90, { hold: true });
    expect(await transform(page)).toBe("translateX(90px)");
    await page.mouse.up();
    // No spring: it is back at once.
    await expect.poll(() => transform(page), { timeout: 500 }).toBe("none");
    const { width } = await grip(page);
    const dx = Math.round(Math.max(width * 0.4, 160));
    await dragCard(page, dx);
    await expect(tally(page, "kept")).toHaveText("1 kept");
    await expect.poll(() => exits(page)).toHaveLength(1);
    expect((await exits(page))[0]).toBe(`translateX(${dx}px)`);
    await expect(page.locator(".card-exit")).toHaveCount(0);
  });

  test("a drag still held when its photo goes decides nothing on release", async ({ page }) => {
    await startSorting(page);
    // Browsing away: Shift+→ and N.
    for (const key of ["Shift+ArrowRight", "n"]) {
      await dragCard(page, 260, { hold: true });
      await page.keyboard.press(key);
      await page.mouse.up();
      await expect(tally(page, "undecided")).toHaveText("24 undecided");
    }
    // N went on to the next undecided photo after the one on screen.
    await expect(position(page)).toHaveText("3 / 24");
    // → decides the photo under the drag by key; the release does not decide the next one.
    await dragCard(page, 260, { hold: true });
    await page.keyboard.press("ArrowRight");
    await page.mouse.up();
    await expect(tally(page, "kept")).toHaveText("1 kept");
    await expect(tally(page, "undecided")).toHaveText("23 undecided");
    await expect(position(page)).toHaveText("4 / 24");
    // Ctrl+Z jumps back to the photo it undoes, which is undecided again.
    await dragCard(page, 260, { hold: true });
    await page.keyboard.press("Control+z");
    await page.mouse.up();
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
    await expect(position(page)).toHaveText("3 / 24");
    // Enter opens the review: the swipe screen goes, and coming back finds nothing decided.
    await dragCard(page, 260, { hold: true });
    await page.keyboard.press("Enter");
    await expect(page.getByRole("heading", { level: 1, name: /^Check where/ })).toBeVisible();
    await page.mouse.up();
    await page.keyboard.press("Escape");
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
    await expect.poll(() => transform(page)).toBe("none");
  });

  test("the key list opening mid-drag stops the drag", async ({ page }) => {
    await startSorting(page);
    await dragCard(page, 260, { hold: true });
    await page.keyboard.press("?");
    const dialog = page.getByRole("dialog", { name: "Keyboard shortcuts" });
    await expect(dialog).toBeVisible();
    await page.mouse.up();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect.poll(() => transform(page)).toBe("none");
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
    await expect(position(page)).toHaveText("1 / 24");
  });

  test("the start over dialog opening mid-drag stops the drag", async ({ page }) => {
    await startSorting(page);
    await page.keyboard.press("ArrowRight");
    // A resumed session has Start over.
    await page.reload();
    await page.getByRole("button", { name: /^2026/ }).click();
    await expect(position(page)).toHaveText("2 / 24");
    await dragCard(page, 260, { hold: true });
    await page.getByRole("button", { name: "Start over" }).focus();
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Start this folder over?" });
    await expect(dialog).toBeVisible();
    await page.mouse.up();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect.poll(() => transform(page)).toBe("none");
    await expect(tally(page, "kept")).toHaveText("1 kept");
    await expect(tally(page, "undecided")).toHaveText("23 undecided");
  });

  test("dragging works under the deployed demo's CSP", async ({ page }) => {
    const blocked: string[] = [];
    page.on("console", (message) => {
      if (/Content Security Policy/i.test(message.text())) blocked.push(message.text());
    });
    // The page's own report of anything the policy refused, console or not. A string, so the e2e
    // tsconfig needs no DOM types.
    await page.addInitScript(
      `window.__violations = []; document.addEventListener("securitypolicyviolation", (e) => window.__violations.push(e.violatedDirective + " " + e.blockedURI));`,
    );
    const violations = () => page.evaluate("window.__violations") as Promise<string[]>;
    await withDemoCsp(page);
    await startSorting(page);
    const { width } = await grip(page);
    // Commit, then a snap-back.
    await dragCard(page, Math.max(width * 0.4, 160));
    await expect(tally(page, "kept")).toHaveText("1 kept");
    await dragCard(page, 60, { hold: true });
    expect(await transform(page)).toMatch(/translateX\(60px\)/);
    await page.mouse.up();
    await expect.poll(() => transform(page)).toBe("none");
    // The same with reduced motion: the fade and the instant return.
    await page.emulateMedia({ reducedMotion: "reduce" });
    await dragCard(page, -Math.max(width * 0.4, 160));
    await expect(tally(page, "rejected")).toHaveText("1 rejected");
    await dragCard(page, 60);
    await expect.poll(() => transform(page)).toBe("none");
    await expect(page.locator(".card-exit")).toHaveCount(0);
    expect(await violations()).toEqual([]);
    expect(blocked).toEqual([]);
  });
});

test.describe("drag to decide by touch (US-25)", () => {
  test.use({ hasTouch: true });

  test("a finger swipe keeps; a short one goes back", async ({ page, context }) => {
    await startSorting(page);
    const { x, y } = await grip(page);
    // Real touch events through the DevTools protocol: page.touchscreen only taps.
    const cdp = await context.newCDPSession(page);
    const swipe = async (dx: number) => {
      const touch = (type: "touchStart" | "touchMove" | "touchEnd", px: number) =>
        cdp.send("Input.dispatchTouchEvent", {
          type,
          touchPoints: type === "touchEnd" ? [] : [{ x: px, y }],
        });
      await touch("touchStart", x);
      for (let i = 1; i <= 12; i += 1) {
        await touch("touchMove", x + (dx * i) / 12);
        await page.waitForTimeout(40);
      }
      await touch("touchEnd", x + dx);
    };
    await swipe(60);
    await expect.poll(() => transform(page)).toBe("none");
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
    await swipe(300);
    await expect(tally(page, "kept")).toHaveText("1 kept");
    await expect(position(page)).toHaveText("2 / 24");
  });
});
