import { describe, expect, it } from "vitest";
import type { RunFailureKind } from "@moon/shared";
import {
  RUN_FAILURE_LABELS,
  runFailureHint,
  runFailureLabel,
} from "./runFailureView";

const KINDS: RunFailureKind[] = [
  "auth",
  "quota",
  "rate_limit",
  "network",
  "timeout",
  "provider",
  "config",
  "harness",
  "output",
  "interrupted",
  "unknown",
];

describe("runFailureView", () => {
  it("覆盖全部分类且标签非空", () => {
    expect(Object.keys(RUN_FAILURE_LABELS).sort()).toEqual([...KINDS].sort());
    for (const kind of KINDS) {
      expect(runFailureLabel(kind).trim()).not.toBe("");
    }
  });

  it("除 unknown 外每个分类都有建议动作", () => {
    for (const kind of KINDS) {
      const hint = runFailureHint(kind);
      if (kind === "unknown") {
        expect(hint).toBeNull();
      } else {
        expect(hint === null ? "" : hint.trim()).not.toBe("");
      }
    }
  });

  it("标签与建议按分类取值", () => {
    expect(runFailureLabel("rate_limit")).toBe("触发限流");
    expect(runFailureHint("timeout")).toContain("运行总时长上限");
    expect(runFailureLabel("unknown")).toBe("未知失败");
  });
});
