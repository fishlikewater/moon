// @vitest-environment node
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const stylesDir = path.dirname(fileURLToPath(import.meta.url));
// F1-1b token 化后的样式内容基线（归一化为 LF 后的 SHA-256）。
// F1-7 统一消息行后清理孤儿规则（.direct-streaming/.msg-run/.msg-text），基线随之更新。
// M2-1d 新增智能体技能绑定页样式，基线随之更新。
// M2-3b 新增 @ 候选置灰样式，基线随之更新。
// M2-4b 新增例行任务管理页样式，基线随之更新。
// M2-5b 新增技能预览与行内操作样式，基线随之更新。
// R3-6 新增房间设置抽屉样式，基线随之更新。
// R3-4 新增话题检查器样式，基线随之更新。
// R3-5 新增分工步骤卡样式并清理成员 chip 孤儿样式，基线随之更新。
// A4-1 新增无主审批卡片样式，基线随之更新。
// A4-2 新增房间状态徽标样式，基线随之更新。
// A4-3 新增收件箱页面样式，基线随之更新。
// A4-5 added toast styles; baseline updated.
// A4-6 新增房间搜索样式与命令面板片段样式，基线随之更新。
// V5-2 新增附件预览浮层与预览入口样式，基线随之更新。
// V5-3a 新增 Markdown 代码块工具栏与高亮色板，基线随之更新。
// V5-3b 新增 Mermaid 图表与 Markdown 图片折叠样式，基线随之更新。
// V5-4b 新增富回答四类块与行操作样式，基线随之更新。
// V5-5b 新增运行产出卡样式，基线随之更新。
// V5-6 新增消息导航轨样式，基线随之更新。
// V5-7 新增对话/收件箱骨架与槽位动画，基线随之更新。
// V5-8 新增首次使用清单样式，基线随之更新。
// V5-9a 设置页新增分区导航、搜索与快捷键样式，基线随之更新。
// V5-9b 新增分区保存状态徽标并清理旧 toast 样式，基线随之更新。
// V5-10 新增已删消息行内恢复入口样式，基线随之更新。
// UI 细节修复：用量页按钮接入设计系统、新增系统消息分层样式并移除输入提示，基线随之更新。
// macOS 窗口适配：新增左上角交通灯样式与侧栏留白，基线随之更新。
// 执行器能力对齐：新增任务订阅、来源面板与收件箱候选样式，基线随之更新。
// 房间运行活动组（ZCode 式折叠与工具卡片）样式，基线随之更新。
// ZCode 式步骤流：去折叠摘要、思考中头部与工具状态点，清理孤儿样式，基线随之更新。
// 评审修复：删除 .msg.is-progress/.run-turn.is-progress 进度专用样式并移除 sidebar-responsive.css，基线随之更新。
// 运行步骤折叠组：组头折叠与思考单行摘要样式，基线随之更新。
// 移除消息行执行详情按钮：删除孤儿 .msg-inspect 样式，基线随之更新。
// ZCode 式活动摘要流（单行摘要、思考折叠、统计分组、扫光与工具详情面板）替换旧折叠组样式，基线随之更新。
// 评审修复：补思考流式摘要左右渐隐遮罩，基线随之更新。
// 消息内容去气泡（用户/智能体/系统统一无框正文）并更新折叠渐隐底色，基线随之更新。
// 设置容量单位与上下文预设：新增输入框与预设下拉并排控件样式，基线随之更新。
const baselineSha256 =
  "09594fcc2de144faa63b081aff9bee5f7fa22782e3a366ce410b51d7398483b9";

function normalize(value: string): string {
  return value.replace(/\r\n/g, "\n");
}

function importedFiles(): string[] {
  const index = fs.readFileSync(path.join(stylesDir, "index.css"), "utf8");
  return [...index.matchAll(/@import\s+["']([^"']+)["']\s*;/g)].map((match) =>
    path.resolve(stylesDir, match[1]),
  );
}

function lineCount(content: string): number {
  if (content.length === 0) {
    return 0;
  }
  return content.endsWith("\n")
    ? content.split("\n").length - 1
    : content.split("\n").length;
}

function cssFiles(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const fullPath = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      return cssFiles(fullPath);
    }
    return entry.isFile() && entry.name.endsWith(".css") ? [fullPath] : [];
  });
}

describe("styles split", () => {
  it("concatenated_css_matches_baseline_hash", () => {
    const files = importedFiles();
    expect(files.length).toBeGreaterThan(0);

    const concatenated = files
      .map((file) => fs.readFileSync(file, "utf8"))
      .join("");
    const hash = createHash("sha256")
      .update(normalize(concatenated), "utf8")
      .digest("hex");

    expect(hash).toBe(baselineSha256);
  });

  it("all_css_files_are_imported_once", () => {
    // index.css 只能有 @import：入口若夹带规则，会绕过上面的哈希不变量。
    const index = fs.readFileSync(path.join(stylesDir, "index.css"), "utf8");
    expect(index.replace(/@import\s+["'][^"']+["']\s*;/g, "").trim()).toBe("");

    const imported = importedFiles();
    const all = cssFiles(stylesDir).filter(
      (file) => path.basename(file) !== "index.css",
    );

    expect(new Set(imported)).toEqual(new Set(all));
    expect(imported.length).toBe(all.length);
  });

  it("css_files_stay_under_limit", () => {
    const files = cssFiles(stylesDir);
    expect(files.length).toBeGreaterThan(0);

    const oversized = files
      .map((file) => [file, lineCount(fs.readFileSync(file, "utf8"))] as const)
      .filter(([, count]) => count >= 500);

    expect(oversized).toEqual([]);
  });
});
