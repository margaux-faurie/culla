import { devices, expect, test } from "@playwright/test";
import { applyButton, blockingViolations, START_BUTTON, startSorting, tally } from "./helpers";

test.describe("the demo for a first visitor (ADR 0032)", () => {
  test("after the report: start again from zero, or read about the app", async ({ page }) => {
    await startSorting(page);
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("Enter");
    await applyButton(page).click();
    await page.getByRole("dialog").getByRole("button", { name: "Move 2 photos" }).click();
    const end = page.getByRole("region", { name: "That was the whole demo" });
    await expect(end).toBeVisible({ timeout: 30_000 });
    expect(await blockingViolations(page)).toEqual([]);
    await expect(end.getByRole("link", { name: "About the Windows app" })).toHaveAttribute(
      "href",
      "/install",
    );
    await end.getByRole("button", { name: "Start the demo again" }).click();
    await expect(page.getByRole("heading", { name: "Recent folders" })).toHaveCount(0);
    await page.getByRole("button", { name: START_BUTTON }).click();
    await expect(tally(page, "undecided")).toHaveText("24 undecided");
  });
});

test.describe("on a phone", () => {
  const { defaultBrowserType: _, ...phone } = devices["iPhone 13"];
  test.use(phone);

  test("the photo and both buttons fit the screen, with no key hints", async ({ page }) => {
    await startSorting(page);
    // Landscape first, then a portrait photo.
    for (const verdict of ["Keep", "Keep", "Reject"]) {
      await expect(page.locator(".card-current img")).toBeInViewport({ ratio: 1 });
      for (const name of ["Reject", "Keep"]) {
        await expect(page.getByRole("button", { name, exact: true })).toBeInViewport({ ratio: 1 });
      }
      await page.getByRole("button", { name: verdict, exact: true }).tap();
    }
    await expect(page.locator(".hints")).toBeHidden();
    await expect(tally(page, "kept")).toHaveText("2 kept");
    expect(await page.evaluate("document.documentElement.scrollHeight <= window.innerHeight")).toBe(
      true,
    );
    expect(await blockingViolations(page)).toEqual([]);
  });
});
