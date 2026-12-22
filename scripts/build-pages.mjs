#!/usr/bin/env node
// 把 site/ 中的静态站点复制到输出目录，并把版本号、发布链接与
// 各平台安装包直链注入到占位符中，供 GitHub Pages 部署使用。
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, extname, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TEXT_EXTENSIONS = new Set([
  ".html",
  ".css",
  ".js",
  ".json",
  ".svg",
  ".txt",
  ".xml",
  ".webmanifest",
]);
const PLACEHOLDER = /\{\{([A-Z0-9_]+)\}\}/g;

function normalizeRepository(repository) {
  const raw = typeof repository === "string" ? repository : repository?.url;
  if (!raw) throw new Error("package.json 缺少 repository 信息，无法生成发布链接");
  const cleaned = String(raw)
    .trim()
    .replace(/^git\+/, "")
    .replace(/^github:/, "")
    .replace(/\.git$/, "")
    .replace(/\/+$/, "");
  const slug = cleaned.match(/^([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+)$/);
  if (slug) return `${slug[1]}/${slug[2]}`;
  const match = cleaned.match(/github\.com[/:]([^/]+)\/([^/]+)$/i);
  if (!match) throw new Error(`无法解析 GitHub 仓库地址：${raw}`);
  return `${match[1]}/${match[2]}`;
}

function readModerVersion(root) {
  const noticePath = join(root, "server-rs", "resources", "moder-NOTICE.md");
  if (!existsSync(noticePath)) throw new Error(`找不到 Moder Core 版本说明：${noticePath}`);
  const match = readFileSync(noticePath, "utf8").match(/Moder Core\s+`?v(\d+\.\d+\.\d+)/i);
  if (!match) throw new Error(`无法从 ${noticePath} 解析 Moder Core 版本`);
  return match[1];
}

export function createPagesConfig({
  root = REPO_ROOT,
  repository,
  siteUrl,
  year = new Date().getFullYear(),
} = {}) {
  const pkg = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
  const version = pkg.version;
  if (!version) throw new Error("package.json 缺少 version");

  const slug = normalizeRepository(
    repository || process.env.GITHUB_REPOSITORY || pkg.repository,
  );
  const [owner, repo] = slug.split("/");
  const base = `https://github.com/${slug}`;
  const releaseTag = `v${version}`;
  const assets = `${base}/releases/download/${releaseTag}`;
  const site = siteUrl || process.env.MOON_PAGES_URL || `https://${owner.toLowerCase()}.github.io/${repo}/`;

  const values = {
    VERSION: version,
    RELEASE_TAG: releaseTag,
    REPO_URL: base,
    SITE_URL: site.endsWith("/") ? site : `${site}/`,
    RELEASE_URL: `${base}/releases/tag/${releaseTag}`,
    LATEST_RELEASE_URL: `${base}/releases/latest`,
    ASSET_WIN: `${assets}/Moon_${version}_x64-setup.exe`,
    ASSET_MAC_ARM: `${assets}/Moon_${version}_aarch64.dmg`,
    ASSET_MAC_X64: `${assets}/Moon_${version}_x64.dmg`,
    ASSET_LINUX_APPIMAGE: `${assets}/Moon_${version}_amd64.AppImage`,
    ASSET_LINUX_DEB: `${assets}/Moon_${version}_amd64.deb`,
    SHA_URL: `${assets}/SHA256SUMS`,
    UPDATER_URL: `${base}/releases/latest/download/latest.json`,
    MODER_VERSION: readModerVersion(root),
    BUILD_YEAR: String(year),
  };

  return { version, releaseTag, slug, siteUrl: values.SITE_URL, values };
}

function walk(dir) {
  const files = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) files.push(...walk(path));
    else if (entry.isFile()) files.push(path);
  }
  return files.sort();
}

export function replacePlaceholders(content, values, source = "unknown") {
  return content.replace(PLACEHOLDER, (match, key) => {
    if (!Object.hasOwn(values, key)) {
      throw new Error(`未知占位符 ${match}（${source}）`);
    }
    return values[key];
  });
}

export function buildPages({ root = REPO_ROOT, outDir, ...options } = {}) {
  const resolvedRoot = resolve(root);
  const siteDir = join(resolvedRoot, "site");
  if (!existsSync(siteDir)) throw new Error(`找不到站点源目录：${siteDir}`);

  const targetDir = resolve(outDir || join(resolvedRoot, "site-dist"));
  if (targetDir === resolvedRoot || targetDir === siteDir) {
    throw new Error(`输出目录不能是项目根目录或站点源目录：${targetDir}`);
  }

  const config = createPagesConfig({ root: resolvedRoot, ...options });
  const files = walk(siteDir);

  rmSync(targetDir, { recursive: true, force: true });
  mkdirSync(targetDir, { recursive: true });

  for (const file of files) {
    const relativePath = relative(siteDir, file);
    const destination = join(targetDir, relativePath);
    mkdirSync(dirname(destination), { recursive: true });
    if (!TEXT_EXTENSIONS.has(extname(file).toLowerCase())) {
      copyFileSync(file, destination);
      continue;
    }
    const source = readFileSync(file, "utf8");
    const output = replacePlaceholders(source, config.values, relativePath);
    writeFileSync(destination, output, "utf8");
  }

  return { ...config, outDir: targetDir, fileCount: files.length };
}

const isMain =
  Boolean(process.argv[1]) &&
  pathToFileURL(resolve(process.argv[1])).href === import.meta.url;

if (isMain) {
  try {
    const result = buildPages();
    console.log(
      `已生成 GitHub Pages 站点：v${result.version} → ${relative(REPO_ROOT, result.outDir) || "."}（${result.fileCount} 个文件）`,
    );
    console.log(`站点地址：${result.siteUrl}`);
  } catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
  }
}
