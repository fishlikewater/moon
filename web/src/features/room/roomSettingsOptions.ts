import type { RoomNoMentionMode, RoomPermissionMode } from "@moon/shared";

/** 房间权限模式的展示名与说明；房间设置抽屉与房间管理页共用。 */
export const PERMISSION_MODE_OPTIONS: ReadonlyArray<{
  value: RoomPermissionMode;
  label: string;
  hint: string;
}> = [
  {
    value: "plan",
    label: "计划模式",
    hint: "只读规划：不写文件、不执行有副作用的命令。",
  },
  {
    value: "auto",
    label: "自主模式",
    hint: "可在工作区读写与执行，危险操作由 harness 拦截（新房间默认）。",
  },
  {
    value: "full",
    label: "完全访问",
    hint: "无审批、无沙箱；仅在可信工作区使用。",
  },
];

/** 无 @ 消息的三种处理方式；顺序与房间设置抽屉、建房表单一致。 */
export const REPLY_MODE_OPTIONS: ReadonlyArray<{
  value: RoomNoMentionMode;
  label: string;
  hint: string;
}> = [
  {
    value: "moderator",
    label: "主持人自动接管",
    hint: "未 @ 任何成员时，由内置主持人判断直接回答、委派或创建任务。",
  },
  {
    value: "mentioned",
    label: "仅 @ 成员回复",
    hint: "只有被 @ 的成员会运行；主持人仅在被显式 @ 时回复。",
  },
  {
    value: "all",
    label: "全部伙伴响应",
    hint: "未 @ 任何成员时，所有普通成员会按顺序回复；主持人仅在被显式 @ 时回复。",
  },
];
