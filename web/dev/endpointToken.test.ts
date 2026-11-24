// @vitest-environment node
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import {
  createEndpointTokenReader,
  readEndpointToken,
  resolveDevDataDir,
} from "./endpointToken";

/** 本文件位于 `<仓库根>/web/dev/`；工作区根就是仓库根。 */
const repoRoot = fileURLToPath(new URL("../..", import.meta.url));

const createdDirs: string[] = [];

function tempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "moon-endpoint-"));
  createdDirs.push(dir);
  return dir;
}

function writeEndpoint(dir: string, content: string): void {
  writeFileSync(join(dir, "endpoint.json"), content, { encoding: "utf8" });
}

afterEach(() => {
  delete process.env.MOON_DATA_DIR;
  for (const dir of createdDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("readEndpointToken", () => {
  it("返回端点文件中的非空字符串令牌", () => {
    const dir = tempDir();
    writeEndpoint(dir, JSON.stringify({ port: 3000, token: "abc123" }));

    expect(readEndpointToken(dir)).toBe("abc123");
  });

  it("文件不存在时返回 null", () => {
    expect(readEndpointToken(join(tempDir(), "missing"))).toBeNull();
  });

  it("不是 JSON、token 非字符串或为空时返回 null", () => {
    const dir = tempDir();

    writeEndpoint(dir, "不是 JSON");
    expect(readEndpointToken(dir)).toBeNull();

    writeEndpoint(dir, JSON.stringify({ port: 3000, token: 42 }));
    expect(readEndpointToken(dir)).toBeNull();

    writeEndpoint(dir, JSON.stringify({ port: 3000, token: "" }));
    expect(readEndpointToken(dir)).toBeNull();

    writeEndpoint(dir, JSON.stringify({ port: 3000, token: "   " }));
    expect(readEndpointToken(dir)).toBeNull();
  });
});

describe("createEndpointTokenReader", () => {
  it("读不到时不缓存：后端写出端点文件后，下一次读取即生效", () => {
    // `npm run dev` 首次启动要等后端编译完才写出端点文件，这期间页面已经
    // 会发请求；把读取失败缓存下来会让之后的请求一直 401。
    const dir = tempDir();
    const read = createEndpointTokenReader(dir);

    expect(read()).toBeNull();

    writeEndpoint(dir, JSON.stringify({ port: 3000, token: "abc123" }));
    expect(read()).toBe("abc123");
  });
});

describe("resolveDevDataDir", () => {
  it("优先使用 MOON_DATA_DIR", () => {
    process.env.MOON_DATA_DIR = "D:/moon-data";

    expect(resolveDevDataDir()).toBe("D:/moon-data");
  });

  it("未设置时解析到仓库根下的 data，与服务端在仓库根启动时的默认目录一致", () => {
    delete process.env.MOON_DATA_DIR;

    // `npm run dev` 在 web/ 下启动 Vite：从那里必须上溯到仓库根，
    // 不能停在 Vite 自己的工作目录。
    expect(resolveDevDataDir(join(repoRoot, "web"))).toBe(join(repoRoot, "data"));
    expect(resolveDevDataDir(join(repoRoot, "web", "dev"))).toBe(
      join(repoRoot, "data"),
    );
  });
});
