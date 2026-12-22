---
version: 1
slug: "site-index-html"
primary_target: "site/index.html"
related_targets: []
---

# GitHub Pages — Moon 官网

- Scope: `site/` 静态站点（首页）与 `scripts/build-pages.mjs` 版本注入。
- Mode: Persuade
- Audience: 从 README / Release 来到的开发者与独立构建者，先判断「这是什么、是否本地、我的平台怎么装」。
- Job: 在首屏理解 Moon 是本地优先的多智能体协作工作台，看见真实界面，并把对应平台的安装包下载下来。
- Proof: 真实 1280×900 应用截图（房间 / 智能体 / 任务）、三套真实主题、`package.json` 版本、Release 资产直链、内置 Moder Core 0.1.1。
- Constraints: 静态 HTML/CSS/JS，无构建依赖，无外部字体/CDN；GitHub Pages 子路径部署；下载链接可无 JS 工作；不编造用户量、评价、基准或价格。

## Direction contract

- **THESIS:** 这不是一张功能清单式的 AI 落地页，而是一张「被打亮的工作台」：游客第一眼看到真实 Moon 房间正在推进交付，并且能亲手把整页与这扇真实窗口在 Moon 自带的三套主题之间换幕。
- **OWN-WORLD:** 沿用 Moon 自身的视觉世界——暖纸 `#faf6f0`、陶褐与赤陶 `#d97757/#955f3b`、暗色 `#201b18/#e08b6d`、午夜 `#0c1321/#76baff`；C 形月牙标记；等宽只用于路径、时间与数据；发丝分隔线、应用同款胶囊标签与 12–16px 圆角；真实截图装进窗口画框；无卡片网格、无玻璃拟态、无渐变文字。
- **STORY:** 游客先读懂「本地优先的多智能体协作工作台」，再看到一次交付如何从房间里的 `@` 提及走到主持人的拆解、助手的执行、审查员的把关与任务看板；随后相信数据留在 `~/.moon`、模型由自己选择、Moder Core 随安装包提供；最后按自己的平台下载安装包。
- **FIRST VIEWPORT:** 1440×900：顶栏是 Moon 月牙标记、四个锚点、三主题切换与 GitHub 链接；左侧 5 栏为 64–76px 的三行中文大标题、一段说明、随系统识别的主按钮「下载 Moon」与次按钮「查看发布记录」，下附版本 / 平台 / 许可证元信息；右侧 7 栏为真实 Moon 房间截图窗口，底下是主题名与三档切换，窗口背后有细线月轨几何弧；点击主题即整页换色、截图同步换幕。
- **FORM:** 表面结构抽签第 3 号（七项候选中按共鸣排序），「暮色控制台 / 三光舞台」：真实窗口首屏 + 贯穿全页的三主题换幕 + 一次完整交付的运行轨迹；七项列表位置 #3；seed:75b0d7b76e96b005
- **FINISH:** "unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance"

## Open decisions

- 交互式决策页在本自动化会话中未实际等待人工选择，采用抽签首位结构实现。
- GitHub Pages 需仓库 Settings → Pages 使用 GitHub Actions；工作流中尝试启用但以仓库实际设置为准。
