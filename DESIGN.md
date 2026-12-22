---
name: Moon
description: 本地优先的多智能体协作工作台
colors:
  paper-bg: "#faf6f0"
  paper-surface: "#fffdf8"
  paper-muted: "#f7f1e7"
  ink: "#201b18"
  ink-secondary: "#6d645d"
  terracotta: "#d97757"
  ember: "#955f3b"
  paper-border: "#e7dfd4"
  night-bg: "#201b18"
  night-surface: "#262019"
  night-text: "#f0e8de"
  ember-light: "#e08b6d"
  midnight-bg: "#0c1321"
  midnight-surface: "#131e30"
  midnight-text: "#ebf2ff"
  ice-blue: "#76baff"
typography:
  display:
    fontFamily: 'Inter, "Segoe UI", "PingFang SC", "Microsoft YaHei", system-ui, sans-serif'
    fontWeight: 700
    letterSpacing: "-0.02em"
    lineHeight: 1.15
  body:
    fontFamily: 'Inter, "Segoe UI", "PingFang SC", "Microsoft YaHei", system-ui, sans-serif'
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.6
  mono:
    fontFamily: '"SFMono-Regular", "Cascadia Code", Consolas, "Liberation Mono", monospace'
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.5
rounded:
  sm: "8px"
  control: "10px"
  md: "12px"
  lg: "16px"
  pill: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
  2xl: "32px"
  3xl: "48px"
components:
  button-primary:
    backgroundColor: "{colors.ember}"
    textColor: "#ffffff"
    rounded: "{rounded.control}"
    padding: "10px 18px"
  button-primary-hover:
    backgroundColor: "{colors.terracotta}"
    textColor: "#ffffff"
    rounded: "{rounded.control}"
  button-secondary:
    backgroundColor: "{colors.paper-surface}"
    textColor: "{colors.ink}"
    rounded: "{rounded.control}"
    padding: "10px 18px"
  room-bubble-user:
    backgroundColor: "{colors.terracotta}"
    textColor: "#ffffff"
    rounded: "{rounded.lg}"
    padding: "12px 16px"
  chip:
    backgroundColor: "{colors.paper-muted}"
    textColor: "{colors.ink-secondary}"
    rounded: "{rounded.pill}"
    padding: "3px 10px"
---

# Design System: Moon

## Overview

**Creative North Star: "灯下的工作台（The Lit Workbench）"**

Moon 的视觉身份是一张在暖光下工作的桌面：白天是暖纸与赤陶印刷品般的清楚，入夜后转成暖深褐，再深夜则沉入带冷蓝光的午夜。界面不追求炫技的科技感，而是让长时间阅读对话、追踪运行、浏览任务的人保持安定，同时用赤陶或冰蓝准确指出「现在该看哪里」。

三套主题共享同一套语义 token 与布局语法，只替换色值：亮色、暗色、午夜。任何新界面（包括 GitHub Pages 官网）都继承这套世界，而不是另起一套品牌皮肤。

**Key Characteristics:**

- 暖纸 / 暖褐 / 深蓝三套语义主题，同一套 token 名。
- 低对比的发丝边框与极轻阴影；抬升只发生在浮层与 hover。
- 工具型排版：无衬线正文 + 等宽仅用于路径、时间和数据。
- 圆角克制在 8–16px，小控件用胶囊；不使用大面积玻璃拟态与渐变文字。

## Colors

三套主题由 `web/src/styles/tokens.css` 的语义变量驱动，以下给出各主题的锚点色。

### Primary

- **Terracotta / 赤陶** (`#d97757` / 暗色 `#e08b6d` / 午夜 `#76baff`)：主按钮、选中态、活跃指示与关键强调。亮色下文字用深赤陶 `#955f3b`（`ember`）保证对比度。
- **Ember / 陶褐** (`#955f3b` / 暗色 `#d97757` / 午夜 `#82caff`)：主按钮底色与强强调文字；亮色主按钮使用 `#955f3b` 而非浅赤陶，以满足白字 4.5:1。

### Neutral

- **Paper** (`#faf6f0`)：亮色主背景；**Surface** (`#fffdf8`) 用于卡片与输入框，**Muted** (`#f7f1e7`) 用于次级块。
- **Night** (`#201b18`) 与 **Night Surface** (`#262019`)：暗色主题的暖深褐底，文字 `#f0e8de`。
- **Midnight** (`#0c1321`) 与 **Midnight Surface** (`#131e30`)：午夜主题深蓝底，文字 `#ebf2ff`，强调 `#76baff`。
- **Ink** (`#201b18`) / **Ink Secondary** (`#6d645d`)：亮色正文与辅助文字；暗色对应 `#f0e8de` / `#b3a89b`；午夜对应 `#ebf2ff` / `#bdcde3`。辅助文字不得再调浅到失去 4.5:1。
- **Border** (`#e7dfd4` / `#3a322a` / `#293c56`)：发丝分隔与容器描边；更强的边框使用 `--color-border-strong`。

### Named Rules

**The One Accent Rule.** 一屏只让赤陶（或午夜冰蓝）承担一个主要行动或活跃状态，其余交互用墨色、边框和表面层级表达。

