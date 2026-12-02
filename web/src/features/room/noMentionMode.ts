import type { RoomNoMentionMode } from "@moon/shared";

const LABELS: Record<RoomNoMentionMode, string> = {
  moderator: "主持人自动接管",
  mentioned: "仅 @ 成员回复",
  all: "全部伙伴响应",
};

/** 房间回复模式的展示名；三态与后端 RoomNoMentionMode 一一对应。 */
export function noMentionModeLabel(mode: RoomNoMentionMode): string {
  return LABELS[mode];
}
