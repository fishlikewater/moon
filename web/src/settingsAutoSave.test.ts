import { describe, expect, it } from "vitest";
import type { SettingsDraft } from "./settingsView";
import { SETTINGS_SECTIONS } from "./settingsCatalog";
import {
  AUTOSAVE_DEBOUNCE_MS,
  sectionForDraftKey,
  settingsSaveDelay,
} from "./settingsAutoSave";

const DISCRETE_KEYS: ReadonlyArray<keyof SettingsDraft> = [
  "defaultRoomPermissionMode",
  "contextCompressionEnabled",
  "suggestNextPromptEnabled",
  "suggestNextPromptProviderId",
  "suggestNextPromptModelId",
  "remoteAccessEnabled",
  "notifyRunFinished",
  "notifyRunFailed",
  "notifyNeedsYou",
  "notifyDesktopEnabled",
  "autoResumeTasks",
];

const TYPED_KEYS: ReadonlyArray<keyof SettingsDraft> = [
  "defaultRoomDiscussionRounds",
  "contextBudgetChars",
  "attachmentMaxFileBytes",
  "attachmentMaxFilesPerMessage",
  "runTimeoutSecs",
  "zcodeBinPath",
  "codexBinPath",
  "remoteAccessPort",
];

describe("settingsSaveDelay", () => {
  it("离散控件立即保存", () => {
    for (const key of DISCRETE_KEYS) {
      expect(settingsSaveDelay(key), key).toBe(0);
    }
  });

  it("文本与数字输入防抖保存", () => {
    for (const key of TYPED_KEYS) {
      expect(settingsSaveDelay(key), key).toBe(AUTOSAVE_DEBOUNCE_MS);
    }
    expect(AUTOSAVE_DEBOUNCE_MS).toBe(600);
  });
});

describe("sectionForDraftKey", () => {
  const sectionIds = new Set(SETTINGS_SECTIONS.map((section) => section.id));

  it("每个草稿字段都映射到合法分区", () => {
    for (const key of [...DISCRETE_KEYS, ...TYPED_KEYS]) {
      expect(sectionIds.has(sectionForDraftKey(key)), key).toBe(true);
    }
  });

  it("远程访问字段归数据分区，通知与模型各自归位", () => {
    expect(sectionForDraftKey("remoteAccessEnabled")).toBe("data");
    expect(sectionForDraftKey("remoteAccessPort")).toBe("data");
    expect(sectionForDraftKey("notifyRunFailed")).toBe("notifications");
    expect(sectionForDraftKey("suggestNextPromptModelId")).toBe("models");
    expect(sectionForDraftKey("zcodeBinPath")).toBe("agents");
    expect(sectionForDraftKey("defaultRoomDiscussionRounds")).toBe("general");
  });
});
