// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ApiProvider } from "@moon/shared";
import { setLocale } from "../i18n";
import {
  findProviderById,
  isGenericBridge,
  nextCustomHarnessSelection,
  nextProviderSelection,
  providerModelChoices,
  providerReasoningChoices,
  resolveProviderOptions,
  supportsProviderBridge,
} from "./agentFormProvider";

const noReload = () => {};

const PROVIDER = (id: number, enabled: boolean): ApiProvider => ({
  id,
  name: `供应商 ${id}`,
  protocol: "anthropic",
  baseUrl: "https://api.example.com",
  apiKey: "key",
  enabled,
  models: [
    {
      id: "m1",
      name: "M1",
      contextWindow: 65536,
      reasoningLevels: ["standard", "deep"],
      inputTypes: ["text"],
    },
    { id: "m2", name: "M2", contextWindow: null, reasoningLevels: [], inputTypes: [] },
  ],
  agentCount: 0,
  createdAt: 1,
  updatedAt: 1,
});

const ITEMS = [PROVIDER(1, true), PROVIDER(2, false), PROVIDER(3, true)];

describe("resolveProviderOptions", () => {
  it("只保留启用的供应商", () => {
    expect(resolveProviderOptions(ITEMS).map((item) => item.id)).toEqual([1, 3]);
    expect(resolveProviderOptions([])).toEqual([]);
  });
});

describe("findProviderById", () => {
  it("按字符串 id 匹配，空串返回 undefined", () => {
    expect(findProviderById(ITEMS, "1")?.id).toBe(1);
    expect(findProviderById(ITEMS, "2")?.id).toBe(2);
    expect(findProviderById(ITEMS, "")).toBeUndefined();
    expect(findProviderById(ITEMS, "999")).toBeUndefined();
  });
});

describe("providerModelChoices", () => {
  it("返回供应商模型；未绑定返回空", () => {
    expect(providerModelChoices(findProviderById(ITEMS, "1"))).toHaveLength(2);
    expect(providerModelChoices(undefined)).toEqual([]);
  });
});

describe("providerReasoningChoices", () => {
  it("所选模型的思考等级；未选模型或未声明返回空", () => {
    const provider = findProviderById(ITEMS, "1");
    expect(providerReasoningChoices(provider, "m1")).toEqual([
      "standard",
      "deep",
    ]);
    expect(providerReasoningChoices(provider, "m2")).toEqual([]);
    expect(providerReasoningChoices(provider, "")).toEqual([]);
    expect(providerReasoningChoices(undefined, "m1")).toEqual([]);
  });
});

describe("nextProviderSelection", () => {
  it("切换供应商清空模型与思考等级", () => {
    expect(nextProviderSelection("3")).toEqual({
      apiProviderId: "3",
      model: "",
      reasoningLevel: "",
    });
  });
});

describe("nextCustomHarnessSelection", () => {
  it("切换 ACP agent 清空模型、思考等级与会话模式", () => {
    expect(nextCustomHarnessSelection("4")).toEqual({
      customHarnessId: "4",
      model: "",
      reasoningLevel: "",
      sessionMode: "",
    });
  });
});

describe("supportsProviderBridge", () => {
  it("providerBridge 非空即桥接（判定来自后端派生字段）", () => {
    expect(supportsProviderBridge({ providerBridge: "Kimi Code" })).toBe(true);
    expect(supportsProviderBridge({ providerBridge: "Qoder CLI" })).toBe(true);
    expect(
      supportsProviderBridge({ providerBridge: "Claude Code ACP" }),
    ).toBe(true);
    expect(supportsProviderBridge({ providerBridge: "Codex ACP" })).toBe(true);
  });

  it("providerBridge 为 null 不桥接（识别能力由后端注册表保证）", () => {
    expect(supportsProviderBridge({ providerBridge: null })).toBe(false);
  });
});

describe("isGenericBridge", () => {
  beforeEach(() => {
    setLocale("zh", { reload: noReload });
  });

  it("后端派生名恒为中文，判定与当前语言无关", () => {
    // 中文环境：原值相等。
    expect(isGenericBridge("通用桥接")).toBe(true);
    expect(isGenericBridge("Qoder CLI")).toBe(false);
    expect(isGenericBridge(null)).toBe(false);
    // 英文环境：providerBridge 是后端查询期数据，仍为中文原值；判定值
    // 内联在比较中（i18n 构建转换跳过比较操作数），不得被翻译。
    setLocale("en", { reload: noReload });
    expect(isGenericBridge("通用桥接")).toBe(true);
    expect(isGenericBridge("Generic bridge")).toBe(false);
    expect(isGenericBridge("Qoder CLI")).toBe(false);
  });

  it("英文环境加载模块时判定仍匹配后端中文原值", async () => {
    // 复现英文首屏：标签常量在首个 import 时求值，模块级可翻译常量此时
    // 会变成 "Generic bridge"。必须重置模块后动态 import 才能暴露该回归
    // （静态 import 已在中文环境求值，测试内切语言无法重算常量）。
    setLocale("en", { reload: noReload });
    vi.resetModules();
    const mod = await import("./agentFormProvider");
    expect(mod.isGenericBridge("通用桥接")).toBe(true);
    expect(mod.isGenericBridge("Generic bridge")).toBe(false);
    // 还原语言偏好，避免后续用例继承英文首屏状态。
    setLocale("zh", { reload: noReload });
  });
});
