import assert from "node:assert/strict";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { buildPages, createPagesConfig, replacePlaceholders } from "./build-pages.mjs";

function fixture() {
  const root = mkdtempSync(join(tmpdir(), "moon-pages-"));
  mkdirSync(join(root, "site", "assets"), { recursive: true });
  writeFileSync(
    join(root, "package.json"),
    JSON.stringify({
      version: "1.2.3",
      repository: { type: "git", url: "https://github.com/acme/moon.git" },
    }),
    "utf8",
  );
  writeFileSync(
    join(root, "site", "index.html"),
    '<a href="{{ASSET_WIN}}">下载 v{{VERSION}}</a><link rel="canonical" href="{{SITE_URL}}" /><span>Moder Core {{MODER_VERSION}}</span>',
    "utf8",
  );
  writeFileSync(join(root, "site", "robots.txt"), "Sitemap: {{SITE_URL}}sitemap.xml\n", "utf8");
  writeFileSync(join(root, "site", "assets", "blob.bin"), Buffer.from([0, 1, 2, 255]));
  mkdirSync(join(root, "server-rs", "resources"), { recursive: true });
  writeFileSync(
    join(root, "server-rs", "resources", "moder-NOTICE.md"),
    "# Moder Core\n\nMoon bundles the unmodified official release binaries from Moder Core `v0.9.9`.\n",
    "utf8",
  );
  return root;
}

test("createPagesConfig 从 package.json 生成版本与平台下载直链", () => {
  const root = fixture();
  const config = createPagesConfig({ root, repository: "acme/moon", year: 2026 });

  assert.equal(config.version, "1.2.3");
  assert.equal(config.releaseTag, "v1.2.3");
  assert.equal(config.siteUrl, "https://acme.github.io/moon/");
  assert.equal(
    config.values.ASSET_WIN,
    "https://github.com/acme/moon/releases/download/v1.2.3/Moon_1.2.3_x64-setup.exe",
  );
  assert.equal(
    config.values.ASSET_MAC_ARM,
    "https://github.com/acme/moon/releases/download/v1.2.3/Moon_1.2.3_aarch64.dmg",
  );
  assert.equal(
    config.values.ASSET_LINUX_DEB,
    "https://github.com/acme/moon/releases/download/v1.2.3/Moon_1.2.3_amd64.deb",
  );
  assert.equal(config.values.BUILD_YEAR, "2026");
  assert.equal(config.values.MODER_VERSION, "0.9.9");
});

test("createPagesConfig 同时接受 owner/repo 与 GitHub URL 形式", () => {
  const root = fixture();
  const fromSlug = createPagesConfig({ root, repository: "acme/moon" });
  const fromUrl = createPagesConfig({
    root,
    repository: "https://github.com/acme/moon.git",
  });
  assert.equal(fromSlug.slug, "acme/moon");
  assert.equal(fromUrl.slug, "acme/moon");
  assert.equal(fromSlug.values.ASSET_MAC_X64, fromUrl.values.ASSET_MAC_X64);
});

test("buildPages 注入占位符、清理旧产物并原样复制二进制资源", () => {
  const root = fixture();
  const outDir = join(root, "site-dist");
  mkdirSync(outDir, { recursive: true });
  writeFileSync(join(outDir, "stale.txt"), "old", "utf8");

  const result = buildPages({ root, repository: "acme/moon", year: 2026 });

  assert.equal(result.fileCount, 3);
  assert.equal(existsSync(join(outDir, "stale.txt")), false);
  const html = readFileSync(join(outDir, "index.html"), "utf8");
  assert.match(
    html,
    /https:\/\/github\.com\/acme\/moon\/releases\/download\/v1\.2\.3\/Moon_1\.2\.3_x64-setup\.exe/,
  );
  assert.match(html, /下载 v1\.2\.3/);
  assert.match(html, /Moder Core 0\.9\.9/);
  assert.doesNotMatch(html, /\{\{[A-Z0-9_]+\}\}/);
  assert.equal(
    readFileSync(join(outDir, "robots.txt"), "utf8"),
    "Sitemap: https://acme.github.io/moon/sitemap.xml\n",
  );
  assert.deepEqual(
    readFileSync(join(outDir, "assets", "blob.bin")),
    Buffer.from([0, 1, 2, 255]),
  );
});

test("replacePlaceholders 拒绝未知占位符，避免把坏链接发上线", () => {
  assert.equal(replacePlaceholders("v{{VERSION}}", { VERSION: "0.2.7" }), "v0.2.7");
  assert.throws(
    () => replacePlaceholders("{{UNKNOWN_KEY}}", { VERSION: "0.2.7" }, "index.html"),
    /未知占位符 \{\{UNKNOWN_KEY\}\}（index\.html）/,
  );
});
