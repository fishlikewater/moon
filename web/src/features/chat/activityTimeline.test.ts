import { describe, expect, it } from "vitest";
import type { RunActivity } from "@moon/shared";
import { planActivitySegments } from "./activityTimeline";

function activity(runId: number, seq: number, at: number): RunActivity {
  return { runId, seq, kind: "tool", title: `动作 ${seq}`, detail: null, at };
}

describe("planActivitySegments", () => {
  it("同一运行的活动以该运行消息为边界分段并按时间给出插入锚", () => {
    const messages = [
      { index: 0, at: 100, runId: null },
      { index: 2, at: 300, runId: 7 },
      { index: 4, at: 600, runId: 7 },
    ];
    const plans = planActivitySegments(messages, {
      7: [activity(7, 1, 150), activity(7, 2, 200), activity(7, 3, 400)],
    });

    expect(plans).toHaveLength(2);
    expect(plans[0]).toMatchObject({ runId: 7, at: 150, afterIndex: 0 });
    expect(plans[0]?.activities.map((item) => item.seq)).toEqual([1, 2]);
    expect(plans[1]).toMatchObject({ runId: 7, at: 400, afterIndex: 2 });
    expect(plans[1]?.activities.map((item) => item.seq)).toEqual([3]);
  });

  it("活动与运行消息同毫秒时消息在前", () => {
    const messages = [
      { index: 0, at: 100, runId: null },
      { index: 1, at: 200, runId: 7 },
      { index: 2, at: 300, runId: 7 },
    ];
    const plans = planActivitySegments(messages, {
      7: [activity(7, 1, 200), activity(7, 2, 250)],
    });

    expect(plans).toHaveLength(1);
    expect(plans[0]).toMatchObject({ at: 200, afterIndex: 1 });
    expect(plans[0]?.activities.map((item) => item.seq)).toEqual([1, 2]);
  });

  it("活动早于所有消息时插入锚为行首（-1）", () => {
    const messages = [{ index: 0, at: 100, runId: null }];
    const plans = planActivitySegments(messages, {
      7: [activity(7, 1, 50)],
    });

    expect(plans[0]?.afterIndex).toBe(-1);
  });

  it("该运行没有消息时整段按首活动时间锚定到全局消息", () => {
    const messages = [
      { index: 0, at: 100, runId: null },
      { index: 1, at: 300, runId: 8 },
    ];
    const plans = planActivitySegments(messages, {
      7: [activity(7, 1, 150), activity(7, 2, 250)],
    });

    expect(plans).toHaveLength(1);
    expect(plans[0]).toMatchObject({ at: 150, afterIndex: 0 });
  });

  it("按 seq 去重升序且不修改输入；空输入跳过", () => {
    const activities = [
      activity(7, 2, 150),
      activity(7, 1, 150),
      activity(7, 2, 160),
    ];
    const input = { 7: activities };
    const plans = planActivitySegments(
      [{ index: 0, at: 100, runId: null }],
      input,
    );

    expect(plans[0]?.activities.map((item) => item.seq)).toEqual([1, 2]);
    expect(plans[0]?.activities[1]?.at).toBe(160);
    expect(input[7].map((item) => item.seq)).toEqual([2, 1, 2]);
    expect(
      planActivitySegments([], { 7: [activity(7, 1, 1)] })[0]?.afterIndex,
    ).toBe(-1);
    expect(planActivitySegments([{ index: 0, at: 1, runId: null }], {})).toEqual(
      [],
    );
    expect(
      planActivitySegments([{ index: 0, at: 1, runId: null }], { 7: [] }),
    ).toEqual([]);
  });
});
