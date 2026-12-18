/**
 * 设置页的本地目录与搜索。
 *
 * 目录只描述「有哪些设置、属于哪个分区、如何定位、可搜索哪些词」；
 * 默认值与校验仍以 settingsView.ts 和后端为准。搜索是纯前端过滤，
 * 不请求接口、不跨页面。
 */

export type SettingsSectionId =
  | "general"
  | "appearance"
  | "models"
  | "agents"
  | "orchestration"
  | "notifications"
  | "data"
  | "shortcuts"
  | "about";

export interface SettingsSection {
  id: SettingsSectionId;
  label: string;
  keywords: readonly string[];
}

export interface SettingsField {
  id: string;
  sectionId: SettingsSectionId;
  label: string;
  keywords: readonly string[];
  /** 卡片级定位的 DOM id；缺省时页面用 data-settings-field={id} 定位。 */
  domId?: string;
}

export interface SettingsSearchHit {
  key: string;
  kind: "section" | "field";
  sectionId: SettingsSectionId;
  sectionLabel: string;
  label: string;
  fieldId?: string;
  domId?: string;
}

/** 顺序即左侧导航顺序。 */
export const SETTINGS_SECTIONS: readonly SettingsSection[] = [
  {
    id: "general",
    label: "通用",
    keywords: ["默认值", "新建房间", "defaults", "room"],
  },
  {
    id: "appearance",
    label: "外观",
    keywords: ["主题", "语言", "内容宽度", "theme", "language", "layout"],
  },
  {
    id: "models",
    label: "模型",
    keywords: ["供应商", "模型", "provider", "model"],
  },
  {
    id: "agents",
    label: "智能体",
    keywords: ["harness", "zcode", "codex", "可执行文件", "agent", "binary"],
  },
  {
    id: "orchestration",
    label: "编排",
    keywords: ["重启", "恢复", "续跑", "resume", "restart", "orchestration"],
  },
  {
    id: "notifications",
    label: "通知",
    keywords: ["提醒", "notify", "notification", "desktop"],
  },
  {
    id: "data",
    label: "数据",
    keywords: [
      "上下文",
      "附件",
      "运行",
      "远程访问",
      "context",
      "attachment",
      "remote",
    ],
  },
  {
    id: "shortcuts",
    label: "快捷键",
    keywords: ["键盘", "keyboard", "hotkey", "shortcut"],
  },
  {
    id: "about",
    label: "关于",
    keywords: ["版本", "更新", "about", "version", "update"],
  },
];

