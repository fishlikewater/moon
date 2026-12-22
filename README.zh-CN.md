# Moon

[English](README.md) | 简体中文

Moon 是一个**本地优先的多智能体协作工作台**。创建智能体与房间，用 `@名称` 让智能体在房间工作目录中执行任务；也可以把工作交给主持人智能体，由它完成分解、指派、收集与评审。

Moon 以 **Tauri 2 桌面应用 + 同进程 Rust 后端**运行，所有数据只保存在本机。

[![CI](https://github.com/fishlikewater/moon/actions/workflows/ci.yml/badge.svg)](https://github.com/fishlikewater/moon/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

## 核心能力

- **房间协作**：`@智能体` 触发运行，回复通过 WebSocket 流式呈现。同一房间严格串行，多个提及按顺序执行。支持 Markdown、回复引用、表情反应、成员筛选与运行中状态。
- **自动编排**：为任务绑定房间后启动编排。主持人按「分解 → 指派 → 收集 → 评审」推进，收敛后进入待验收，并支持暂停、恢复、最大轮次与完整时间线。
- **房间讨论**：主持人组织 2–5 名成员按轮次发言、互相引用与投票，达到轮数或发言上限后给出裁决。
- **多 harness**：内置 Moder Core（随安装包提供 Windows x64、Linux x64 与 macOS arm64 运行时）、`zcode`、`codex` 与 `fake`（本地测试）。任何实现 [Agent Client Protocol](https://agentclientprotocol.com/) 的本地 CLI 都可以登记为 `acp` harness，并探测模型、会话模式与思考等级。
- **智能体与会话**：智能体绑定人设、harness、模型与工作区。会话按「房间 + 智能体」隔离，可复用、归档、删除，并提供跨房间总览。
- **任务管理**：跨房间任务看板、状态流转、定时启动、取消终态与运行记录。
- **本地工作区**：房间可绑定多个目录，每个智能体拥有独立工作区。文件面板可浏览、预览与下载产出，附件与图片随消息保存。
- **运行可观测**：每次运行记录模型、耗时、token 用量、工具调用与实时活动，并提供运行详情与历史记录。
- **桌面体验**：亮/暗主题、命令面板、可折叠侧栏与响应式布局。

## 环境要求

- **Windows 10/11 x64**，带 WebView2（当前 Windows 版本已内置），用于预构建安装包。
- **macOS 11+**，Apple Silicon（`aarch64`）或 Intel（`x86_64`）。
- **Linux x64**，需要 WebKitGTK 4.1（`libwebkit2gtk-4.1`）、`libayatana-appindicator3` 与 `librsvg2`；Ubuntu 22.04+ / Debian 12+。
- 从源码构建需要 Node.js >= 20.19、npm >= 10 与 Rust stable。

## 安装

从 [Releases](https://github.com/fishlikewater/moon/releases) 下载对应平台的最新安装包：

- Windows：`Moon_*_x64-setup.exe`
- macOS：`Moon_*_aarch64.dmg`（Apple Silicon）或 `Moon_*_x64.dmg`（Intel）
- Linux：`Moon_*.AppImage` 或 `Moon_*.deb`

macOS 产物如果没有 Developer ID 签名，首次打开会被 Gatekeeper 拦截：右键应用选择「打开」，或执行 `xattr -cr /Applications/Moon.app`。CI 使用的签名 Secrets 见 [`docs/release-signing.md`](docs/release-signing.md)。

Moon 不内置模型额度。请先安装并登录至少一个受支持的 CLI（`zcode`、`codex`），或在应用内登记兼容 ACP 的 CLI。

应用数据保存在用户主目录的 `~/.moon`。从旧版本升级时，首次启动会自动把 `moon.db` 与会话存储从旧位置（`%LOCALAPPDATA%\com.moon.workbench`）迁移过来；若迁移无法完成，Moon 会阻断启动并给出手动迁移指引，绝不以空数据静默启动。

Moon 启动后会从 GitHub Releases 静默检查更新，并以非阻断提示告知；可在「设置 → 软件更新」手动检查、下载并重启到新版本。更新包使用 Minisign 签名；签名私钥丢失后，已安装的旧版本只能重新安装。

## 快速开始

1. 创建智能体，选择 harness、模型、人设与工作区。
2. 创建房间，添加成员，并绑定它们需要工作的目录。
3. 用 `@名称` 提及智能体并说明需求；或把房间切换为主持人模式，让主持人规划并分派工作。

## 配置

大部分选项在**设置页**（`/settings`）中调整：默认权限模式、讨论轮数、上下文预算与压缩、附件限制、运行时长、主题以及 harness 可执行文件路径。

从源码运行或高级场景可使用以下环境变量：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `MOON_RUN_TIMEOUT_SECS` | `1800` | 单次运行上限；`0` 表示不限制。设置页保存的值优先。 |
| `MOON_ZCODE_TRANSPORT` | `app-server` | zcode 传输方式；设为 `cli` 时回退到 CLI。 |
| `MOON_ACP_REGISTRY_URL` | 官方目录 | 覆盖 ACP 注册表地址。 |
| `MOON_FRAME_RECORD_DIR` | 未设置 | 录制 harness 协议帧的目录；未设置时不录制。 |
| `MOON_FAKE_HARNESS` | 未设置 | 仅桌面端；设为 `1` 时让 fake 智能体走内置 fake 适配器。 |

### 人工审批

房间权限模式为 `auto` 时，zcode app-server 与 ACP 智能体在执行需要授权的工具前会暂停运行，并在房间输入区上方显示审批卡片：工具与风险、可选项、剩余时间。选择后运行继续；超时（默认 300 秒）、取消或运行结束一律按拒绝处理，拒绝原因会回写给 harness。

- `plan` 自动拒绝有副作用的工具，`full` 自动允许，两者都不显示卡片。
- 等待审批的时间不计入运行总时长上限。
- 待审批只存在内存：服务重启或运行结束后失效。`GET /api/rooms/{id}/runs/{run_id}/interactions` 查询，`POST` 同一路径提交 `{interactionId, action: "select" | "cancel", optionId}`；未知或已处理的交互返回 409。
- codex 不参与审批（能力声明 `interactiveApproval: false`）。

### 协议帧录制与回放

录制默认关闭。把 `MOON_FRAME_RECORD_DIR` 指向一个目录后，ACP（探测与运行）、zcode app-server 与 codex 的每次运行都会在该目录写出 UTF-8 NDJSON 帧。每行格式为 `{"seq":<n>,"dir":"out"|"in","frame":{...}}`：`out` 是 Moon → harness，`in` 是 harness → Moon。录制是纯旁路，写文件失败只记调试日志，不改变任何运行结果。

`moon-replay` 可以把夹具当作 harness 回放，因此协议测试不再依赖 Node 或真实 CLI：

```bash
cargo run --manifest-path server-rs/Cargo.toml --bin moon-replay -- \
  --fixture server-rs/tests/fixtures/frames/acp-basic.jsonl --protocol acp
```

也支持 `MOON_REPLAY_FIXTURE` 与 `MOON_REPLAY_PROTOCOL`。`acp`/`zcode` 模式按 method 应答 stdin 请求、回放录制的通知并替换响应 id；`codex` 模式把录制的 stdout 事件原样输出。夹具位于 `server-rs/tests/fixtures/frames/`，其中 `real-zcode-basic.jsonl` 来自一次真实 zcode app-server 运行，已清除凭据、供应商端点与本机路径。

重新生成协议夹具，或采集新的真实夹具：

```bash
cargo test -j 2 --manifest-path server-rs/Cargo.toml --test frame_recording -- --ignored write_protocol_fixtures
cargo test -j 2 --manifest-path server-rs/Cargo.toml --test real_frame_capture -- --ignored --nocapture
```

真实采集需要已登录且额度可用的 zcode 或 codex CLI，使用临时工作区与固定短提示词。

### 本机访问令牌

接口只监听回环地址，但每个请求仍需携带本机访问令牌。启动时 Moon 会把实际端口与随机令牌写入数据目录下的 `endpoint.json`（桌面端是 `~/.moon`，源码开发态是仓库下的 `data/`）。桌面端把令牌注入页面，Vite 开发代理会为 `/api` 请求自动附加，因此 `npm run dev` 无需手工配置。在应用之外直接调用接口必须带 `Authorization: Bearer <令牌>`；`/api/health` 保持公开，WebSocket 升级使用 `POST /api/ws-ticket` 发放的一次性票据。

## 开发

```bash
npm install

npm run dev          # 浏览器界面（HMR），API 在 :3000，Vite 在 :5173
npm run desktop:dev  # 构建前端并启动 Tauri 窗口
npm run desktop:build # 生成当前平台安装包（NSIS / dmg / AppImage+deb）
npm test             # 构建 shared + web 测试
npm run test:rust    # Rust 测试
```

安装包输出到 `desktop/src-tauri/target/release/bundle/` 下（Windows `nsis/`、macOS `dmg/`、Linux `appimage/` 与 `deb/`）。

## 贡献

欢迎提交 Issue 与 Pull Request。行为变更请附带测试，并在提交前运行 `npm test` 与 `npm run test:rust`。

## 许可证

[Apache License 2.0](LICENSE)
