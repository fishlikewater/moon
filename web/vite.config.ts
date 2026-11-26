import react from "@vitejs/plugin-react";
import { createRequire } from "node:module";
import { defineConfig, type Plugin } from "vite";
import { createEndpointTokenReader, resolveDevDataDir } from "./dev/endpointToken";

// 构建期 CJS 助手没有独立类型声明；用原生 require 加载，避免 Vite 把
// `node:path` 的 require 内联成 ESM 不支持的动态 require。
const { moonI18n } = createRequire(import.meta.url)("./dev/i18n.cjs") as {
  moonI18n: () => Plugin;
};

/**
 * 开发态访问令牌：从端点文件读取并缓存。
 *
 * 读不到令牌就不注入 `Authorization`，由后端返回 401，前端按既有错误
 * 提示展示；不提供“开发态关闭鉴权”的开关。
 */
const endpointToken = createEndpointTokenReader(resolveDevDataDir());

export default defineConfig({
  plugins: [moonI18n(), react()],
  server: {
    port: 5173,
    proxy: {
      // HTTP API 代理到 Rust 后端，并自动附加端点文件中的令牌
      "/api": {
        target: "http://localhost:3000",
        changeOrigin: true,
        configure(proxy) {
          proxy.on("proxyReq", (proxyRequest) => {
            const token = endpointToken();
            if (token !== null) {
              proxyRequest.setHeader("Authorization", `Bearer ${token}`);
            }
          });
        },
      },
      // WebSocket 实时流代理到 Rust 后端（票据随地址传递，无需请求头）
      "/ws": {
        target: "http://localhost:3000",
        ws: true,
      },
    },
  },
});