export const SETTINGS_FIELDS: readonly SettingsField[] = [
  {
    id: "defaultRoomPermissionMode",
    sectionId: "general",
    label: "默认权限模式",
    keywords: ["权限", "permission", "mode", "plan", "auto", "full"],
  },
  {
    id: "defaultRoomDiscussionRounds",
    sectionId: "general",
    label: "默认讨论轮数",
    keywords: ["讨论", "轮数", "rounds"],
  },
  {
    id: "theme",
    sectionId: "appearance",
    label: "主题",
    keywords: ["theme", "light", "dark", "midnight", "system", "亮色", "暗色", "午夜蓝", "跟随系统"],
  },
  {
    id: "language",
    sectionId: "appearance",
    label: "界面语言",
    keywords: ["language", "locale", "中文", "english"],
  },
  {
    id: "contentWidth",
    sectionId: "appearance",
    label: "内容宽度",
    keywords: ["宽度", "wide", "standard", "宽屏", "标准"],
  },
  {
    id: "modelsLink",
    sectionId: "models",
    label: "管理模型供应商",
    keywords: ["provider", "供应商", "model", "models"],
    domId: "settings-models",
  },
  {
    id: "suggestNextPromptEnabled",
    sectionId: "models",
    label: "建议下一提示",
    keywords: ["suggestion", "suggest", "下一句", "prompt"],
  },
  {
    id: "suggestNextPromptProviderId",
    sectionId: "models",
    label: "建议供应商",
    keywords: ["provider", "供应商"],
  },
  {
    id: "suggestNextPromptModelId",
    sectionId: "models",
    label: "建议模型",
    keywords: ["model", "模型"],
  },
  {
    id: "zcodeBinPath",
    sectionId: "agents",
    label: "zcode 路径",
    keywords: ["zcode", "harness", "可执行文件", "binary"],
  },
  {
    id: "codexBinPath",
    sectionId: "agents",
    label: "codex 路径",
    keywords: ["codex", "harness", "可执行文件", "binary"],
  },
  {
    id: "binaryRefresh",
    sectionId: "agents",
    label: "刷新检测",
    keywords: ["检测", "binary", "refresh", "刷新"],
    domId: "settings-harness-binaries",
  },
  {
    id: "autoResumeTasks",
    sectionId: "orchestration",
    label: "自动续跑被中断的任务",
    keywords: ["重启", "恢复", "续跑", "resume", "restart", "auto"],
  },
  {
    id: "notifyRunFinished",
    sectionId: "notifications",
    label: "运行成功结束",
    keywords: ["成功", "finished", "notify"],
  },
  {
    id: "notifyRunFailed",
    sectionId: "notifications",
    label: "运行失败",
    keywords: ["失败", "failed", "notify"],
  },
  {
    id: "notifyNeedsYou",
    sectionId: "notifications",
    label: "需要你",
    keywords: ["needs you", "needsyou", "提醒"],
  },
  {
    id: "notifyDesktopEnabled",
    sectionId: "notifications",
    label: "桌面系统通知",
    keywords: ["desktop", "system", "桌面"],
  },
  {
    id: "contextCompressionEnabled",
    sectionId: "data",
    label: "长对话自动压缩",
    keywords: ["上下文", "压缩", "context", "compression"],
  },
  {
    id: "contextBudgetChars",
    sectionId: "data",
    label: "上下文字符预算",
    keywords: ["预算", "budget", "token", "字符", "上下文大小", "k", "m", "预设"],
  },
  {
    id: "attachmentMaxFileBytes",
    sectionId: "data",
    label: "单个附件上限",
    keywords: ["附件", "文件", "attachment", "file", "size", "字节", "k", "m", "mb", "kb"],
  },
  {
    id: "attachmentMaxFilesPerMessage",
    sectionId: "data",
    label: "单条消息附件数",
    keywords: ["附件", "数量", "count", "files"],
  },
  {
    id: "runTimeoutSecs",
    sectionId: "data",
    label: "运行总时长上限",
    keywords: ["超时", "timeout", "运行", "时长"],
  },
  {
    id: "remoteAccess",
    sectionId: "data",
    label: "远程访问",
    keywords: ["remote", "局域网", "设备", "配对", "端口", "port", "https"],
    domId: "settings-remote",
  },
  {
    id: "commandPalette",
    sectionId: "shortcuts",
    label: "命令面板",
    keywords: ["cmd", "ctrl", "command", "palette", "k"],
  },
  {
    id: "closeOverlay",
    sectionId: "shortcuts",
    label: "关闭弹层",
    keywords: ["esc", "escape", "close", "取消"],
  },
  {
    id: "sendMessage",
    sectionId: "shortcuts",
    label: "发送消息",
    keywords: ["enter", "send", "发送"],
  },
  {
    id: "newline",
    sectionId: "shortcuts",
    label: "换行",
    keywords: ["shift", "enter", "newline", "换行"],
  },
  {
    id: "softwareUpdate",
    sectionId: "about",
    label: "软件更新",
    keywords: ["版本", "更新", "version", "update"],
    domId: "settings-update",
  },
];

function matches(needle: string, ...values: readonly string[]): boolean {
  return values.some((value) => value.toLocaleLowerCase().includes(needle));
}

/** 按分区名、字段标签与关键词过滤；输入为空返回空。 */
export function searchSettings(query: string): SettingsSearchHit[] {
  const needle = query.trim().toLocaleLowerCase();
  if (needle === "") {
    return [];
  }
  const hits: SettingsSearchHit[] = [];
  for (const section of SETTINGS_SECTIONS) {
    if (matches(needle, section.label, ...section.keywords)) {
      hits.push({
        key: `section:${section.id}`,
        kind: "section",
        sectionId: section.id,
        sectionLabel: section.label,
        label: section.label,
      });
    }
    for (const field of SETTINGS_FIELDS) {
      if (field.sectionId !== section.id) {
        continue;
      }
      if (
        matches(needle, field.label, ...field.keywords, section.label)
      ) {
        hits.push({
          key: `field:${field.id}`,
          kind: "field",
          sectionId: section.id,
          sectionLabel: section.label,
          label: field.label,
          fieldId: field.id,
          domId: field.domId,
        });
      }
    }
  }
  return hits;
}
