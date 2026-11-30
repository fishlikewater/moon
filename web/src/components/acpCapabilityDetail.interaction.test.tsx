// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AcpCapabilityDetail } from "./acpCapabilityDetail";
import type { AcpCapabilities } from "@moon/shared";

afterEach(cleanup);

const capability: AcpCapabilities = {
  models: [{ value: "opus", name: "Opus" }],
  currentModelId: "opus",
  modes: [{ id: "default", name: "Default" }],
  currentModeId: "default",
  configOptions: [],
  loadSession: true,
  nativeSystemPrompt: false,
  authMethods: [
    {
      id: "api-key",
      name: "API key",
      kind: "agent",
      description: null,
      args: [],
      env: {},
      loginCommand: null,
    },
  ],
};

describe("AcpCapabilityDetail 重测交互", () => {
  it("点击「重新检测」调用 onProbe；未传 onProbe 时不渲染按钮", () => {
    const onProbe = vi.fn();
    const { unmount } = render(
      <AcpCapabilityDetail
        name="Claude ACP"
        capability={capability}
        probedAt={1_700_000_000_000}
        probeError={null}
        onProbe={onProbe}
        onBack={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "重新检测" }));
    expect(onProbe).toHaveBeenCalledTimes(1);
    unmount();

    render(
      <AcpCapabilityDetail
        name="Claude ACP"
        capability={capability}
        probedAt={1_700_000_000_000}
        probeError={null}
        onBack={() => {}}
      />,
    );
    expect(screen.queryByRole("button", { name: "重新检测" })).toBeNull();
  });

  it("探测中按钮禁用且点击不触发 onProbe", () => {
    const onProbe = vi.fn();
    render(
      <AcpCapabilityDetail
        name="Claude ACP"
        capability={capability}
        probedAt={1_700_000_000_000}
        probeError={null}
        onProbe={onProbe}
        probing={true}
        onBack={() => {}}
      />,
    );

    const button = screen.getByRole("button", { name: "检测中…" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(button);
    expect(onProbe).not.toHaveBeenCalled();
  });
});
