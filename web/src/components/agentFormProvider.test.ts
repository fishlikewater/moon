import { describe, expect, it } from "vitest";
import type { ApiProvider } from "@moon/shared";
import {
  findProviderById,
  nextCustomHarnessSelection,
  nextProviderSelection,
  providerModelChoices,
  providerReasoningChoices,
  resolveProviderOptions,
  supportsProviderBridge,
} from "./agentFormProvider";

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
  it("只认后端可注入供应商的四种桥接 agent", () => {
    expect(
      supportsProviderBridge("npx.cmd", [
        "-y",
        "@moonshot-ai/kimi-code@2.7.3",
        "acp",
      ]),
    ).toBe(true);
    expect(
      supportsProviderBridge("npx.cmd", ["-y", "@agentclientprotocol/codex-acp"]),
    ).toBe(true);
    expect(
      supportsProviderBridge("npx.cmd", [
        "-y",
        "@agentclientprotocol/claude-agent-acp@0.115.1",
      ]),
    ).toBe(true);
    expect(
      supportsProviderBridge("npx.cmd", [
        "-y",
        "@zed-industries/claude-code-acp",
      ]),
    ).toBe(true);
    expect(
      supportsProviderBridge("npx.cmd", [
        "-y",
        "@qoder-ai/qodercli@1.1.107",
        "--acp",
      ]),
    ).toBe(true);
  });

  it("其他 ACP agent 不注入供应商配置", () => {
    expect(supportsProviderBridge("opencode", ["acp"])).toBe(false);
  });

  it("命令名自带 kimi 或 qodercli 的本地程序也算桥接", () => {
    expect(supportsProviderBridge("C:\\tools\\kimi.exe", ["acp"])).toBe(true);
    expect(supportsProviderBridge("C:\\tools\\qodercli.exe", ["acp"])).toBe(
      true,
    );
  });

  it("只看命令 basename，目录名关键字不误判", () => {
    // 命令目录含 kimi、参数是无关包：桥接判定不得因目录名命中 kimi 规则。
    expect(
      supportsProviderBridge("C:\\tools\\kimi-helper\\npx.cmd", [
        "-y",
        "@example/other-acp",
        "acp",
      ]),
    ).toBe(false);
    expect(
      supportsProviderBridge("/opt/kimi-tools/npx", [
        "-y",
        "@example/other-acp",
        "acp",
      ]),
    ).toBe(false);
  });

  it("qodercli 只认包名 token，目录名里的 qoder 不误判", () => {
    expect(
      supportsProviderBridge("npx.cmd", [
        "-y",
        "@example/qoder-something",
        "acp",
      ]),
    ).toBe(false);
    expect(
      supportsProviderBridge("C:\\tools\\qoder\\npx.cmd", [
        "-y",
        "@example/other",
      ]),
    ).toBe(false);
  });
});
