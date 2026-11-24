import type {
  HarnessCapabilities,
  HarnessCapabilityList,
  HarnessModelCatalog,
  HarnessModelOption,
} from "@moon/shared";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { HarnessOverview } from "./HarnessOverview";
import type { HarnessCatalogState } from "../harnessCatalog";

function model(index: number): HarnessModelOption {
  return {
    key: `provider/model-${index}`,
    providerId: "provider",
    providerName: "Provider",
    modelId: `model-${index}`,
    reasoningLevels: [],
    defaultReasoningLevel: null,
  };
}

const readyCatalog: HarnessModelCatalog = {
  harness: "zcode",
  available: true,
  models: [model(1), model(2)],
  message: null,
};

function capabilities(
  overrides: Partial<HarnessCapabilities> = {},
): HarnessCapabilities {
  return {
    resume: false,
    nativeSystemPrompt: false,
    interactiveApproval: false,
    permissionModes: false,
    modelSelection: false,
    reasoningLevels: false,
    additionalDirectories: false,
    ...overrides,
  };
}

const readyCapabilities: HarnessCapabilityList = {
  builtin: [
    {
      kind: "zcode",
      capabilities: capabilities({
        resume: true,
        additionalDirectories: true,
      }),
    },
    { kind: "codex", capabilities: capabilities({ nativeSystemPrompt: true }) },
    { kind: "kimi-code", capabilities: capabilities() },
    {
      kind: "acp",
      capabilities: capabilities({ interactiveApproval: true }),
    },
    { kind: "fake", capabilities: capabilities() },
  ],
  custom: [],
};

const states: Record<string, HarnessCatalogState> = {
  zcode: { status: "ready", catalog: readyCatalog },
  codex: { status: "error", message: "offline" },
  "kimi-code": {
    status: "ready",
    catalog: {
      harness: "kimi-code",
      available: false,
      models: [],
      message: "未找到 Kimi Code 配置",
    },
  },
};

describe("HarnessOverview", () => {
  it("渲染五种内置 harness、状态徽标、能力声明与目录说明", () => {
    const html = renderToStaticMarkup(
      <HarnessOverview
        acpCount={2}
        states={states}
        capabilityState={{ status: "ready", list: readyCapabilities }}
      />,
    );

    expect(html).toContain("内置 harness");
    expect(html).toContain("ZCode");
    expect(html).toContain("Codex");
    expect(html).toContain("Kimi Code");
    expect(html).toContain("ACP");
    expect(html).toContain("Fake");
    expect(html).toContain("可运行");
    expect(html).toContain("占位");
    expect(html).toContain("仅测试");
    // 能力标签来自声明，而不是 harnessCatalog 的静态数组。
    expect(html).toContain("恢复会话");
    expect(html).toContain("附加目录");
    expect(html).toContain("原生系统提示");
    expect(html).toContain("人工审批");
    expect(html).toContain("ACP 能力逐 agent 以探测结果为准");
    expect(html).not.toContain("流式回复");
    expect(html).toContain("模型目录可用：2 个模型");
    expect(html).toContain("模型目录读取失败：offline");
    expect(html).toContain("模型目录不可用：未找到 Kimi Code 配置");
    expect(html).toContain("注册表 2 个 agent");
    expect(html).toContain("不使用模型");
  });

  it("目录与能力声明尚未返回时显示读取中，不伪造模型数量或能力", () => {
    const html = renderToStaticMarkup(
      <HarnessOverview
        acpCount={0}
        states={{}}
        capabilityState={{ status: "loading" }}
      />,
    );

    expect(html).toContain("正在读取模型目录…");
    expect(html).toContain("能力声明读取中…");
    expect(html).not.toContain("模型目录可用");
    expect(html).not.toContain("恢复会话");
  });

  it("能力声明读取失败时显示原因且保留模型目录", () => {
    const html = renderToStaticMarkup(
      <HarnessOverview
        acpCount={0}
        states={states}
        capabilityState={{ status: "error", message: "offline" }}
      />,
    );

    expect(html).toContain("能力声明读取失败：offline");
    expect(html).toContain("模型目录可用：2 个模型");
    expect(html).not.toContain("恢复会话");
  });
});
