import { readFileSync } from "node:fs";
import { join } from "node:path";
import { searchForWorkspaceRoot } from "vite";

/** 端点文件名；须与服务端 `access::ENDPOINT_FILE_NAME` 保持一致。 */
const ENDPOINT_FILE_NAME = "endpoint.json";

/**
 * 开发态数据目录。
 *
 * 与服务端一致：优先 `MOON_DATA_DIR`，否则取仓库根下的 `data/`。服务端的
 * 默认值是“当前工作目录下的 `data/`”，而 `npm run dev` 在仓库根启动服务端、
 * 在 `web/` 下启动 Vite，所以这里要从 Vite 的工作目录上溯到工作区根，
 * 两端才会读到同一个端点文件。
 *
 * @param cwd Vite 进程的工作目录；仅供测试注入。
 */
export function resolveDevDataDir(cwd: string = process.cwd()): string {
  const fromEnv = process.env.MOON_DATA_DIR;
  return fromEnv !== undefined && fromEnv !== ""
    ? fromEnv
    : join(searchForWorkspaceRoot(cwd), "data");
}

/**
 * 读取端点文件中的访问令牌。
 *
 * 文件缺失、不是合法 JSON、`token` 不是字符串或为空白时返回 null：
 * 读不到令牌就不注入，由后端返回 401，前端按既有错误提示展示。
 */
export function readEndpointToken(dataDir: string): string | null {
  let raw: string;
  try {
    raw = readFileSync(join(dataDir, ENDPOINT_FILE_NAME), { encoding: "utf8" });
  } catch {
    return null;
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) {
    return null;
  }

  const token = (parsed as { token?: unknown }).token;
  return typeof token === "string" && token.trim() !== "" ? token : null;
}

/**
 * 端点令牌读取器：读到后缓存，之后的请求不再读文件。
 *
 * 读不到时不缓存：`npm run dev` 首次启动要等后端编译完才写出端点文件，
 * 这期间页面已经会发请求，缓存一次失败的读取会让它们之后一直 401。
 */
export function createEndpointTokenReader(dataDir: string): () => string | null {
  let cached: string | null = null;
  return () => {
    if (cached === null) {
      cached = readEndpointToken(dataDir);
    }
    return cached;
  };
}
