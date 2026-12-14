import { describe, expect, it } from "vitest";
import {
  SETTINGS_FIELDS,
  SETTINGS_SECTIONS,
  searchSettings,
} from "./settingsCatalog";

describe("settingsCatalog 目录", () => {
  it("分区顺序与字段引用完整", () => {
    expect(SETTINGS_SECTIONS.map((section) => section.id)).toEqual([
      "general",
      "appearance",
      "models",
      "agents",
      "orchestration",
      "notifications",
      "data",
      "shortcuts",
      "about",
    ]);
    const sectionIds = new Set(SETTINGS_SECTIONS.map((section) => section.id));
    for (const field of SETTINGS_FIELDS) {
      expect(sectionIds.has(field.sectionId)).toBe(true);
    }
    const fieldIds = SETTINGS_FIELDS.map((field) => field.id);
    expect(new Set(fieldIds).size).toBe(fieldIds.length);
  });

  it("覆盖设置页的每个数据字段", () => {
    const ids = new Set(SETTINGS_FIELDS.map((field) => field.id));
    for (const id of [
      "defaultRoomPermissionMode",
      "defaultRoomDiscussionRounds",
      "theme",
      "language",
      "contentWidth",
      "suggestNextPromptEnabled",
      "suggestNextPromptProviderId",
      "suggestNextPromptModelId",
      "zcodeBinPath",
      "codexBinPath",
      "notifyRunFinished",
      "notifyRunFailed",
      "notifyNeedsYou",
      "notifyDesktopEnabled",
      "autoResumeTasks",
      "contextCompressionEnabled",
      "contextBudgetChars",
      "attachmentMaxFileBytes",
      "attachmentMaxFilesPerMessage",
      "runTimeoutSecs",
      "remoteAccess",
    ]) {
      expect(ids.has(id)).toBe(true);
    }
  });
});

describe("searchSettings", () => {
  it("空查询与空白查询返回空", () => {
    expect(searchSettings("")).toEqual([]);
    expect(searchSettings("   ")).toEqual([]);
  });

  it("按分区名命中分区与所属字段", () => {
    const hits = searchSettings("通知");

    expect(hits[0]).toMatchObject({
      key: "section:notifications",
      kind: "section",
      label: "通知",
    });
    expect(hits).toContainEqual(
      expect.objectContaining({
        key: "field:notifyDesktopEnabled",
        kind: "field",
        sectionId: "notifications",
      }),
    );
  });

  it("按字段标签与关键词命中且大小写不敏感", () => {
    const port = searchSettings("端口");
    expect(port).toContainEqual(
      expect.objectContaining({
        key: "field:remoteAccess",
        sectionId: "data",
        label: "远程访问",
        domId: "settings-remote",
      }),
    );

    const theme = searchSettings("THEME");
    expect(theme).toContainEqual(
      expect.objectContaining({
        key: "field:theme",
        sectionId: "appearance",
        label: "主题",
      }),
    );
  });

  it("无匹配返回空", () => {
    expect(searchSettings("不存在的设置项")).toEqual([]);
  });
});
