# GitHub Pages 官网

官网是 `site/` 下的纯静态站点（HTML / CSS / JS，无外部字体与 CDN），构建时由
`scripts/build-pages.mjs` 把 `package.json` 的版本号、GitHub Release 与各平台安装包
直链注入页面，输出到 `site-dist/`。

## 本地构建与预览

```bash
npm run test:pages
npm run build:pages
python -m http.server 4173 --directory site-dist
```

打开 <http://localhost:4173/>。主题切换、系统平台识别与下载按钮会使用构建后的真实链接。

## 发布流程

`.github/workflows/release.yml` 的 `pages` job 依赖 `publish`：

- 推送 `v*` 标签时，先发布 GitHub Release，再把官网部署到 GitHub Pages。
- 手动触发 Release 工作流且 `dry_run=false` 时同样部署；`dry_run=true`（默认）只构建、不发布也不部署。
- 页面里的下载按钮指向当前 tag 的 Release 资产，例如
  `releases/download/v0.2.8/Moon_0.2.8_x64-setup.exe`；更新清单指向
  `releases/latest/download/latest.json`。

## 首次启用

仓库需要一次性把 Pages 来源设为 **GitHub Actions**：

1. 打开仓库 **Settings → Pages**。
2. 在 **Build and deployment → Source** 选择 **GitHub Actions**。
3. 重新运行一次 Release 工作流（或推送下一个 `v*` 标签）。

`actions/configure-pages` 的自动启用选项需要额外 PAT，默认的 `GITHUB_TOKEN` 无法
代替这一步。站点默认地址为 <https://fishlikewater.github.io/moon/>；如以后绑定自定义域名，
可在仓库变量或环境里设置 `MOON_PAGES_URL` 覆盖 canonical、Open Graph 与 sitemap 地址。

## 内容维护

- 页面文案与结构：`site/index.html`、`site/styles.css`、`site/app.js`。
- 真实界面截图：`site/assets/` 下 `room-*`（首屏）、`board-*`（任务看板）与
  `agents-*`（主题卡片），来自 `web/e2e/visual/baseline/` 的 1280×900 基线截图。
  更新界面后可按相同裁剪区域重新导出，保持三种主题成组更新。
- 占位符由 `scripts/build-pages.mjs` 统一替换；出现未知占位符时构建会直接失败。
- 内置 `Moder Core` 版本从 `server-rs/resources/moder-NOTICE.md` 自动读取，升级运行核后无需手改官网。
- 产品与设计依据见根目录 `PRODUCT.md` 与 `DESIGN.md`。
