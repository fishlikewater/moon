import { describe, expect, it } from "vitest";
import type { RunChangeFile, RunChanges } from "@moon/shared";
import {
  MAX_RUN_OUTPUT_FILES,
  runOutputAttachments,
  runOutputMimeType,
  runOutputName,
  runOutputView,
} from "./runOutputs";

function file(overrides: Partial<RunChangeFile> = {}): RunChangeFile {
  return {
    path: "src/out.ts",
    status: "A",
    insertions: 3,
    deletions: 0,
    binary: false,
    size: 42,
    ...overrides,
  };
}

function changes(
  files: RunChangeFile[],
  availability: RunChanges["availability"] = "available",
): RunChanges {
  return {
    availability,
    reason: availability === "available" ? null : "没有检查点。",
    before: null,
    after: null,
    files,
  };
}

describe("runOutputView", () => {
  it("只保留 A/M 且仍有大小的文件", () => {
    const view = runOutputView(
      changes([
        file({ path: "a.ts", status: "A" }),
        file({ path: "b.ts", status: "M" }),
        file({ path: "c.ts", status: "D", size: null }),
        file({ path: "d.ts", status: "A", size: null }),
      ]),
    );

    expect(view.total).toBe(2);
    expect(view.files.map((item) => item.path)).toEqual(["a.ts", "b.ts"]);
  });

  it("超过上限只取前 8 个并保留总数", () => {
    const files = Array.from({ length: 9 }, (_, index) =>
      file({ path: `src/file-${index}.ts` }),
    );
    const view = runOutputView(changes(files));

    expect(view.files).toHaveLength(MAX_RUN_OUTPUT_FILES);
    expect(view.total).toBe(9);
    expect(view.files[0]?.path).toBe("src/file-0.ts");
    expect(view.files[7]?.path).toBe("src/file-7.ts");
  });

  it("不可用或未加载时为空", () => {
    expect(runOutputView(null)).toEqual({ files: [], total: 0 });
    expect(runOutputView(changes([file()], "unavailable"))).toEqual({
      files: [],
      total: 0,
    });
  });
});

describe("runOutputName", () => {
  it("取路径最后一段", () => {
    expect(runOutputName("src/features/chat/runOutputs.ts")).toBe(
      "runOutputs.ts",
    );
    expect(runOutputName("README.md")).toBe("README.md");
  });
});

describe("runOutputMimeType", () => {
  it("按扩展名映射图片、PDF、文本与未知类型", () => {
    expect(runOutputMimeType("assets/cover.PNG")).toBe("image/png");
    expect(runOutputMimeType("docs/spec.pdf")).toBe("application/pdf");
    expect(runOutputMimeType("src/out.ts")).toBe("text/plain");
    expect(runOutputMimeType("data/config.json")).toBe("application/json");
    expect(runOutputMimeType("README.md")).toBe("text/markdown");
    expect(runOutputMimeType("bin/tool")).toBe("application/octet-stream");
    expect(runOutputMimeType("archive.unknown")).toBe(
      "application/octet-stream",
    );
  });
});

describe("runOutputAttachments", () => {
  it("生成从 1 递增的附件，缺失大小按 0 处理", () => {
    const attachments = runOutputAttachments([
      file({ path: "src/a.ts", size: 12 }),
      file({ path: "img/b.png", size: null, status: "M" }),
    ]);

    expect(attachments).toEqual([
      {
        id: 1,
        name: "a.ts",
        mimeType: "text/plain",
        size: 12,
        createdAt: 0,
      },
      {
        id: 2,
        name: "b.png",
        mimeType: "image/png",
        size: 0,
        createdAt: 0,
      },
    ]);
  });
});
