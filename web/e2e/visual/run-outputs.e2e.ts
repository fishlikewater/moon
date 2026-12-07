import { expect, test } from "@playwright/test";
import type { Message, RunChanges } from "@moon/shared";
import { installApiMocks } from "./apiMocks";
import { FIXTURES } from "./fixtures";
import { FIXED_NOW } from "./matrix";

const runMessage: Message = {
  id: 9902,
  roomId: 1,
  seq: 902,
  senderType: "agent",
  senderAgentId: 2,
  status: "final",
  kind: "reply",
  runId: 77,
  taskId: null,
  content: "已完成本轮修改。",
  createdAt: FIXED_NOW - 30_000,
};

const runChanges: RunChanges = {
  availability: "available",
  reason: null,
  before: "before-sha",
  after: "after-sha",
  files: [
    {
      path: "src/out.ts",
      status: "A",
      insertions: 1,
      deletions: 0,
      binary: false,
      size: 12,
    },
  ],
};

test("320px 完成回复显示产出卡并可预览文本", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await installApiMocks(page);
  await page.route("**/api/rooms/1/messages", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify([...FIXTURES.messagesByRoom[1], runMessage]),
    });
  });
  await page.route("**/api/rooms/1/runs/77/changes", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(runChanges),
    });
  });
  await page.route(
    "**/api/rooms/1/runs/77/outputs/download**",
    async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "text/plain; charset=utf-8",
        body: "运行产出文本",
      });
    },
  );
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/rooms/1");
  await page.locator(".room-page .message-list").waitFor({ state: "visible" });
  await page.locator(".run-outputs").waitFor({ state: "visible" });
  await expect(page.locator(".run-outputs-count")).toHaveText("1 个文件");

  await page.locator(".run-outputs-file").first().click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText("运行产出文本")).toBeVisible();

  const layout = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));

  expect(layout.scrollWidth).toBeLessThanOrEqual(layout.innerWidth);
});
