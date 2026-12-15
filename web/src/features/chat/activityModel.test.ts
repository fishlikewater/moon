// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { RunActivity } from "@moon/shared";
import {
  buildActivityGroups,
  extractReadableToolText,
  formatGroupStatistics,
  groupActivityEntries,
  parseToolInput,
  pickGroupIconCategory,
  resolveToolCategory,
  summarizeActivityGroup,
  toolArgsText,
  toolCardName,
  toolCommandText,
  toolDisplayText,
  toolSummaryText,
} from "./activityModel";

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

  it("长工具输入与输出在模型层完整保留，不做截断", () => {
    const longContent = `${"参".repeat(2400)}TAIL_INPUT`;
    const longOutput = `${"出".repeat(900)}TAIL_OUTPUT`;
    const model = buildActivityGroups(
      [
        start(1, {
          toolName: "Write",
          input: JSON.stringify({
            path: "big.txt",
            content: longContent,
            kind: "edit",
            status: "pending",
          }),
        }),
        end(2, { detail: longOutput }),
      ],
      false,
    );
    const card = model.entries[0];
    expect(card?.kind).toBe("tool");
    if (card?.kind !== "tool") {
      return;
    }
    expect(toolArgsText(card)).toContain("TAIL_INPUT");
    expect(toolArgsText(card)?.length ?? 0).toBeGreaterThan(2400);
    expect(card.resultText).toBe(longOutput);
    expect(card.resultText).toContain("TAIL_OUTPUT");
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

function toolActivity(
  seq: number,
  toolCallId: string,
  toolName: string,
  input: string,
  detail: string,
): RunActivity {
  return activity(seq, {
    title: `调用 ${toolName}`,
    detail,
    toolCallId,
    toolName,
    input,
  });
}

function toolEndActivity(
  seq: number,
  toolCallId: string,
  ok: boolean,
  detail: string,
): RunActivity {
  return activity(seq, {
    title: `${toolCallId} ${ok ? "完成" : "失败"}`,
    detail,
    toolCallId,
    ok,
  });
}

describe("工具分类与可读解析", () => {
  it("ACP kind 优先，工具名启发式兜底", () => {
    expect(resolveToolCategory("检查磁盘", "execute")).toBe("run");
    expect(resolveToolCategory("读文件", "read")).toBe("explore");
    expect(resolveToolCategory("x", "search")).toBe("explore");
    expect(resolveToolCategory("x", "fetch")).toBe("explore");
    expect(resolveToolCategory("x", "edit")).toBe("change");
    expect(resolveToolCategory("x", "delete")).toBe("change");
    expect(resolveToolCategory("x", "move")).toBe("change");
    expect(resolveToolCategory("Bash", null)).toBe("run");
    expect(resolveToolCategory("shell", null)).toBe("run");
    expect(resolveToolCategory("Read", null)).toBe("explore");
    expect(resolveToolCategory("WebFetch", null)).toBe("explore");
    expect(resolveToolCategory("apply_patch", null)).toBe("change");
    expect(resolveToolCategory("TaskOutput", null)).toBe("other");
    expect(resolveToolCategory("自定义工具", null)).toBe("other");
  });

  it("parseToolInput 剔除 kind/status 元数据并容错截断", () => {
    expect(
      parseToolInput(
        '{"command":"du -sh /x","kind":"execute","status":"in_progress"}',
      ),
    ).toEqual({
      args: { command: "du -sh /x" },
      rawText: null,
      kind: "execute",
    });
    expect(parseToolInput('{"kind":"execute","status":"pending"}')).toEqual({
      args: null,
      rawText: null,
      kind: "execute",
    });
    expect(parseToolInput('{"command":"echo 1')).toEqual({
      args: null,
      rawText: '{"command":"echo 1',
      kind: null,
    });
    expect(parseToolInput(null)).toEqual({
      args: null,
      rawText: null,
      kind: null,
    });
  });

  it("extractReadableToolText 清洗旧 content 数组与元数据 JSON", () => {
    const legacy = JSON.stringify([
      { type: "content", content: { type: "text", text: "第一行" } },
      { type: "content", content: { type: "text", text: "第二行" } },
    ]);
    expect(extractReadableToolText(legacy)).toBe("第一行\n第二行");
    expect(
      extractReadableToolText('{"kind":"execute","status":"pending"}'),
    ).toBeNull();
    expect(
      extractReadableToolText(
        '{"task_id":"bash-1","kind":"other","status":"in_progress"}',
      ),
    ).toBe('{"task_id":"bash-1"}');
    expect(extractReadableToolText("普通输出")).toBe("普通输出");
    expect(extractReadableToolText("   ")).toBeNull();
  });

  it("工具摘要优先真实参数并回退清洗文本", () => {
    const model = buildActivityGroups(
      [
        toolActivity(
          1,
          "t1",
          "检查磁盘",
          '{"command":"du -sh /x","kind":"execute","status":"in_progress"}',
          '{"command":"du -sh /x","kind":"execute","status":"in_progress"}',
        ),
        toolEndActivity(2, "t1", true, "总共 42MB"),
      ],
      false,
    );
    const card = model.entries[0]!;
    if (card.kind !== "tool") {
      throw new Error("应为工具卡");
    }
    expect(card.category).toBe("run");
    expect(card.args).toEqual({ command: "du -sh /x" });
    expect(toolCommandText(card)).toBe("du -sh /x");
    expect(toolSummaryText(card)).toBe("du -sh /x");
    expect(toolDisplayText(card)).toBe("du -sh /x");
    expect(card.resultText).toBe("总共 42MB");

    const other = buildActivityGroups(
      [
        toolActivity(
          1,
          "t1",
          "TaskOutput",
          '{"task_id":"bash-1","kind":"other","status":"in_progress"}',
          '{"task_id":"bash-1","kind":"other","status":"in_progress"}',
        ),
        toolEndActivity(2, "t1", true, "完成"),
      ],
      false,
    );
    const otherCard = other.entries[0]!;
    if (otherCard.kind !== "tool") {
      throw new Error("应为工具卡");
    }
    expect(otherCard.category).toBe("other");
    expect(toolCommandText(otherCard)).toBeNull();
    expect(toolDisplayText(otherCard)).toBe("TaskOutput bash-1");
    expect(toolArgsText(otherCard)).toBe('{\n  "task_id": "bash-1"\n}');
  });

  it("旧元数据型输入不展示参数，截断输入按原文展示", () => {
    const model = buildActivityGroups(
      [
        toolActivity(
          1,
          "t1",
          "Bash",
          '{"kind":"execute","status":"pending"}',
          '{"kind":"execute","status":"pending"}',
        ),
        toolEndActivity(
          2,
          "t1",
          true,
          JSON.stringify([
            { type: "content", content: { type: "text", text: "旧结果" } },
          ]),
        ),
        toolActivity(
          3,
          "t2",
          "shell",
          '{"command":"echo 截断',
          '{"command":"echo 截断',
        ),
      ],
      false,
    );
    const legacyBash = model.entries[0]!;
    const truncated = model.entries[1]!;
    if (legacyBash.kind !== "tool" || truncated.kind !== "tool") {
      throw new Error("应为工具卡");
    }
    expect(legacyBash.args).toBeNull();
    expect(legacyBash.rawInputText).toBeNull();
    expect(toolSummaryText(legacyBash)).toBeNull();
    expect(legacyBash.resultText).toBe("旧结果");
    expect(truncated.rawInputText).toBe('{"command":"echo 截断');
    expect(toolArgsText(truncated)).toBe('{"command":"echo 截断');
  });
});

describe("摘要分组与统计", () => {
  function mixedModel() {
    return buildActivityGroups(
      [
        activity(1, { kind: "reasoning", title: "思考", detail: "先看目录" }),
        toolActivity(
          2,
          "t-run",
          "Bash",
          '{"command":"ls","kind":"execute","status":"in_progress"}',
          "ls",
        ),
        toolEndActivity(3, "t-run", true, "a.txt"),
        toolActivity(
          4,
          "t-read",
          "Read",
          '{"file_path":"a.txt","kind":"read","status":"in_progress"}',
          "a.txt",
        ),
        toolEndActivity(5, "t-read", true, "内容"),
        toolActivity(
          6,
          "t-other",
          "TaskOutput",
          '{"task_id":"bash-1","kind":"other","status":"in_progress"}',
          '{"task_id":"bash-1"}',
        ),
        toolEndActivity(7, "t-other", true, "完成"),
        toolActivity(
          8,
          "t-edit",
          "Edit",
          '{"file_path":"src/a.ts","kind":"edit","status":"in_progress"}',
          "src/a.ts",
        ),
        toolEndActivity(9, "t-edit", true, "已修改"),
        activity(10, { kind: "reasoning", title: "思考", detail: "总结" }),
        activity(11, { kind: "status", title: "阶段提示", detail: "提示" }),
      ],
      false,
    );
  }

  it("连续摘要条目 ≥2 成组，other/meta/legacy 为边界，单条不成组", () => {
    const model = mixedModel();
    const blocks = groupActivityEntries(model.entries);
    expect(blocks.map((block) => block.kind)).toEqual([
      "group",
      "entry",
      "group",
      "entry",
    ]);
    const first = blocks[0]!;
    if (first.kind !== "group") throw new Error("首块应为分组");
    expect(first.entries.map((entry) => entry.kind)).toEqual([
      "reasoning",
      "tool",
      "tool",
    ]);
    expect(first.key).toBe(`group:${first.entries[0]!.key}`);
    const other = blocks[1]!;
    if (other.kind !== "entry" || other.entry.kind !== "tool") {
      throw new Error("other 工具应独立成行");
    }
    expect(other.entry.category).toBe("other");
    const second = blocks[2]!;
    if (second.kind !== "group") throw new Error("编辑+思考应成组");
    expect(second.entries.map((entry) => entry.kind)).toEqual([
      "tool",
      "reasoning",
    ]);
    const meta = blocks[3]!;
    if (meta.kind !== "entry" || meta.entry.kind !== "meta") {
      throw new Error("meta 应为独立条目");
    }

    const single = buildActivityGroups(
      [activity(1, { kind: "reasoning", title: "思考", detail: "独立" })],
      false,
    );
    expect(groupActivityEntries(single.entries)).toEqual([
      expect.objectContaining({ kind: "entry" }),
    ]);
  });

  it("统计查阅/执行/修改计数并去重文件路径", () => {
    const model = buildActivityGroups(
      [
        toolActivity(
          1,
          "e1",
          "Edit",
          '{"file_path":"src\\\\a.ts","kind":"edit","status":"in_progress"}',
          "src/a.ts",
        ),
        toolEndActivity(2, "e1", true, "ok"),
        toolActivity(
          3,
          "e2",
          "Edit",
          '{"file_path":"./src/a.ts","kind":"edit","status":"in_progress"}',
          "./src/a.ts",
        ),
        toolEndActivity(4, "e2", true, "ok"),
        toolActivity(
          5,
          "e3",
          "Edit",
          '{"kind":"edit","status":"in_progress"}',
          "",
        ),
        toolEndActivity(6, "e3", true, "ok"),
        toolActivity(
          7,
          "r1",
          "Bash",
          '{"command":"ls","kind":"execute","status":"in_progress"}',
          "ls",
        ),
        toolEndActivity(8, "r1", true, "ok"),
        toolActivity(
          9,
          "x1",
          "Read",
          '{"file_path":"b.txt","kind":"read","status":"in_progress"}',
          "b.txt",
        ),
        toolEndActivity(10, "x1", true, "ok"),
      ],
      false,
    );
    const blocks = groupActivityEntries(model.entries);
    expect(blocks).toHaveLength(1);
    const group = blocks[0]!;
    if (group.kind !== "group") throw new Error("应合并为分组");
    expect(summarizeActivityGroup(group.entries)).toEqual({
      explore: 1,
      run: 1,
      changeFiles: 1,
      changeUnresolved: 1,
      hasTools: true,
    });
    expect(pickGroupIconCategory(group.entries)).toBe("change");

    const reasoningBlocks = groupActivityEntries([
      { kind: "reasoning", key: "reasoning:1", text: "a", count: 1, at: 1 },
      { kind: "reasoning", key: "reasoning:2", text: "b", count: 1, at: 2 },
    ]);
    const reasoningGroup = reasoningBlocks[0]!;
    if (reasoningGroup.kind !== "group") throw new Error("应合并为分组");
    expect(summarizeActivityGroup(reasoningGroup.entries)).toEqual({
      explore: 0,
      run: 0,
      changeFiles: 0,
      changeUnresolved: 0,
      hasTools: false,
    });
    expect(pickGroupIconCategory(reasoningGroup.entries)).toBe("reasoning");
  });

  it("统计文案区分完成态与非完成态并兜底思考", () => {
    const model = mixedModel();
    const first = groupActivityEntries(model.entries)[0]!;
    if (first.kind !== "group") throw new Error("首块应为分组");
    expect(formatGroupStatistics(first.entries, true)).toBe(
      "已查阅 1 项，已执行 1 命令",
    );
    expect(formatGroupStatistics(first.entries, false)).toBe(
      "查阅 1 项，执行 1 命令",
    );

    const changeModel = buildActivityGroups(
      [
        toolActivity(
          1,
          "e1",
          "Edit",
          '{"file_path":"src\\\\a.ts","kind":"edit","status":"in_progress"}',
          "src/a.ts",
        ),
        toolEndActivity(2, "e1", true, "ok"),
        toolActivity(
          3,
          "e2",
          "Edit",
          '{"file_path":"./src/a.ts","kind":"edit","status":"in_progress"}',
          "./src/a.ts",
        ),
        toolEndActivity(4, "e2", true, "ok"),
        toolActivity(
          5,
          "e3",
          "Edit",
          '{"kind":"edit","status":"in_progress"}',
          "",
        ),
        toolEndActivity(6, "e3", true, "ok"),
      ],
      false,
    );
    const changeGroup = groupActivityEntries(changeModel.entries)[0]!;
    if (changeGroup.kind !== "group") throw new Error("修改工具应成组");
    expect(formatGroupStatistics(changeGroup.entries, true)).toBe(
      "已修改 1 文件，已修改 1 次（路径未知）",
    );
    expect(formatGroupStatistics(changeGroup.entries, false)).toBe(
      "修改 1 文件，修改 1 次（路径未知）",
    );

    const reasoningBlocks = groupActivityEntries([
      { kind: "reasoning", key: "reasoning:1", text: "a", count: 1, at: 1 },
      { kind: "reasoning", key: "reasoning:2", text: "b", count: 1, at: 2 },
    ]);
    const reasoningGroup = reasoningBlocks[0]!;
    if (reasoningGroup.kind !== "group") throw new Error("应合并为分组");
    expect(formatGroupStatistics(reasoningGroup.entries, true)).toBe("思考");
    expect(formatGroupStatistics(reasoningGroup.entries, false)).toBe("思考");
  });
});
