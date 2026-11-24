import type { HarnessCapabilities } from "@moon/shared";
import { describe, expect, it } from "vitest";
import { CAPABILITY_LABELS, capabilityLabels } from "./harnessCapabilities";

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

describe("capabilityLabels", () => {
  it("只输出声明为 true 的能力，顺序固定", () => {
    expect(
      capabilityLabels(
        capabilities({
          additionalDirectories: true,
          resume: true,
          reasoningLevels: true,
        }),
      ),
    ).toEqual(["恢复会话", "思考等级", "附加目录"]);
  });

  it("全 false 返回空数组，不伪造能力", () => {
    expect(capabilityLabels(capabilities())).toEqual([]);
  });

  it("七项能力都有标签", () => {
    expect(Object.values(CAPABILITY_LABELS)).toEqual([
      "恢复会话",
      "原生系统提示",
      "人工审批",
      "权限模式",
      "模型选择",
      "思考等级",
      "附加目录",
    ]);
  });
});
