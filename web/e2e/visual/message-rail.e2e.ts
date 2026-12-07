import { expect, test } from "@playwright/test";
import type { Message } from "@moon/shared";
import { installApiMocks } from "./apiMocks";
import { FIXED_NOW } from "./matrix";

const railMessages: Message[] = Array.from({ length: 20 }, (_, index) => {
  const user = index === 0 || index === 10 || index === 19;
  const id = 7001 + index;
  return {
    id,
    roomId: 1,
    seq: index + 1,
    senderType: user ? "user" : "agent",
    senderAgentId: user ? null : 2,
    status: "final",
    kind: "reply",
    runId: null,
    content: user ? `第 ${index + 1} 条用户消息` : `智能体回复 ${index + 1}`,
    taskId: null,
    createdAt: FIXED_NOW - (20 - index) * 60_000,
  };
});

async function mockRailRoom(page: import("@playwright/test").Page) {
  await installApiMocks(page);
  await page.route("**/api/rooms/1/messages", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(railMessages),
    });
  });
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });
}

test("桌面消息导航轨跳转并高亮目标消息", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await mockRailRoom(page);

  await page.goto("/rooms/1");
  await page.locator(".room-page .message-list").waitFor({ state: "visible" });
  await page.locator(".message-rail").waitFor({ state: "visible" });
  await expect(page.locator(".message-rail-dot")).toHaveCount(3);

  await page.locator(".message-rail-dot").first().click();

  const state = await page.evaluate(() => ({
    active: document.querySelectorAll(".message-rail-dot.is-active").length,
    flash:
      document
        .getElementById("message-7001")
        ?.classList.contains("is-flash") ?? false,
  }));
  expect(state.active).toBe(1);
  expect(state.flash).toBe(true);
});

test("320px 隐藏消息导航轨", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await mockRailRoom(page);

  await page.goto("/rooms/1");
  await page.locator(".room-page .message-list").waitFor({ state: "visible" });
  const rail = page.locator(".message-rail");
  await rail.waitFor({ state: "attached" });
  await expect(rail).toBeHidden();
});
