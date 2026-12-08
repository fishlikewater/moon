import { expect, test } from "@playwright/test";
import { installApiMocks } from "./apiMocks";

/** 320px 窄屏：房间页保持单列，不出现横向滚动。 */
test("320px 房间页单列且无横向滚动", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  const mocks = await installApiMocks(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/rooms/1");
  await page.locator(".room-page .message-list").waitFor({ state: "visible" });

  const overflow = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));
  expect(overflow.scrollWidth).toBeLessThanOrEqual(overflow.innerWidth);

  const maxWidth = await page
    .locator(".room-page .chat-panel")
    .evaluate((element) => getComputedStyle(element).maxWidth);
  expect(maxWidth).toBe("none");
  expect(mocks.unhandled).toEqual([]);
});

/** 420px 窄屏：收件箱单列展示，不出现横向滚动。 */
test("420px 收件箱无横向滚动", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 900 });
  const mocks = await installApiMocks(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/inbox");
  await page.locator(".inbox-sections").waitFor({ state: "visible" });

  const overflow = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));
  expect(overflow.scrollWidth).toBeLessThanOrEqual(overflow.innerWidth);
  expect(mocks.unhandled).toEqual([]);
});

/** 宽屏模式：本机比例偏好展开聊天面板，并保持在标准列与上限之间。 */
test("宽屏比例偏好展开聊天面板", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.addInitScript(() => {
    window.localStorage.setItem(
      "moon-content-width",
      JSON.stringify({ mode: "wide", ratio: 0.9 }),
    );
  });
  const mocks = await installApiMocks(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/rooms/1");
  await page.locator(".room-page .message-list").waitFor({ state: "visible" });

  const widths = await page.evaluate(() => {
    const panel = document.querySelector(".room-page .chat-panel");
    const shell = document.querySelector(".room-page .chat-shell");
    return {
      panel: panel?.getBoundingClientRect().width ?? 0,
      shell: shell?.getBoundingClientRect().width ?? 0,
    };
  });
  expect(widths.shell).toBeGreaterThan(960);
  expect(Math.abs(widths.panel - widths.shell * 0.9)).toBeLessThanOrEqual(2);
  expect(mocks.unhandled).toEqual([]);
});

/** 超宽屏：100% 比例仍被 1680px 上限截断。 */
test("超宽屏宽屏比例受 1680px 上限约束", async ({ page }) => {
  await page.setViewportSize({ width: 2400, height: 900 });
  await page.addInitScript(() => {
    window.localStorage.setItem(
      "moon-content-width",
      JSON.stringify({ mode: "wide", ratio: 1 }),
    );
  });
  const mocks = await installApiMocks(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/rooms/1");
  await page.locator(".room-page .message-list").waitFor({ state: "visible" });

  const width = await page
    .locator(".room-page .chat-panel")
    .evaluate((element) => element.getBoundingClientRect().width);
  expect(width).toBeGreaterThan(1678);
  expect(width).toBeLessThanOrEqual(1680);
  expect(mocks.unhandled).toEqual([]);
});
