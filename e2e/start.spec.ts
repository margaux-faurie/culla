import { expect, type Page, test } from "@playwright/test";
import { blockingViolations, START_BUTTON, tally } from "./helpers";

const swipe = (page: Page) => page.getByRole("main", { name: "Sort photos" });

test.describe("start screen (US-21, US-44; decided by Margaux 28 Nov 2026)", () => {
  test("says it is a demo and asks only one thing: no route, no options shown, no Start button", async ({
    page,
  }) => {
    await page.goto("/");
    await expect(
      page.getByRole("heading", { level: 1, name: "Sort a photo shoot with a swipe" }),
    ).toBeVisible();
    await expect(page.getByText("never touches your files")).toBeVisible();
    await expect(page.getByRole("button", { name: START_BUTTON })).toBeVisible();
    // A first visit has no folders yet, so no list (Margaux, 30 Dec 2026).
    await expect(page.getByRole("heading", { name: "Recent folders" })).toHaveCount(0);
    await expect(page.getByRole("list", { name: "Where your photos will go" })).toBeHidden();
    await expect(page.getByRole("button", { name: "Start sorting" })).toHaveCount(0);
    await expect(page.getByRole("radio")).toHaveCount(0);
    // No options at all: subfolders are always included.
    await expect(page.getByRole("checkbox")).toHaveCount(0);
    await expect(page.getByText("Options", { exact: true })).toHaveCount(0);
    expect(await blockingViolations(page)).toEqual([]);
  });

  test("choosing a folder starts sorting at once, subfolders included", async ({ page }) => {
    await page.goto("/");
    await page.getByRole("button", { name: START_BUTTON }).click();
    await expect(swipe(page)).toBeFocused();
    await expect(page.locator(".swipe-tally .strong")).toHaveText("1 / 24");
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
  });

  test("a folder with no photos says so and stays", async ({ page }) => {
    await page.goto("/?scenario=empty-folder");
    await page.getByRole("button", { name: START_BUTTON }).click();
    await expect(page.getByRole("alert")).toHaveText("This folder has no photos.");
    await expect(swipe(page)).toHaveCount(0);
    expect(await blockingViolations(page)).toEqual([]);
  });

  test("a connected recent folder starts sorting at once", async ({ page }) => {
    await page.goto("/?scenario=recent-folders");
    await page.getByRole("button", { name: /^Alps/ }).click();
    await expect(swipe(page)).toBeFocused();
  });

  test("a recent folder whose drive is not connected says so and stays", async ({ page }) => {
    await page.goto("/?scenario=recent-folders");
    await page.getByRole("button", { name: /^100NZ6_3/ }).click();
    await expect(page.getByRole("alert")).toHaveText("Connect this folder's drive to sort it.");
    await expect(swipe(page)).toHaveCount(0);
    expect(await blockingViolations(page)).toEqual([]);
  });

  test("works from the keyboard alone", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("button", { name: START_BUTTON })).toBeVisible();
    await page.keyboard.press("Tab");
    await expect(page.getByRole("button", { name: START_BUTTON })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(swipe(page)).toBeFocused();
  });

  test("reflows at 320 px without horizontal scrolling", async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 800 });
    await page.goto("/");
    await expect(page.getByRole("button", { name: START_BUTTON })).toBeVisible();
    const overflow = await page.evaluate<number>(
      "document.documentElement.scrollWidth - document.documentElement.clientWidth",
    );
    expect(overflow).toBeLessThanOrEqual(0);
  });
});
