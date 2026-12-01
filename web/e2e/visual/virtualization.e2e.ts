import { expect, test, type WebSocketRoute } from "@playwright/test";
import { installApiMocks } from "./apiMocks";
import { FIXED_NOW } from "./matrix";

const TOTAL = 2000;

/** 2000 条同房间消息：跨越两天，覆盖日期行与虚拟窗口。 */
const messages = Array.from({ length: TOTAL }, (_, index) => {
  const seq = index + 1;
  const isUser = seq % 3 === 0;
  return {
    id: seq,
    roomId: 20,
    seq,
    senderType: isUser ? "user" : "agent",
    senderAgentId: isUser ? null : 2,
    status: "final",
    kind: "reply",
    runId: null,
    content: `第 ${seq} 条虚拟化消息`,
    taskId: null,
    createdAt: FIXED_NOW - (TOTAL - seq) * 60_000,
  };
});

test("2000 条消息窗口化、可滚动到首尾且仍贴底", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });

  // 固定时间，避免日期分隔随真实时钟变化。
  await page.addInitScript((fixedNow) => {
    const RealDate = Date;
    const FixedDate = new Proxy(RealDate, {
      construct(target, args) {
        return args.length === 0
          ? new target(fixedNow)
          : Reflect.construct(target, args);
      },
      get(target, property, receiver) {
        if (property === "now") {
          return () => fixedNow;
        }
        return Reflect.get(target, property, receiver);
      },
    });
    window.Date = FixedDate;
  }, FIXED_NOW);

  const mocks = await installApiMocks(page);
  // 后注册的同路径路由优先，用 2000 条消息覆盖视觉基线夹具。
  await page.route("**/api/rooms/20/messages", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(messages),
    }),
  );
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/chat/room/20");
  await page.locator(".message-list.is-virtual").waitFor({ state: "visible" });

  // 实际挂载远小于总行数，但总高度按全部行铺开。
  const mounted = await page.locator(".message-list .msg").count();
  expect(mounted).toBeGreaterThan(0);
  expect(mounted).toBeLessThan(100);
  const virtualHeight = await page
    .locator(".chat-virtual")
    .evaluate((element) => (element as HTMLElement).offsetHeight);
  expect(virtualHeight).toBeGreaterThan(10_000);

  // 首屏仍贴底：最后一条消息可见，且没有「回到最新」。
  await expect(page.locator("#message-2000")).toBeVisible();
  await expect(
    page.getByRole("button", { name: /回到最新/ }),
  ).toHaveCount(0);

  // 滚到顶部：第一条消息进入窗口，出现「回到最新」。
  await page.locator(".message-list").evaluate((element) => {
    // 先表达用户滚动意图（真实滚轮/触控会产生同样事件），再滚到顶部。
    element.dispatchEvent(
      new WheelEvent("wheel", { deltaY: -1000, bubbles: true }),
    );
    element.scrollTop = 0;
  });
  await expect(page.locator("#message-1")).toBeVisible();
  await expect(page.locator("#message-2000")).toHaveCount(0);

  // 点击「回到最新」恢复贴底。
  await page.getByRole("button", { name: /回到最新/ }).click();
  await expect(page.locator("#message-2000")).toBeVisible();
  await expect(page.locator("#message-1")).toHaveCount(0);

  expect(mocks.unhandled).toEqual([]);
});

test("2000 条消息流式增量保持窗口化、贴底与预算", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });

  // 固定时间，避免日期分隔随真实时钟变化。
  await page.addInitScript((fixedNow) => {
    const RealDate = Date;
    const FixedDate = new Proxy(RealDate, {
      construct(target, args) {
        return args.length === 0
          ? new target(fixedNow)
          : Reflect.construct(target, args);
      },
      get(target, property, receiver) {
        if (property === "now") {
          return () => fixedNow;
        }
        return Reflect.get(target, property, receiver);
      },
    });
    window.Date = FixedDate;
  }, FIXED_NOW);

  const mocks = await installApiMocks(page);
  // 后注册的同路径路由优先，用 2000 条消息覆盖视觉基线夹具。
  await page.route("**/api/rooms/20/messages", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(messages),
    }),
  );
  let serverSocket: WebSocketRoute | undefined;
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    serverSocket = socket;
    socket.onMessage(() => {});
  });

  await page.goto("/chat/room/20");
  await page.locator(".message-list.is-virtual").waitFor({ state: "visible" });
  expect(serverSocket).toBeDefined();

  const mountedCount = () => page.locator(".message-list .msg").count();
  // 初始窗口化边界；流式期间每 50 次增量再采样一次。
  expect(await mountedCount()).toBeLessThan(100);

  const startedAt = Date.now();
  serverSocket!.send(
    JSON.stringify({
      type: "message_started",
      roomId: 20,
      runId: 9001,
      message: {
        id: 2001,
        roomId: 20,
        seq: 2001,
        senderType: "agent",
        senderAgentId: 2,
        status: "streaming",
        kind: "reply",
        runId: 9001,
        content: "",
        taskId: null,
        createdAt: FIXED_NOW,
      },
      epoch: 1,
      seq: 1,
    }),
  );

  let expected = "";
  for (let index = 0; index < 300; index += 1) {
    const chunk = `片段${index}；`;
    expected += chunk;
    serverSocket!.send(
      JSON.stringify({
        type: "message_delta",
        roomId: 20,
        messageId: 2001,
        text: chunk,
        epoch: 1,
        seq: index + 2,
      }),
    );
    if ((index + 1) % 50 === 0) {
      await expect(page.locator("#message-2001")).toContainText(chunk);
      expect(await mountedCount()).toBeLessThan(100);
    }
  }

  await expect(page.locator("#message-2001 .msg-content")).toHaveText(expected);
  // 300 次增量从首帧到正文落地的墙上时间预算；结构断言才是主判据。
  expect(Date.now() - startedAt).toBeLessThan(5000);

  // 贴底必须由几何位置证明：末行底边贴合列表视口底部（内边距 12px 左右），
  // 仅靠 toBeVisible 无法排除 overscan 挂载但已滚出视口的回归。
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const list = document.querySelector(".message-list");
          const row = document.getElementById("message-2001");
          if (list === null || row === null) {
            return false;
          }
          const gap =
            list.getBoundingClientRect().bottom -
            row.getBoundingClientRect().bottom;
          return gap >= -1 && gap <= 24;
        }),
      { timeout: 3000 },
    )
    .toBe(true);

  await expect(page.locator("#message-2000")).toBeVisible();
  await expect(page.locator("#message-2001")).toBeVisible();
  await expect(page.getByRole("button", { name: /回到最新/ })).toHaveCount(0);
  // 窗口化未因流式增长退化：首条消息不进入 DOM。
  await expect(page.locator("#message-1")).toHaveCount(0);
  await expect(page.locator(".message-list.is-virtual")).toBeVisible();
  expect(mocks.unhandled).toEqual([]);
});
