import type { RunFailureKind } from "@moon/shared";

/** 运行失败分类的中文标签；与 `RUN_STATUS_LABELS` 分开维护。 */
export const RUN_FAILURE_LABELS: Record<RunFailureKind, string> = {
  auth: "凭据无效",
  quota: "额度不足",
  rate_limit: "触发限流",
  network: "网络异常",
  timeout: "运行超时",
  provider: "上游服务异常",
  config: "配置缺失",
  harness: "harness 异常",
  output: "输出为空",
  interrupted: "进程重启中断",
  unknown: "未知失败",
};

/** 可操作建议；未知分类不编造建议。 */
const RUN_FAILURE_HINTS: Partial<Record<RunFailureKind, string>> = {
  auth: "检查模型供应商的 API Key 是否有效",
  quota: "充值或更换供应商后重试",
  rate_limit: "稍等片刻后重试",
  network: "检查网络或代理设置后重试",
  timeout: "可在设置页调大「运行总时长上限」",
  provider: "上游服务暂不可用，稍后重试",
  config: "检查智能体绑定的 harness、供应商与模型",
  harness: "在设置页查看 harness 检测结果与可执行文件",
  output: "重试；持续出现时检查提示词与模型",
  interrupted: "重新发送即可继续",
};

export function runFailureLabel(kind: RunFailureKind): string {
  return RUN_FAILURE_LABELS[kind];
}

export function runFailureHint(kind: RunFailureKind): string | null {
  return RUN_FAILURE_HINTS[kind] ?? null;
}
