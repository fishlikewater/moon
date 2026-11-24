/**
 * harness 能力声明的展示映射。
 *
 * 标签只在声明为 true 时出现；读取失败不伪造能力，由调用方显示失败提示。
 */
import type { HarnessCapabilities, HarnessCapabilityList } from "@moon/shared";

export type HarnessCapabilityKey = keyof HarnessCapabilities;

/** 展示顺序固定，避免对象键顺序变化导致标签抖动。 */
const CAPABILITY_ORDER: readonly HarnessCapabilityKey[] = [
  "resume",
  "nativeSystemPrompt",
  "interactiveApproval",
  "permissionModes",
  "modelSelection",
  "reasoningLevels",
  "additionalDirectories",
];

export const CAPABILITY_LABELS: Record<HarnessCapabilityKey, string> = {
  resume: "恢复会话",
  nativeSystemPrompt: "原生系统提示",
  interactiveApproval: "人工审批",
  permissionModes: "权限模式",
  modelSelection: "模型选择",
  reasoningLevels: "思考等级",
  additionalDirectories: "附加目录",
};

/** 只输出声明为 true 的能力标签。 */
export function capabilityLabels(capabilities: HarnessCapabilities): string[] {
  return CAPABILITY_ORDER.filter((key) => capabilities[key]).map(
    (key) => CAPABILITY_LABELS[key],
  );
}

/** 能力声明读取态；与模型目录的读取态相互独立。 */
export type HarnessCapabilityState =
  | { status: "loading" }
  | { status: "ready"; list: HarnessCapabilityList }
  | { status: "error"; message: string };
