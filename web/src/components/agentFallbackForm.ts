//! 智能体表单候选模型的纯状态与 payload 转换。
//!
//! 表单只持有候选的 model/providerId/reasoningLevel；回显、主模型冲突
//! 清空与 `modelConfig.fallbacks` 合并在这里完成，组件不重复这些规则。

import type {
  HarnessModelOption,
  ModelConfig,
  ModelFallback,
} from "@moon/shared";

export interface AgentFallbackFormState {
  fallbackModel: string;
  fallbackProviderId: string;
  fallbackReasoningLevel: string;
}

export const EMPTY_FALLBACK_FORM: AgentFallbackFormState = {
  fallbackModel: "",
  fallbackProviderId: "",
  fallbackReasoningLevel: "",
};

function stringValue(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/** 回显 `modelConfig.fallbacks[0]`；缺失或结构非法时降级为空候选。 */
export function fallbackFromConfig(
  config: ModelConfig | null | undefined,
): AgentFallbackFormState {
  const candidate = Array.isArray(config?.fallbacks)
    ? config.fallbacks[0]
    : undefined;
  if (candidate === null || typeof candidate !== "object") {
    return EMPTY_FALLBACK_FORM;
  }
  return {
    fallbackModel: stringValue(candidate.model),
    fallbackProviderId: stringValue(candidate.providerId),
    fallbackReasoningLevel: stringValue(candidate.reasoningLevel),
  };
}

/** 从模型目录选项填充候选；思考等级由用户重新选择。 */
export function fallbackFromOption(
  option: HarnessModelOption | null,
): AgentFallbackFormState {
  if (option === null) {
    return EMPTY_FALLBACK_FORM;
  }
  return {
    fallbackModel: option.modelId,
    fallbackProviderId: option.providerId,
    fallbackReasoningLevel: "",
  };
}

/** 主模型改成与候选同一 provider+model 时清空候选，避免后端口径拒绝。 */
export function fallbackAfterMainChange(
  current: AgentFallbackFormState,
  mainProviderId: string,
  mainModel: string,
): AgentFallbackFormState {
  if (
    current.fallbackModel !== "" &&
    current.fallbackProviderId === mainProviderId &&
    current.fallbackModel === mainModel
  ) {
    return EMPTY_FALLBACK_FORM;
  }
  return current;
}

/**
 * 生成 `modelConfig.fallbacks[0]`。
 *
 * 候选为空返回 null；已有候选的未知字段原样保留，已知字段由表单覆盖。
 * `sessionMode`/`apiProviderId` 属于主配置，不从候选回写。
 */
export function fallbackConfigPayload(
  baseConfig: ModelConfig | null,
  state: AgentFallbackFormState,
): ModelFallback | null {
  const model = state.fallbackModel.trim();
  if (model === "") {
    return null;
  }
  const baseCandidate = Array.isArray(baseConfig?.fallbacks)
    ? baseConfig.fallbacks[0]
    : undefined;
  const {
    model: _previousModel,
    providerId: _previousProviderId,
    reasoningLevel: _previousReasoningLevel,
    sessionMode: _previousSessionMode,
    apiProviderId: _previousApiProviderId,
    fallbacks: _nestedFallbacks,
    ...otherFields
  } = (baseCandidate ?? {}) as ModelFallback;
  const providerId = state.fallbackProviderId.trim();
  const reasoningLevel = state.fallbackReasoningLevel.trim();
  return {
    ...otherFields,
    model,
    ...(providerId === "" ? {} : { providerId }),
    ...(reasoningLevel === "" ? {} : { reasoningLevel }),
  };
}