**The Lit-Paper Rule.** 亮色首屏的暖色光晕会抬高背景亮度：辅助文字使用压暗的 `#6b6158`，强调大字使用 `#8b5735`，以保证在 `#faf6f0` 与光晕叠加处仍满足正文 4.5:1、大字 3:1 的对比要求；暗色与午夜沿用各自主题 token。

## Typography

**Display / Body Fonts:** `Inter, "Segoe UI", "PingFang SC", "Microsoft YaHei", system-ui, sans-serif`；中文标题依靠高字重与紧凑行高建立气势，不引入展示衬线体。

**Label-Mono Fonts:** `"SFMono-Regular", "Cascadia Code", Consolas, "Liberation Mono", monospace`，只用于代码、文件路径、时间戳、版本号与数据读数。

### Hierarchy

- **Display**（700，应用内最大 32px；官网首屏可放大到 64–76px，行高 1.08，字距 -0.02em）：页面主张，最多三行。
- **Headline**（650–700，24–32px，1.25）：页面与区块标题。
- **Title**（600，15–16px）：卡片、列表项与分组标题。
- **Body**（400–500，14–15px，1.55–1.65）：正文；长文宽度控制在 65–75ch。
- **Label**（500–600，12–13px）：状态、标签、元信息；等宽只用于数值与路径。

## Layout

- 应用为左侧可折叠导航（约 248px）+ 主内容区；主内容最大宽度随页面而定，运行活动与看板向宽屏延展。
- 间距节奏：4 / 8 / 12 / 16 / 20 / 24 / 32 / 48px；标题上方留白大于下方。
- 响应式断点随容器收缩：窄屏下侧栏收起、卡片单列、看板横向滚动；控件触控高度不低于 40px。
- 官网采用 1240px 最大容器与 12 栏网格，首屏 5/7 分栏，移动端单列。

## Elevation & Depth

界面整体平实，靠表面色与发丝边框分层。卡片默认只有极轻的 1px 阴影；浮层、下拉与 hover 抬升使用扩散阴影。禁止零偏移的彩色光晕。

**Shadow Vocabulary**

- `--shadow-card`: `0 1px 2px rgba(32, 27, 24, 0.045)` —— 静态卡片。
- `--shadow-lift`: `0 1px 2px rgba(32, 27, 24, 0.04), 0 8px 24px rgba(32, 27, 24, 0.06)` —— hover 与下拉。
- `--shadow-float`: `0 8px 20px rgba(32, 27, 24, 0.18)` —— 浮层、弹层与窗口画框。
- `--shadow-drawer`: `-24px 0 48px rgba(32, 27, 24, 0.18)` —— 侧边抽屉。

暗色与午夜主题的阴影更深、更黑，不沿用亮色的透明度。

## Shapes

- 容器与卡片：`12px`（`--radius-md`）；较大的面板与窗口画框 `16px`（`--radius-lg`）。
- 控件：输入框、按钮 `10px`（`--radius-control`）；小标签与状态胶囊 `999px`。
- 边框一律完整描边，不用单侧粗色条装饰。
- 应用图标是 C 形月牙：一个偏心内圆切出的粗环，亮色下为白环，暗色背景下为浅色环。

## Components

- **Buttons**：主按钮陶褐底白字（暗色下亮陶底深字），次按钮透明或表面底 + 完整边框；hover 提升亮度，`focus-visible` 使用 `--focus-ring`（3px 软环）。
- **Chips / Status**：小号胶囊，浅底深字，状态色由 `--status-*-bg/fg` 提供，禁止仅靠颜色区分状态时必须带文字。
- **Cards**：`--color-surface` 底、1px 发丝边框、12px 圆角、极轻阴影；内部不再嵌套第二层卡片。
- **Room Transcript**：用户消息右对齐，智能体消息左对齐；智能体以圆形单字头像 + 名称/角色/时间呈现，主持人有「主持人」胶囊；正文 14px，时间 12px 辅助色。
- **Run Activity**：每条活动一行：图标、标题、摘要、状态；审批与工具调用使用等宽摘要展示命令或路径。
- **Theme Switch**：三档分段控件（亮色 / 暗色 / 午夜），当前项以强调色边框或填充标记，支持键盘焦点。

## Do's and Don'ts

### Do:

- **Do** 用 `--color-*` 语义 token 派生新界面，确保亮色、暗色、午夜三套主题都可读。
- **Do** 让主按钮使用 `#955f3b`（亮色）或对应主题的强强调色承载白字/深字，保证 ≥4.5:1。
- **Do** 用真实界面截图和真实版本号作为证明，演示内容明确标注。
- **Do** 在长文本保持 65–75ch 行宽，标题上方留白大于下方。
- **Do** 为所有交互提供 hover、focus-visible 与 disabled 状态，并尊重 `prefers-reduced-motion`。

### Don't:

- **Don't** 使用渐变文字、装饰性玻璃拟态或零偏移彩色光晕。
- **Don't** 用同尺寸图标 + 标题 + 正文的卡片网格作为页面骨架，也不在卡片里再套卡片。
- **Don't** 在标题上方加小号大写 eyebrow/kicker 标签，或用 emoji 充当图标。
- **Don't** 把等宽字体当作「技术感」装饰；它只属于代码、路径、时间与数据。
- **Don't** 为官网另造一套配色或字体而偏离应用本体。
