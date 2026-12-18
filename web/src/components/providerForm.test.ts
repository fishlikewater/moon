import { describe, expect, it } from "vitest";
import type { ApiProvider } from "@moon/shared";
import {
  contextWindowHint,
  contextWindowPresetValue,
  isModelRowEmpty,
  parseCommaList,
  providerFormFromItem,
  serializeProviderForm,
  validateProviderForm,
} from "./providerForm";

const ITEM: ApiProvider = {
  id: 7,
  name: "DeepSeek",
  protocol: "anthropic",
  baseUrl: "https://api.deepseek.com/anthropic",
  apiKey: "sk-test",
  enabled: false,
  models: [
    {
      id: "deepseek-chat",
      name: "DeepSeek Chat",
      contextWindow: 65536,
      reasoningLevels: ["standard", "deep"],
      inputTypes: ["text", "image"],
    },
  ],
  agentCount: 2,
  createdAt: 1,
  updatedAt: 2,
};

describe("providerFormFromItem", () => {
  it("新建返回空表单，编辑回显条目", () => {
    const blank = providerFormFromItem(null);
    expect(blank.editingId).toBeNull();
    expect(blank.enabled).toBe(true);
    expect(blank.models).toHaveLength(1);

    const form = providerFormFromItem(ITEM);
    expect(form.editingId).toBe(7);
    expect(form.protocol).toBe("anthropic");
    expect(form.baseUrl).toBe("https://api.deepseek.com/anthropic");
    expect(form.enabled).toBe(false);
    expect(form.models[0].contextWindowText).toBe("65536");
    expect(form.models[0].reasoningText).toBe("standard, deep");
    expect(form.models[0].inputTypes).toEqual(["text", "image"]);
  });

  it("无模型的条目回退为一个空行", () => {
    const form = providerFormFromItem({ ...ITEM, models: [] });
    expect(form.models).toHaveLength(1);
    expect(isModelRowEmpty(form.models[0])).toBe(true);
  });
});

describe("serializeProviderForm 与表单往返一致", () => {
  it("编辑回显后序列化还原条目内容", () => {
    const form = providerFormFromItem(ITEM);
    const payload = serializeProviderForm(form);
    expect(payload.name).toBe("DeepSeek");
    expect(payload.protocol).toBe("anthropic");
    expect(payload.baseUrl).toBe(ITEM.baseUrl);
    expect(payload.apiKey).toBe("sk-test");
    expect(payload.enabled).toBe(false);
    expect(payload.models).toEqual(ITEM.models);
  });

  it("剔除全空行、缺省 name 取 id、空窗口为 null", () => {
    const form = providerFormFromItem(null);
    form.models = [
      { id: "", name: "", contextWindowText: "", reasoningText: "", inputTypes: [] },
      { id: "m1", name: "", contextWindowText: "", reasoningText: "", inputTypes: [] },
      { id: "m2", name: "M2", contextWindowText: "", reasoningText: "", inputTypes: [] },
    ];
    const payload = serializeProviderForm(form);
    expect(payload.models).toHaveLength(2);
    expect(payload.models[0]).toEqual({
      id: "m1",
      name: "m1",
      contextWindow: null,
      reasoningLevels: [],
      inputTypes: [],
    });
  });
});

describe("validateProviderForm", () => {
  it("空名、坏 scheme、非正整数窗口与重复 id 都报错", () => {
    const form = providerFormFromItem(null);
    form.name = "  ";
    form.baseUrl = "api.example.com";
    form.models = [
      { id: "m1", name: "", contextWindowText: "0", reasoningText: "", inputTypes: [] },
      { id: "m1", name: "", contextWindowText: "abc", reasoningText: "", inputTypes: [] },
    ];
    const errors = validateProviderForm(form);
    expect(errors).toContain("名称不能为空");
    expect(errors).toContain("Base URL 必须以 http:// 或 https:// 开头");
    expect(errors.some((error) => error.includes("上下文大小"))).toBe(true);
    expect(errors.some((error) => error.includes("重复"))).toBe(true);
  });

  it("合法表单无错误；全空行不触发 id 校验", () => {
    const form = providerFormFromItem(ITEM);
    form.models.push({
      id: "",
      name: "",
      contextWindowText: "",
      reasoningText: "",
      inputTypes: [],
    });
    expect(validateProviderForm(form)).toEqual([]);
  });

  it("上下文大小支持 K/M 单位、保留精确值并按整数序列化", () => {
    const form = providerFormFromItem(null);
    form.name = "Provider";
    form.baseUrl = "https://api.example.com";
    form.models = [
      { id: "m1", name: "", contextWindowText: "128K", reasoningText: "", inputTypes: [] },
      { id: "m2", name: "", contextWindowText: "1.5M", reasoningText: "", inputTypes: [] },
      { id: "m3", name: "", contextWindowText: "65536", reasoningText: "", inputTypes: [] },
    ];
    expect(validateProviderForm(form)).toEqual([]);
    expect(serializeProviderForm(form).models.map((model) => model.contextWindow)).toEqual([
      128_000,
      1_500_000,
      65_536,
    ]);

    for (const raw of ["1.5", "1G", "128 K K", "-1K", "1.2345K"]) {
      form.models = [
        { id: "m1", name: "", contextWindowText: raw, reasoningText: "", inputTypes: [] },
      ];
      expect(validateProviderForm(form).some((error) => error.includes("上下文大小"))).toBe(true);
    }
  });

  it("编辑回显可用 K/M 无损表示容量", () => {
    const form = providerFormFromItem({
      ...ITEM,
      models: [{ ...ITEM.models[0], contextWindow: 128_000 }],
    });
    expect(form.models[0].contextWindowText).toBe("128K");
    expect(serializeProviderForm(form).models[0].contextWindow).toBe(128_000);
  });
});

describe("parseCommaList", () => {
  it("支持中英文逗号并剔除空项", () => {
    expect(parseCommaList("a, b，c ,, d")).toEqual(["a", "b", "c", "d"]);
    expect(parseCommaList("")).toEqual([]);
  });
});

describe("上下文预设回显与换算提示", () => {
  it("识别预设、换算写法与自定义值", () => {
    expect(contextWindowPresetValue("128K")).toBe("128000");
    expect(contextWindowPresetValue("1m")).toBe("1000000");
    expect(contextWindowPresetValue("65536")).toBe("");
    expect(contextWindowPresetValue("")).toBe("");
  });

  it("合法正数显示精确 tokens，非法值不显示提示", () => {
    expect(contextWindowHint("128K")).toBe("等于 128,000 tokens");
    expect(contextWindowHint("1.5M")).toBe("等于 1,500,000 tokens");
    expect(contextWindowHint("0")).toBeNull();
    expect(contextWindowHint("abc")).toBeNull();
    expect(contextWindowHint("")).toBeNull();
  });
});
