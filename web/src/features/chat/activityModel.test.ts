// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { RunActivity } from "@moon/shared";
import { buildActivityGroups, toolCardName } from "./activityModel";

function activity(
  seq: number,
  overrides: Partial<RunActivity> = {},
): RunActivity {
  return {
    runId: 41,
    seq,
    kind: "tool",
    title: `动作 ${seq}`,
    detail: null,
    at: seq * 1000,
    ...overrides,
  };
}

function start(seq: number, overrides: Partial<RunActivity> = {}): RunActivity {
  return activity(seq, {
    title: "调用 shell",
    detail: "cargo test",
    toolCallId: "t1",
    toolName: "shell",
    input: '{"command":"cargo test"}',
    ...overrides,
  });
}

function end(seq: number, overrides: Partial<RunActivity> = {}): RunActivity {
  return activity(seq, {
    title: "shell 完成",
    detail: "全部通过",
    toolCallId: "t1",
    ok: true,
    ...overrides,
  });
}

describe("buildActivityGroups", () => {
  it("连续 reasoning 合并，被其他活动打断后重新成组", () => {
    const model = buildActivityGroups(
      [
        activity(1, { kind: "reasoning", title: "思考", detail: "先看文件" }),
        activity(2, { kind: "reasoning", title: "思考", detail: "再跑测试" }),
        activity(3, { kind: "status", title: "阶段提示", detail: "准备" }),
        activity(4, { kind: "reasoning", title: "思考", detail: "收尾" }),
      ],
      false,
    );

    const reasoning = model.entries.filter((entry) => entry.kind === "reasoning");
    expect(reasoning).toHaveLength(2);
    expect(reasoning[0]).toMatchObject({
      count: 2,
      text: "先看文件\n再跑测试",
    });
    expect(reasoning[1]).toMatchObject({ count: 1, text: "收尾" });
    expect(model.entries.map((entry) => entry.kind)).toEqual([
      "reasoning",
      "meta",
      "reasoning",
    ]);
    expect(model.activityCount).toBe(4);
    expect(model.toolCount).toBe(0);
  });

  it("工具开始/结束按 toolCallId 配对成一张卡片", () => {
    const model = buildActivityGroups([start(1), end(2)], false);

    expect(model.entries).toHaveLength(1);
    expect(model.entries[0]).toMatchObject({
      kind: "tool",
      name: "shell",
      summary: "cargo test",
      input: '{"command":"cargo test"}',
      status: "ok",
      result: "全部通过",
    });
    expect(model.toolCount).toBe(1);
    expect(model.activityCount).toBe(2);
  });

  it("结束 ok=false 时卡片标记为失败", () => {
    const model = buildActivityGroups([start(1), end(2, { ok: false, detail: "boom" })], false);

    expect(model.entries[0]).toMatchObject({ status: "failed", result: "boom" });
  });

  it("未结束的工具在运行中标记 running，结束后标记未完成", () => {
    expect(buildActivityGroups([start(1)], true).entries[0]).toMatchObject({
      status: "running",
    });
    expect(buildActivityGroups([start(1)], false).entries[0]).toMatchObject({
      status: "unfinished",
    });
  });

  it("没有 toolCallId 的工具独立成卡，两次调用各自计数", () => {
    const model = buildActivityGroups(
      [
        start(1, { toolCallId: undefined }),
        start(2, { toolCallId: undefined, toolName: "read" }),
      ],
      true,
    );

    expect(model.entries).toHaveLength(2);
    expect(model.entries.every((entry) => entry.kind === "tool")).toBe(true);
    expect(model.toolCount).toBe(2);
  });

  it("缺少结构化字段的旧工具活动回退为 legacy", () => {
    const model = buildActivityGroups(
      [
        activity(1, {
          title: "读取文件",
          detail: "README.md",
          toolCallId: undefined,
          toolName: undefined,
          input: undefined,
          ok: undefined,
        }),
      ],
      false,
    );

    expect(model.entries).toEqual([
      expect.objectContaining({ kind: "legacy", activity: expect.objectContaining({ seq: 1 }) }),
    ]);
    expect(model.toolCount).toBe(0);
  });

  it("用量/提示/审批归为元信息，重复 seq 先去重", () => {
    const model = buildActivityGroups(
      [
        activity(1, { kind: "usage", title: "本轮用量", detail: "tokens 120" }),
        activity(1, { kind: "usage", title: "本轮用量", detail: "tokens 120" }),
        activity(2, { kind: "approval", title: "审批结果", detail: "已允许" }),
      ],
      false,
    );

    expect(model.entries).toHaveLength(2);
    expect(model.entries.map((entry) => entry.kind)).toEqual(["meta", "meta"]);
    expect(model.activityCount).toBe(2);
  });
});

describe("toolCardName", () => {
  it("优先使用结构化工具名", () => {
    expect(toolCardName(activity(1, { title: "调用 x", toolName: "shell" }))).toBe("shell");
  });

  it("没有工具名时从开始/结束标题解析", () => {
    expect(toolCardName(activity(1, { title: "调用 读取文件" }))).toBe("读取文件");
    expect(toolCardName(activity(1, { title: "读取文件 失败" }))).toBe("读取文件");
  });
});
