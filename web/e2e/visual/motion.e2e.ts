import { expect, test, type WebSocketRoute } from "@playwright/test";
import type { Message } from "@moon/shared";
import { installApiMocks } from "./apiMocks";
import { FIXED_NOW } from "./matrix";

function runMessage(id: number, status: Message["status"]): Message {
  return {
    id,
    roomId: 20,
    seq: 9000 + id,
    senderType: "agent",
    senderAgentId: 2,
    status,
    kind: "reply",
    runId: 501,
    content: "",
    taskId: null,
    createdAt: FIXED_NOW,
  };
}

test("发送槽位动画生效并在减少动效下停用", async ({ page }) => {
  const mocks = await installApiMocks(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/chat/room/20");
  const button = page.locator(".composer-send").first();
  await button.waitFor({ state: "visible" });

  await page.emulateMedia({ reducedMotion: "no-preference" });
  const normal = await button.evaluate((element) => {
    const style = getComputedStyle(element);
    return {
      name: style.animationName,
      duration: style.animationDuration,
    };
  });
  expect(normal.name).toBe("composer-slot-in");
  expect(normal.duration).not.toBe("0.01ms");

  await page.emulateMedia({ reducedMotion: "reduce" });
  const reduced = await button.evaluate(
    (element) => getComputedStyle(element).animationDuration,
  );
  expect(parseFloat(reduced)).toBeLessThanOrEqual(0.0001);
  expect(mocks.unhandled).toEqual([]);
});

test("发送与停止切换时进入动画重播", async ({ page }) => {
  const mocks = await installApiMocks(page);
  await page.route("**/api/rooms/20/runs/501/changes", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        availability: "unavailable",
        reason: "视觉基线不生成改动",
        before: null,
        after: null,
        files: [],
      }),
    }),
  );
  let serverSocket: WebSocketRoute | undefined;
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    serverSocket = socket;
    socket.onMessage(() => {});
  });

  await page.goto("/chat/room/20");
  const send = page.locator(".composer-send").first();
  await send.waitFor({ state: "visible" });
  await expect.poll(() => serverSocket !== undefined).toBe(true);

  await page.emulateMedia({ reducedMotion: "no-preference" });
  serverSocket!.send(
    JSON.stringify({
      type: "run_started",
      roomId: 20,
      runId: 501,
      agentId: 2,
      messageId: 9901,
      message: runMessage(9901, "streaming"),
      epoch: 1,
      seq: 1,
    }),
  );

  const stop = page.locator(".composer-send.composer-stop");
  await stop.waitFor({ state: "visible" });
  expect(
    await stop.evaluate((element) => getComputedStyle(element).animationName),
  ).toBe("composer-stop-in");

  serverSocket!.send(
    JSON.stringify({
      type: "message_final",
      roomId: 20,
      message: runMessage(9901, "final"),
      epoch: 1,
      seq: 2,
    }),
  );

  const back = page.locator(".composer-send:not(.composer-stop)");
  await back.waitFor({ state: "visible" });
  expect(
    await back.evaluate((element) => getComputedStyle(element).animationName),
  ).toBe("composer-slot-in");
  expect(mocks.unhandled).toEqual([]);
});

test("内容宽度变化使用 max-width 过渡", async ({ page }) => {
  const mocks = await installApiMocks(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/chat/room/20");
  const panel = page.locator(".chat-panel").first();
  await panel.waitFor({ state: "visible" });

  const transition = await panel.evaluate(
    (element) => getComputedStyle(element).transitionProperty,
  );
  expect(transition).toContain("max-width");
  expect(mocks.unhandled).toEqual([]);
});
