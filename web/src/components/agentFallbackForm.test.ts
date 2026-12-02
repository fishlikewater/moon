import { describe, expect, it } from "vitest";
import type { HarnessModelOption, ModelConfig } from "@moon/shared";
import {
  EMPTY_FALLBACK_FORM,
  fallbackAfterMainChange,
  fallbackConfigPayload,
  fallbackFromConfig,
  fallbackFromOption,
} from "./agentFallbackForm";

function option(overrides: Partial<HarnessModelOption> = {}): HarnessModelOption {
  return {
    key: "openai:backup",
    providerId: "openai",
    providerName: "OpenAI",
    modelId: "backup",
    reasoningLevels: ["low", "high"],
    defaultReasoningLevel: "low",
    ...overrides,
  };
}

describe("fallbackFromConfig", () => {
  it("回显候选的字符串字段", () => {
    const config: ModelConfig = {
      model: "primary",
      fallbacks: [
        {
          model: "backup",
          providerId: "openai",
          reasoningLevel: "high",
          custom: "keep",
        },
      ],
    };

    expect(fallbackFromConfig(config)).toEqual({
      fallbackModel: "backup",
      fallbackProviderId: "openai",
      fallbackReasoningLevel: "high",
    });
  });

  it("对缺失、非数组、空对象与非法字段降级为空", () => {
    expect(fallbackFromConfig(null)).toEqual(EMPTY_FALLBACK_FORM);
    expect(fallbackFromConfig({ model: "primary" })).toEqual(
      EMPTY_FALLBACK_FORM,
    );
    expect(
      fallbackFromConfig({ fallbacks: [{} as never] }),
    ).toEqual(EMPTY_FALLBACK_FORM);
    expect(
      fallbackFromConfig({
        fallbacks: [
          {
            model: 1,
            providerId: false,
            reasoningLevel: null,
          } as never,
        ],
      }),
    ).toEqual(EMPTY_FALLBACK_FORM);
  });
});

describe("fallbackFromOption", () => {
  it("使用选项的模型与供应商并清空思考等级", () => {
    expect(fallbackFromOption(option())).toEqual({
      fallbackModel: "backup",
      fallbackProviderId: "openai",
      fallbackReasoningLevel: "",
    });
    expect(fallbackFromOption(null)).toEqual(EMPTY_FALLBACK_FORM);
  });
});

describe("fallbackAfterMainChange", () => {
  const current = {
    fallbackModel: "backup",
    fallbackProviderId: "openai",
    fallbackReasoningLevel: "high",
  };

  it("主模型与候选同 provider+model 时清空", () => {
    expect(fallbackAfterMainChange(current, "openai", "backup")).toEqual(
      EMPTY_FALLBACK_FORM,
    );
  });

  it("不同模型或不同供应商时保留候选", () => {
    expect(fallbackAfterMainChange(current, "openai", "other")).toBe(current);
    expect(fallbackAfterMainChange(current, "acp", "backup")).toBe(current);
  });
});

describe("fallbackConfigPayload", () => {
  it("未知字段保留、已知字段覆盖且不写 sessionMode/apiProviderId", () => {
    const base: ModelConfig = {
      model: "primary",
      fallbacks: [
        {
          model: "old-backup",
          providerId: "old",
          reasoningLevel: "low",
          sessionMode: "plan",
          apiProviderId: 7,
          custom: "keep",
        },
      ],
    };

    expect(
      fallbackConfigPayload(base, {
        fallbackModel: "  backup  ",
        fallbackProviderId: " openai ",
        fallbackReasoningLevel: " high ",
      }),
    ).toEqual({
      custom: "keep",
      model: "backup",
      providerId: "openai",
      reasoningLevel: "high",
    });
  });

  it("空候选返回 null；空供应商与等级不写键", () => {
    expect(
      fallbackConfigPayload(null, {
        fallbackModel: "  ",
        fallbackProviderId: "openai",
        fallbackReasoningLevel: "high",
      }),
    ).toBeNull();
    expect(
      fallbackConfigPayload(null, {
        fallbackModel: "backup",
        fallbackProviderId: "",
        fallbackReasoningLevel: "",
      }),
    ).toEqual({ model: "backup" });
  });
});
