# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

在本地同时驱动多个编码智能体的开发者与独立构建者。他们在自己的机器上管理多个项目、多个智能体与多个长期运行的任务，需要在一个窗口里看清谁在做什么、做到哪一步，而不把代码或上下文交给云端托管平台。

## Product Purpose

Moon 是一个本地优先的多智能体协作工作台。它把智能体、房间、任务与会话组织成一套可观察的工作流：在房间里 `@智能体` 即可协作，也可以让主持人智能体拆解、指派、收集与评审任务。所有数据只保存在本机，模型能力由用户自己配置或登录的 CLI / ACP / Moder Core 提供。成功意味着用户能把一项真实工作交给房间，并随时看清运行、工具调用、审批与产出。

## Positioning

区别于云端托管式多智能体平台，Moon 以 Tauri 2 桌面应用 + 同进程 Rust 后端运行，数据默认落在 `~/.moon`；区别于单一 CLI 聊天窗口，它把「房间协作 + 任务看板 + 多 harness 会话 + 运行观测」放进同一个本地工作台，并内置可离线分发的 Moder Core 运行时。

## Operating Context

- 桌面端：Windows 10/11 x64、macOS 11+（Apple Silicon / Intel）、Linux x64。
- 典型工作流：配置智能体（人设、harness、模型、工作区）→ 创建房间并绑定目录 → `@智能体` 或交给主持人编排 → 在任务看板与运行记录中跟踪结果。
- 模型接入：用户自行安装并登录 `zcode`、`codex`，或登记兼容 ACP 的本地 CLI；内置 Moder Core 需用户提供模型供应商配置。Moon 不内置模型额度。
- 评估场景：访客从 README 或 Release 进入 GitHub Pages，在数秒内理解产品是什么、是否适合自己的平台、如何下载并开始。

## Capabilities and Constraints

- 房间协作：`@智能体` 触发运行，WebSocket 流式回复，同房间严格串行。
- 自动编排：主持人按「分解 → 指派 → 收集 → 评审」推进，支持暂停、恢复与最大轮次。
- 房间讨论：2–5 名成员多轮发言、引用、投票并给出裁决。
- 多 harness：内置 Moder Core（Windows x64 / Linux x64 / macOS arm64）、`zcode`、`codex`、`fake`，以及自定义 ACP。
- 任务看板、智能体会话、本地工作区与文件预览、运行活动 / 用量 / 工具调用记录。
- 三套主题：亮色、暗色、午夜；命令面板、可折叠侧栏、响应式布局。
- 安装包由 GitHub Releases 分发；应用内自动更新使用 Minisign 签名与 `latest.json`。
- 版本号以 `package.json` 与 `desktop/src-tauri/tauri.conf.json` 为准，当前为 `0.2.8`。

## Brand Commitments

- 产品名只写 **Moon**（中文语境同样保留 Moon）。
- 主题世界与桌面应用一致：亮色暖纸底 `#faf6f0` + 赤陶 `#d97757`/`#955f3b`，暗色暖深褐 `#201b18` + `#e08b6d`，午夜深蓝 `#0c1321` + `#76baff`。
- 界面语言克制、清晰、工具感强；中文为主，保留必要的英文技术术语。
- 字体栈沿用 `Inter, "Segoe UI", "PingFang SC", "Microsoft YaHei", system-ui, sans-serif` 与等宽 `SFMono-Regular, "Cascadia Code", Consolas, monospace`。

## Evidence on Hand

- 真实渲染基线截图（1280×900）：`web/e2e/visual/baseline/room-{light,dark,midnight}-wide.png`、`agents-*-wide.png`、`tasks-*-wide.png`、`settings-*-wide.png`、`usage-*-wide.png`、`inbox-*-wide.png`、`direct-chat-*-wide.png`。截图中的智能体与对话为演示数据。
- 桌面图标：`desktop/src-tauri/icons/icon.png`、`128x128.png`、`icon.ico`、`icon.icns`。
- 设计 tokens：`web/src/styles/tokens.css`；产品说明：`README.md`、`README.zh-CN.md`。
- 最新发布页：`https://github.com/fishlikewater/moon/releases/latest`；更新清单：`https://github.com/fishlikewater/moon/releases/latest/download/latest.json`。
- 没有可引用的真实客户评价、用户数、性能基准或价格信息；页面不得编造。

## Product Principles

1. **本地优先**：数据与运行都在用户机器上，页面也应把这一点作为核心承诺讲清楚。
2. **可观察的协作**：展示真实界面与运行过程，而不是只列抽象功能。
3. **一个窗口收束**：房间、任务、智能体、运行记录之间彼此连通，而非孤立工具。
4. **自己选择模型**：不绑定单一模型供应商，harness 可替换。
5. **克制而可靠**：界面服务于工作，动效与装饰不遮蔽内容与下载入口。

## Accessibility & Inclusion

- 页面须支持键盘操作与清晰的 `:focus-visible` 焦点样式，语义化标题层级与地标。
- 正文与控件对比度不低于 4.5:1，大号文字不低于 3:1；主题切换不能破坏可读性。
- 尊重 `prefers-reduced-motion`，关键内容在无 JavaScript 时仍可阅读，下载入口始终可用。
