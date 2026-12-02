// @vitest-environment jsdom
import { createRef } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Message, Room, RoomSuggestion } from "@moon/shared";
import { RoomComposer, type RoomComposerProps } from "./RoomComposer";

const room: Room = {
  id: 1,
  name: "测试房间",
  roomType: "group",
  workspaceDir: "E:/workspace/room-1",
  workspaceDirs: ["E:/workspace/room-1"],
  moderatorAgentId: null,
  memberIds: [2],
  noMentionMode: "mentioned",
  discussionMaxRounds: 3,
  permissionMode: "auto",
  createdAt: 1,
  lastActivityAt: null,
};

const replyTo: Message = {
  id: 8,
  roomId: 1,
  seq: 1,
  senderType: "user",
  senderAgentId: null,
  status: "final",
  kind: "reply",
  runId: null,
  content: "原始消息",
  taskId: null,
  createdAt: 1,
};

const suggestion: RoomSuggestion = {
  roomId: 1,
  runId: 9,
  text: "继续补充测试",
  createdAt: 1,
};

function file(name: string, size = 2048): File {
  const result = new File(["x"], name, { type: "text/plain", lastModified: 1 });
  Object.defineProperty(result, "size", { value: size });
  return result;
}

function renderComposer(overrides: Partial<RoomComposerProps> = {}) {
  const props: RoomComposerProps = {
    editingQueueJobId: null,
    queueEditSaving: false,
    onCancelQueueJobEdit: vi.fn(),
    attachmentInputRef: createRef<HTMLInputElement>(),
    onFilesPicked: vi.fn(),
    pendingAttachments: [],
    onRemoveAttachment: vi.fn(),
    sending: false,
    suggestion: null,
    onUseSuggestion: vi.fn(),
    onDismissSuggestion: vi.fn(),
    discussionRunning: false,
    replyTo: null,
    replyToName: "",
    onCancelReply: vi.fn(),
    textareaRef: createRef<HTMLTextAreaElement>(),
    draft: "",
    onChange: vi.fn(),
    onKeyDown: vi.fn(),
    onPaste: vi.fn(),
    onCursorChange: vi.fn(),
    onSubmit: vi.fn(),
    onDrop: vi.fn(),
    room,
    completionOpen: false,
    completionKind: null,
    completionOptions: [],
    activeCompletionIndex: 0,
    onApplyCompletion: vi.fn(),
    uploading: false,
    builtinModeratorName: "主持人",
    ...overrides,
  };
  render(<RoomComposer {...props} />);
  return props;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("RoomComposer", () => {
  it("选择文件时把文件列表交给页面", () => {
    const props = renderComposer();
    const input = screen.getByLabelText("选择附件") as HTMLInputElement;
    const picked = [file("notes.txt")];
    fireEvent.change(input, { target: { files: picked } });
    expect(props.onFilesPicked).toHaveBeenCalledTimes(1);
    expect(props.onFilesPicked).toHaveBeenCalledWith(picked);
  });

  it("附件托盘展示名称与大小并支持移除", () => {
    const props = renderComposer({
      pendingAttachments: [
        { key: "a", file: file("说明.txt", 2048), previewUrl: null },
        { key: "b", file: file("图.png", 4096), previewUrl: "blob:preview" },
      ],
    });
    expect(screen.getByText("说明.txt")).toBeTruthy();
    expect(screen.getByText("图.png")).toBeTruthy();
    expect(screen.getByText(/2 KB/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "移除附件 说明.txt" }));
    expect(props.onRemoveAttachment).toHaveBeenCalledWith("a");
  });

  it("建议条可填入或关闭", () => {
    const props = renderComposer({ suggestion });
    fireEvent.click(screen.getByRole("button", { name: /继续补充测试/ }));
    expect(props.onUseSuggestion).toHaveBeenCalledWith("继续补充测试");
    fireEvent.click(screen.getByRole("button", { name: "关闭建议" }));
    expect(props.onDismissSuggestion).toHaveBeenCalledTimes(1);
  });

  it("回复条展示回复目标并可取消", () => {
    const props = renderComposer({ replyTo, replyToName: "我" });
    expect(screen.getByText(/回复 我：原始消息/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "取消回复" }));
    expect(props.onCancelReply).toHaveBeenCalledTimes(1);
  });

  it("补全面板标记当前项并把选择交给页面", () => {
    const options = [
      { key: "m1", label: "@成员2", description: "房间成员", insert: "@成员2 " },
      { key: "m2", label: "@主持人", description: "内置主持人", insert: "@主持人 " },
    ];
    const props = renderComposer({
      completionOpen: true,
      completionKind: "mention",
      completionOptions: options,
      activeCompletionIndex: 1,
    });
    expect(screen.getByRole("listbox", { name: "提及对象" })).toBeTruthy();
    expect(
      screen.getByRole("option", { name: /主持人/ }).getAttribute("aria-selected"),
    ).toBe("true");
    fireEvent.click(screen.getByRole("option", { name: /成员2/ }));
    expect(props.onApplyCompletion).toHaveBeenCalledWith(options[0]);
  });

  it("禁用候选渲染 aria-disabled 与置灰类", () => {
    const options = [
      {
        key: "m1",
        label: "@休息成员",
        description: "已暂停，恢复后可 @",
        insert: "@休息成员 ",
        disabled: true,
      },
    ];
    const props = renderComposer({
      completionOpen: true,
      completionKind: "mention",
      completionOptions: options,
      activeCompletionIndex: 0,
    });

    const option = screen.getByRole("option", { name: /休息成员/ });
    expect(option.getAttribute("aria-disabled")).toBe("true");
    expect(option.className).toContain("is-disabled");
    fireEvent.click(option);
    expect(props.onApplyCompletion).toHaveBeenCalledWith(options[0]);
  });

  it("空草稿且无附件时禁止发送，有内容后可发送", () => {
    renderComposer();
    const send = screen.getByRole("button", { name: "发送" }) as HTMLButtonElement;
    expect(send.disabled).toBe(true);

    cleanup();
    renderComposer({ draft: "你好" });
    expect(
      (screen.getByRole("button", { name: "发送" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("编辑排队消息时显示编辑态并禁止空草稿保存", () => {
    const props = renderComposer({ editingQueueJobId: 3 });
    expect(screen.getByText(/正在编辑排队消息 #3/)).toBeTruthy();
    expect(
      (screen.getByRole("button", { name: "保存" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "取消编辑" }));
    expect(props.onCancelQueueJobEdit).toHaveBeenCalledTimes(1);
  });

  it("提交表单时通知页面", () => {
    const props = renderComposer({ draft: "你好" });
    fireEvent.submit(screen.getByRole("button", { name: "发送" }).closest("form")!);
    expect(props.onSubmit).toHaveBeenCalledTimes(1);
  });

  it("全部伙伴响应模式使用对应占位提示", () => {
    renderComposer({ room: { ...room, noMentionMode: "all" } });
    expect(screen.getByPlaceholderText(/所有伙伴会依次回复/)).toBeTruthy();
  });

  it("主持人接管与仅 @ 模式保持既有占位提示", () => {
    renderComposer({ room: { ...room, noMentionMode: "moderator" } });
    expect(screen.getByPlaceholderText(/内置主持人会接管/)).toBeTruthy();
    cleanup();

    renderComposer();
    expect(screen.getByPlaceholderText(/输入消息并用 @ 指定成员/)).toBeTruthy();
  });
});
