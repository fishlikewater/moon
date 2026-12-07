import { expect, test } from "@playwright/test";
import { installApiMocks } from "./apiMocks";

async function mockEmptyOnboarding(page: import("@playwright/test").Page) {
  await page.route("**/api/onboarding/status", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        providers: 0,
        agents: 0,
        rooms: 0,
        userMessages: 0,
        firstRoomId: null,
      }),
    }),
  );
}

test("首次使用清单显示四步并可隐藏", async ({ page }) => {
  const mocks = await installApiMocks(page);
  await mockEmptyOnboarding(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/agents");
  const heading = page.getByRole("heading", { name: "开始使用 Moon" });
  await expect(heading).toBeVisible();
  await expect(page.getByText("0/4")).toBeVisible();
  for (const title of ["配置模型", "创建智能体", "创建房间", "发出第一条消息"]) {
    await expect(page.getByText(title, { exact: true }).first()).toBeVisible();
  }

  await page.getByRole("button", { name: "隐藏引导" }).click();
  await expect(heading).toHaveCount(0);
  expect(
    await page.evaluate(() =>
      window.localStorage.getItem("moon.gettingStarted.dismissed"),
    ),
  ).toBe("1");

  await page.reload();
  await expect(page.getByRole("heading", { name: "智能体" })).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "开始使用 Moon" }),
  ).toHaveCount(0);
  expect(mocks.unhandled).toEqual([]);
});

test("320px 下首次使用清单不横向溢出", async ({ page }) => {
  const mocks = await installApiMocks(page);
  await mockEmptyOnboarding(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });
  await page.setViewportSize({ width: 320, height: 800 });

  await page.goto("/agents");
  await expect(
    page.getByRole("heading", { name: "开始使用 Moon" }),
  ).toBeVisible();
  const overflow = await page.evaluate(
    () =>
      document.documentElement.scrollWidth -
      document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);
  expect(mocks.unhandled).toEqual([]);
});

test("创建示例房间后进入房间页", async ({ page }) => {
  const mocks = await installApiMocks(page);
  await mockEmptyOnboarding(page);
  await page.route("**/api/onboarding/sample-room", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        id: 1,
        name: "示例房间",
        workspaceDir: "C:/visual/sample",
        workspaceDirs: ["C:/visual/sample"],
        moderatorAgentId: 1,
        memberIds: [1],
        noMentionMode: "moderator",
        discussionMaxRounds: 5,
        permissionMode: "auto",
        createdAt: 1,
        archivedAt: null,
        lastActivityAt: null,
        roomType: "group",
      }),
    }),
  );
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/agents");
  await page.getByRole("button", { name: "创建示例房间" }).click();

  await page.waitForURL("**/rooms/1");
  await expect(page.locator(".room-page")).toBeVisible();
  expect(mocks.unhandled).toEqual([]);
});
