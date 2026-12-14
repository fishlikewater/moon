// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Source } from "@moon/shared";
import { GithubSourceForm } from "./GithubSourceForm";

function source(): Source {
  return {
    id: 5,
    roomId: 2,
    kind: "github",
    name: "主仓库",
    config: {
      repo: "octo/moon",
      token: "***",
      pollSecs: 300,
      allowlist: ["alice"],
    },
    mode: "observe",
    rulesText: "登录",
    state: {},
    createdAt: 1,
    updatedAt: 1,
  };
}

afterEach(cleanup);

describe("GithubSourceForm", () => {
  it("校验仓库格式与轮询间隔", async () => {
    const onSubmit = vi.fn();
    render(<GithubSourceForm onSubmit={onSubmit} onCancel={() => {}} />);

    fireEvent.change(screen.getByRole("textbox", { name: "来源名称" }), {
      target: { value: "主仓库" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "仓库" }), {
      target: { value: "bad" },
    });
    fireEvent.change(screen.getByLabelText("令牌"), {
      target: { value: "secret" },
    });
    fireEvent.click(screen.getByRole("button", { name: "创建来源" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "仓库必须是 owner/name 格式",
    );
    expect(onSubmit).not.toHaveBeenCalled();

    fireEvent.change(screen.getByRole("textbox", { name: "仓库" }), {
      target: { value: "octo/moon" },
    });
    fireEvent.change(screen.getByRole("spinbutton", { name: "轮询间隔" }), {
      target: { value: "30" },
    });
    // 原生 min=60 会拦截按钮提交；直接触发表单提交来覆盖服务端同款校验。
    fireEvent.submit(
      screen.getByRole("form", { name: "新建 GitHub 来源" }),
    );
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "轮询间隔必须是不小于 60 秒的整数",
      ),
    );
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("提交时解析白名单并保留关键词规则", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(<GithubSourceForm onSubmit={onSubmit} onCancel={() => {}} />);

    fireEvent.change(screen.getByRole("textbox", { name: "来源名称" }), {
      target: { value: " 主仓库 " },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "仓库" }), {
      target: { value: " octo/moon " },
    });
    fireEvent.change(screen.getByLabelText("令牌"), {
      target: { value: " secret " },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "白名单" }), {
      target: { value: " alice, bob ,, " },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "关键词规则" }), {
      target: { value: "登录\n崩溃" },
    });
    fireEvent.click(screen.getByRole("radio", { name: /自动/ }));
    fireEvent.click(screen.getByRole("button", { name: "创建来源" }));

    await waitFor(() =>
      expect(onSubmit).toHaveBeenCalledWith({
        name: "主仓库",
        repo: "octo/moon",
        pollSecs: 300,
        mode: "auto",
        allowlist: ["alice", "bob"],
        rulesText: "登录\n崩溃",
        token: "secret",
      }),
    );
  });

  it("编辑时留空令牌表示保持不变", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <GithubSourceForm
        initial={source()}
        onSubmit={onSubmit}
        onCancel={() => {}}
      />,
    );
    expect(screen.getByLabelText("令牌").getAttribute("placeholder")).toBe(
      "留空保持现有令牌",
    );
    fireEvent.click(screen.getByRole("button", { name: "保存来源" }));

    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1));
    const payload = vi.mocked(onSubmit).mock.calls[0]![0] as Record<
      string,
      unknown
    >;
    expect(payload.token).toBeUndefined();
    expect(payload.repo).toBe("octo/moon");
    expect(payload.allowlist).toEqual(["alice"]);
  });
});
