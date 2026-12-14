import type { SettingsDraft } from "./settingsView";
import { SETTINGS_FIELDS, type SettingsSectionId } from "./settingsCatalog";

/** 文本/数字输入停止后等待多久再写库，避免逐字提交。 */
export const AUTOSAVE_DEBOUNCE_MS = 600;

/** 离散控件（开关、下拉、分段按钮）没有输入中间态，立即保存。 */
const IMMEDIATE_KEYS: ReadonlySet<keyof SettingsDraft> = new Set([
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
]);

/** 字段修改后到发起保存的延迟；0 表示立即。 */
export function settingsSaveDelay(key: keyof SettingsDraft): number {
  return IMMEDIATE_KEYS.has(key) ? 0 : AUTOSAVE_DEBOUNCE_MS;
}

/** 草稿字段所属的分区；远程访问两个字段合并归到数据分区。 */
export function sectionForDraftKey(
  key: keyof SettingsDraft,
): SettingsSectionId {
  if (key === "remoteAccessEnabled" || key === "remoteAccessPort") {
    return "data";
  }
  return (
    SETTINGS_FIELDS.find((field) => field.id === key)?.sectionId ?? "general"
  );
}
