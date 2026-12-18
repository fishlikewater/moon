import { describe, expect, it } from "vitest";
import {
  CONTEXT_BUDGET_PRESETS,
  CONTEXT_WINDOW_PRESETS,
  formatCompactNumber,
  formatExactCapacity,
  matchingPreset,
  parseCapacity,
} from "./capacityUnits";

describe("parseCapacity", () => {
  it("上下文支持整数、大小写 K/M 与小数单位", () => {
    expect(parseCapacity("24000", "tokens")).toBe(24_000);
    expect(parseCapacity(" 64k ", "tokens")).toBe(64_000);
    expect(parseCapacity("128K", "tokens")).toBe(128_000);
    expect(parseCapacity("1.5M", "tokens")).toBe(1_500_000);
    expect(parseCapacity("65536", "tokens")).toBe(65_536);
  });

  it("附件按 1024 换算字节", () => {
    expect(parseCapacity("1K", "bytes")).toBe(1_024);
    expect(parseCapacity("25M", "bytes")).toBe(26_214_400);
    expect(parseCapacity("1.5M", "bytes")).toBe(1_572_864);
    expect(parseCapacity("100M", "bytes")).toBe(104_857_600);
  });

  it("拒绝非法格式、负数、非整数结果与未知单位", () => {
    for (const raw of ["", "abc", "1.5", "-1K", "1G", "1.2345K", "1K2", "1,000"]) {
      expect(parseCapacity(raw, "tokens")).toBeNull();
    }
    expect(parseCapacity("1.2M", "bytes")).toBeNull();
    expect(parseCapacity("1.0000000001K", "tokens")).toBeNull();
    expect(parseCapacity("25.0000000000001M", "bytes")).toBeNull();
    expect(parseCapacity("1.001K", "tokens")).toBe(1_001);
    expect(parseCapacity("0.0009765625K", "bytes")).toBe(1);
    expect(parseCapacity("9007199254740992", "tokens")).toBeNull();
    expect(parseCapacity("0", "tokens")).toBe(0);
  });
});

describe("上下文预设", () => {
  it("覆盖常用模型窗口与上下文预算，且都有可读的 K/M 值", () => {
    expect(CONTEXT_WINDOW_PRESETS).toEqual(
      expect.arrayContaining([8_000, 32_000, 128_000, 1_000_000]),
    );
    expect(CONTEXT_BUDGET_PRESETS).toContain(24_000);
    for (const preset of [...CONTEXT_WINDOW_PRESETS, ...CONTEXT_BUDGET_PRESETS]) {
      expect(formatExactCapacity(preset, "tokens")).toMatch(/(K|M)$/);
    }
  });

  it("输入命中的预设可回显，大小写与换算写法同样识别", () => {
    expect(matchingPreset("128K", CONTEXT_WINDOW_PRESETS, "tokens")).toBe(128_000);
    expect(matchingPreset("128000", CONTEXT_WINDOW_PRESETS, "tokens")).toBe(128_000);
    expect(matchingPreset("1m", CONTEXT_WINDOW_PRESETS, "tokens")).toBe(1_000_000);
    expect(matchingPreset("65536", CONTEXT_WINDOW_PRESETS, "tokens")).toBeNull();
    expect(matchingPreset("", CONTEXT_WINDOW_PRESETS, "tokens")).toBeNull();
  });
});

describe("容量显示", () => {
  it("只读计数使用 K/M 并去除多余小数", () => {
    expect(formatCompactNumber(999)).toBe("999");
    expect(formatCompactNumber(1_000)).toBe("1K");
    expect(formatCompactNumber(1_500)).toBe("1.5K");
    expect(formatCompactNumber(65_536)).toBe("65.54K");
    expect(formatCompactNumber(128_000)).toBe("128K");
    expect(formatCompactNumber(1_048_576)).toBe("1.05M");
    expect(formatCompactNumber(999_999)).toBe("1M");
    expect(formatCompactNumber(0)).toBe("0");
  });

  it("表单回显只在无损时使用单位", () => {
    expect(formatExactCapacity(24_000, "tokens")).toBe("24K");
    expect(formatExactCapacity(1_500_000, "tokens")).toBe("1.5M");
    expect(formatExactCapacity(65_536, "tokens")).toBe("65536");
    expect(formatExactCapacity(12_345, "tokens")).toBe("12345");
    expect(formatExactCapacity(26_214_400, "bytes")).toBe("25M");
    expect(formatExactCapacity(1_572_864, "bytes")).toBe("1.5M");
    expect(formatExactCapacity(2_000_000, "bytes")).toBe("2000000");
    expect(formatExactCapacity(Number.NaN, "bytes")).toBe("");
  });

  it("表单回显与解析往返不丢值", () => {
    for (const scale of ["tokens", "bytes"] as const) {
      for (const value of [12_345, 65_536, 1_500_000, 26_214_400, 2_000_000]) {
        expect(parseCapacity(formatExactCapacity(value, scale), scale)).toBe(value);
      }
    }
  });
});
