// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { api, type AgentProfile } from "../api/client";
import AgentProfilePage, { charCount } from "./AgentProfilePage";

vi.mock("../api/client", () => ({
  api: {
    agents: {
      profile: {
        get: vi.fn(),
        update: vi.fn(),
      },
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const profile: AgentProfile = {
  agentId: 2,
  agentName: "小助手",
  homeDir: "/tmp/moon/agents/2",
  rules: {
    path: "/tmp/moon/agents/2/AGENTS.md",
    content: "先读代码",
    chars: 4,
    limit: 8_000,
  },
  memory: {
    path: "/tmp/moon/agents/2/MEMORY.md",
    content: "用户偏好中文",
    chars: 6,
    limit: 8_000,
  },
};

function renderPage(entry = "/agents/2/work-methods") {
  render(
    <MemoryRouter initialEntries={[entry]}>
      <Routes>
        <Route
          path="/agents/:id/work-methods"
          element={<AgentProfilePage />}
        />
      </Routes>
    </MemoryRouter>,
  );
}

describe("AgentProfilePage", () => {
  beforeEach(() => {
    vi.mocked(api.agents.profile.get).mockReset();
    vi.mocked(api.agents.profile.update).mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it("加载并展示两份文件与字数", async () => {
    vi.mocked(api.agents.profile.get).mockResolvedValue(profile);
    renderPage();

    const rules = (await screen.findByLabelText(
      "工作方法（AGENTS.md）",
    )) as HTMLTextAreaElement;
    const memory = screen.getByLabelText(
      "长期记忆（MEMORY.md）",
    ) as HTMLTextAreaElement;
    expect(rules.value).toBe("先读代码");
    expect(memory.value).toBe("用户偏好中文");
    expect(
      document.getElementById("agent-profile-rules-hint")?.textContent,
    ).toBe("4 / 8000 字符");
    expect(
      document.getElementById("agent-profile-memory-hint")?.textContent,
    ).toBe("6 / 8000 字符");
    expect(
      (screen.getByRole("button", { name: "保存" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });

  it("只提交变更的 section", async () => {
    vi.mocked(api.agents.profile.get).mockResolvedValue(profile);
    vi.mocked(api.agents.profile.update).mockResolvedValue({
      ...profile,
      rules: { ...profile.rules, content: "新规则", chars: 3 },
    });
    renderPage();

    const rules = (await screen.findByLabelText(
      "工作方法（AGENTS.md）",
    )) as HTMLTextAreaElement;
    fireEvent.change(rules, { target: { value: "新规则" } });
    const save = screen.getByRole("button", { name: "保存" });
    expect((save as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(save);

    await waitFor(() =>
      expect(api.agents.profile.update).toHaveBeenCalledWith(2, {
        rules: "新规则",
      }),
    );
    expect((await screen.findByRole("status")).textContent).toContain(
      "已保存，下一次运行生效。",
    );
    expect((rules as HTMLTextAreaElement).value).toBe("新规则");
  });

  it("保存失败保留输入并显示错误", async () => {
    vi.mocked(api.agents.profile.get).mockResolvedValue(profile);
    vi.mocked(api.agents.profile.update).mockRejectedValue(
      new Error("保存失败"),
    );
    renderPage();

    const rules = (await screen.findByLabelText(
      "工作方法（AGENTS.md）",
    )) as HTMLTextAreaElement;
    fireEvent.change(rules, { target: { value: "未保存的规则" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    expect((await screen.findByRole("alert")).textContent).toContain("保存失败");
    expect((rules as HTMLTextAreaElement).value).toBe("未保存的规则");
  });

  it("超过上限时禁用保存并提示", async () => {
    vi.mocked(api.agents.profile.get).mockResolvedValue(profile);
    renderPage();

    const rules = (await screen.findByLabelText(
      "工作方法（AGENTS.md）",
    )) as HTMLTextAreaElement;
    fireEvent.change(rules, { target: { value: "x".repeat(8_001) } });

    expect(
      (screen.getByRole("button", { name: "保存" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      document.getElementById("agent-profile-rules-hint")?.textContent,
    ).toContain("已超过上限，保存会被拒绝。");
  });

  it("加载失败可重试", async () => {
    vi.mocked(api.agents.profile.get)
      .mockRejectedValueOnce(new Error("加载失败"))
      .mockResolvedValueOnce(profile);
    renderPage();

    expect((await screen.findByRole("alert")).textContent).toContain("加载失败");
    fireEvent.click(screen.getByRole("button", { name: "重试" }));

    const rules = (await screen.findByLabelText(
      "工作方法（AGENTS.md）",
    )) as HTMLTextAreaElement;
    expect(rules.value).toBe("先读代码");
  });

  it("非法 id 直接显示错误", async () => {
    renderPage("/agents/abc/work-methods");

    expect((await screen.findByRole("alert")).textContent).toContain(
      "智能体 id 不合法",
    );
    expect(api.agents.profile.get).not.toHaveBeenCalled();
  });

  it("按 Unicode 字符计数", () => {
    expect(charCount("中文")).toBe(2);
    expect(charCount("😀")).toBe(1);
  });
});
