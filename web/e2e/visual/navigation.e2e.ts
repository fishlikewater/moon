import { expect, test, type Page } from "@playwright/test";
import { installApiMocks } from "./apiMocks";

async function openWorkbench(page: Page, width: number, height: number, path: string) {
  await page.setViewportSize({ width, height });
  await installApiMocks(page);
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });
  await page.goto(path);
}

test("短窗口键盘展开次组，只滚动中间列表，折叠后十个页面可聚焦", async ({ page }) => {
  await openWorkbench(page, 1280, 600, "/usage");
  const sidebar = page.getByRole("complementary", { name: "主导航侧栏" });
  const current = sidebar.getByRole("link", { name: "用量" });
  await expect(current).toHaveAttribute("aria-current", "page");
  const settings = sidebar.getByRole("link", { name: "设置" });
  await expect(settings).toBeInViewport();
  const group = sidebar.getByRole("button", { name: "模型与接入" });
  await group.press("Enter");
  await page.keyboard.press("Tab");
  await expect(sidebar.getByRole("link", { name: "模型" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(sidebar.getByRole("link", { name: "Harness" })).toBeInViewport();
  expect(await sidebar.locator(".app-sidebar-scroll").evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  await expect(settings).toBeInViewport();
  await expect(sidebar.getByRole("link", { name: /收件箱/ })).toBeInViewport();
  const collapse = sidebar.getByRole("button", { name: "折叠侧栏" });
  await collapse.press("Space");
  const links = sidebar.getByRole("link");
  await expect(links).toHaveCount(10);
  for (const link of await links.all()) {
    await page.keyboard.press("Tab");
    await expect(link).toBeFocused();
    await expect(link).toHaveAccessibleName(/\S/);
  }
});

test("午夜蓝同步设置与顶栏，刷新后保留，跟随系统实时生效", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await openWorkbench(page, 1280, 900, "/settings");
  const root = page.locator("html");
  const choices = page.getByRole("group", { name: "主题", exact: true });
  const midnight = choices.getByRole("button", { name: "午夜蓝" });
  await midnight.click();
  await expect(root).toHaveAttribute("data-theme", "midnight");
  await page.reload();
  await expect(midnight).toHaveAttribute("aria-pressed", "true");
  await expect(root).toHaveCSS("color-scheme", "dark");
  await expect(page.locator('meta[name="theme-color"]')).toHaveAttribute("content", "#0c1321");
  await page.getByRole("button", { name: "切换为亮色主题" }).click();
  await expect(choices.getByRole("button", { name: "亮色" })).toHaveAttribute("aria-pressed", "true");
  await choices.getByRole("button", { name: "跟随系统" }).click();
  await page.emulateMedia({ colorScheme: "dark" });
  await expect(root).toHaveAttribute("data-theme", "dark");
  await page.getByRole("button", { name: "切换为午夜蓝主题" }).click();
  await page.emulateMedia({ colorScheme: "light" });
  await expect(midnight).toHaveAttribute("aria-pressed", "true");
  await expect(root).toHaveAttribute("data-theme", "midnight");
});

for (const width of [320, 360, 420]) {
  test(`${width}px 抽屉使用键盘打开记录页，导航后关闭`, async ({ page }) => {
    await openWorkbench(page, width, 900, "/agents");
    const open = page.getByRole("button", { name: "打开导航" });
    await open.press("Enter");
    const drawer = page.getByRole("complementary", { name: "导航抽屉" });
    const group = drawer.getByRole("button", { name: "自动化与记录" });
    await expect(group).toHaveAttribute("aria-expanded", "false");
    await group.press("Space");
    const usage = drawer.getByRole("link", { name: "用量" });
    await expect(usage).toBeInViewport({ ratio: 1 });
    await usage.press("Enter");
    await expect(page).toHaveURL(/\/usage$/);
    await expect(drawer).toBeHidden();
    await open.press("Enter");
    await expect(usage).toHaveAttribute("aria-current", "page");
    await page.keyboard.press("Escape");
    await expect(open).toBeFocused();
  });
}
