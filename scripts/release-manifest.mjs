#!/usr/bin/env node
// 聚合四平台构建产物，生成 Tauri updater 的 latest.json 与 SHA256SUMS。
//
// artifacts 根目录下每个子目录名是平台键（与 workflow matrix.name 一致）：
//   windows-x86_64/  darwin-aarch64/  darwin-x86_64/  linux-x86_64/
// macOS 两个架构的原生产物都叫 Moon.app.tar.gz，发布时按架构重命名，
// 否则 GitHub Release 上同名文件会互相覆盖。
import { createHash } from "node:crypto";
import {
  copyFileSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

export const PLATFORM_KEYS = [
  "windows-x86_64",
  "darwin-aarch64",
  "darwin-x86_64",
  "linux-x86_64",
];

const ARTIFACT_PATTERNS = {
  "windows-x86_64": {
    installer: /\.exe$/i,
    signature: /\.exe\.sig$/i,
  },
  "darwin-aarch64": {
    installer: /\.app\.tar\.gz$/i,
    signature: /\.app\.tar\.gz\.sig$/i,
  },
  "darwin-x86_64": {
    installer: /\.app\.tar\.gz$/i,
    signature: /\.app\.tar\.gz\.sig$/i,
  },
  "linux-x86_64": {
    // Tauri 2 的 Linux updater 直接替换 AppImage 本体，签名是独立的
    // `.AppImage.sig`，不生成 `.AppImage.tar.gz`。
    installer: /\.AppImage$/i,
    signature: /\.AppImage\.sig$/i,
  },
};

function walk(dir) {
  const files = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) files.push(...walk(path));
    else if (entry.isFile()) files.push(path);
  }
  return files.sort();
}

export function readSignature(path) {
  const value = readFileSync(path, "utf8").trim();
  if (value === "") throw new Error(`更新签名文件为空：${path}`);
  return value;
}

/** 平台产物：artifacts 根目录下每个子目录名是平台键。 */
export function collectPlatforms(artifactsDir, keys = PLATFORM_KEYS) {
  const entries = readdirSync(artifactsDir, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => entry.name);
  const collected = [];
  for (const platform of keys) {
    if (!entries.includes(platform)) continue;
    const pattern = ARTIFACT_PATTERNS[platform];
    const files = walk(join(artifactsDir, platform));
    const installer = files.find((file) => pattern.installer.test(basename(file)));
    const signature = files.find((file) => pattern.signature.test(basename(file)));
    if (!installer || !signature) {
      throw new Error(
        `平台 ${platform} 缺少${installer ? "签名" : "安装包"}：${join(artifactsDir, platform)}`,
      );
    }
    collected.push({ platform, installer, signature });
  }
  return collected;
}

/** 发布文件名：macOS 按架构重命名，避免两个架构同名覆盖。 */
export function stagedName(platform, installerName, version) {
  const suffix = platform === "darwin-aarch64"
    ? "aarch64"
    : platform === "darwin-x86_64"
      ? "x86_64"
      : null;
  return suffix === null
    ? installerName
    : `Moon_${version}_${suffix}.app.tar.gz`;
}

/** 把 updater 归档与签名复制到输出目录，返回带发布名的条目。 */
export function stagePlatforms({ platforms, outputDir, version }) {
  mkdirSync(outputDir, { recursive: true });
  return platforms.map((item) => {
    const name = stagedName(item.platform, basename(item.installer), version);
    const publishPath = join(outputDir, name);
    const signaturePath = `${publishPath}.sig`;
    copyFileSync(item.installer, publishPath);
    copyFileSync(item.signature, signaturePath);
    return { ...item, name, publishPath, signaturePath };
  });
}

/** 除 updater 归档外的发布文件：dmg、deb、AppImage 本体。 */
export function collectExtraFiles(artifactsDir, platforms) {
  const main = new Set(platforms.map((item) => item.installer));
  const files = [];
  for (const platform of platforms) {
    const dir = join(artifactsDir, platform.platform);
    for (const file of walk(dir)) {
      if (main.has(file)) continue;
      if (basename(file).endsWith(".sig")) continue;
      files.push(file);
    }
  }
  return files;
}

export function stageExtras(files, outputDir) {
  const staged = [];
  for (const file of files) {
    const target = join(outputDir, basename(file));
    copyFileSync(file, target);
    staged.push(target);
  }
  return staged;
}

export function sha256(file) {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

export function buildManifest({ platforms, version, tag, repo, notes, pubDate }) {
  const manifest = { version, notes, pub_date: pubDate, platforms: {} };
  const checksums = [];
  for (const item of platforms) {
    manifest.platforms[item.platform] = {
      signature: readSignature(item.signaturePath),
      url: `https://github.com/${repo}/releases/download/${tag}/${item.name}`,
    };
    checksums.push(`${sha256(item.publishPath)}  ${item.name}`);
    checksums.push(`${sha256(item.signaturePath)}  ${item.name}.sig`);
  }
  return { manifest, checksums };
}

export function writeOutputs({ outputDir, manifest, checksums }) {
  writeFileSync(
    join(outputDir, "latest.json"),
    `${JSON.stringify(manifest, null, 2)}\n`,
    "utf8",
  );
  writeFileSync(join(outputDir, "SHA256SUMS"), `${checksums.join("\n")}\n`, "utf8");
}

function parseArgs(argv) {
  const args = {};
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index];
    if (!token.startsWith("--")) continue;
    args[token.slice(2)] = argv[index + 1];
    index += 1;
  }
  return args;
}

export function main(argv = process.argv.slice(2)) {
  const args = parseArgs(argv);
  const artifactsDir = args.dir;
  const repo = args.repo ?? process.env.GITHUB_REPOSITORY;
  const tag = args.tag ?? process.env.GITHUB_REF_NAME;
  const version = args.version;
  const outputDir = args.output ?? artifactsDir;
  if (!artifactsDir || !repo || !tag || !version) {
    throw new Error(
      "用法：release-manifest.mjs --dir <artifacts> --repo <owner/name> --tag <tag> --version <version> [--output <dir>] [--notes <text>]",
    );
  }

  const platforms = collectPlatforms(artifactsDir);
  const missing = PLATFORM_KEYS.filter(
    (key) => !platforms.some((item) => item.platform === key),
  );
  if (missing.length > 0) {
    throw new Error(`缺少平台产物：${missing.join(", ")}`);
  }

  const staged = stagePlatforms({ platforms, outputDir, version });
  const extras = stageExtras(
    collectExtraFiles(artifactsDir, platforms),
    outputDir,
  );
  const { manifest, checksums } = buildManifest({
    platforms: staged,
    version,
    tag,
    repo,
    notes: args.notes ?? `Moon ${version}`,
    pubDate: new Date().toISOString().replace(/\.\d{3}Z$/, "Z"),
  });
  for (const file of extras) {
    checksums.push(`${sha256(file)}  ${basename(file)}`);
  }
  writeOutputs({ outputDir, manifest, checksums });
  return { manifest, checksums, uploadFiles: [...staged.map((item) => item.publishPath), ...extras] };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
