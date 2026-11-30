import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import {
  PLATFORM_KEYS,
  buildManifest,
  collectExtraFiles,
  collectPlatforms,
  sha256,
  stageExtras,
  stagePlatforms,
  stagedName,
} from "./release-manifest.mjs";

function writeFixture(root, platform, relative, content) {
  const path = join(root, platform, relative);
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, content, "utf8");
  return path;
}

function fixture() {
  const root = mkdtempSync(join(tmpdir(), "moon-release-"));
  writeFixture(root, "windows-x86_64", "nsis/Moon_0.1.6_x64-setup.exe", "win");
  writeFixture(root, "windows-x86_64", "nsis/Moon_0.1.6_x64-setup.exe.sig", "sig-win");
  writeFixture(root, "darwin-aarch64", "macos/Moon.app.tar.gz", "arm");
  writeFixture(root, "darwin-aarch64", "macos/Moon.app.tar.gz.sig", "sig-arm");
  writeFixture(root, "darwin-aarch64", "dmg/Moon_0.1.6_aarch64.dmg", "dmg-arm");
  writeFixture(root, "darwin-x86_64", "macos/Moon.app.tar.gz", "intel");
  writeFixture(root, "darwin-x86_64", "macos/Moon.app.tar.gz.sig", "sig-intel");
  writeFixture(root, "linux-x86_64", "appimage/Moon_0.1.6_amd64.AppImage", "appimage");
  writeFixture(root, "linux-x86_64", "appimage/Moon_0.1.6_amd64.AppImage.sig", "sig-linux");
  writeFixture(root, "linux-x86_64", "deb/Moon_0.1.6_amd64.deb", "deb");
  return root;
}

test("collectPlatforms 识别四平台安装包与签名", () => {
  const root = fixture();
  const platforms = collectPlatforms(root);
  assert.deepEqual(
    platforms.map((item) => item.platform),
    PLATFORM_KEYS,
  );
  assert.ok(platforms[0].installer.endsWith("Moon_0.1.6_x64-setup.exe"));
  assert.ok(platforms[1].installer.endsWith("Moon.app.tar.gz"));
  assert.ok(platforms[3].installer.endsWith("Moon_0.1.6_amd64.AppImage"));
  assert.ok(platforms[3].signature.endsWith("Moon_0.1.6_amd64.AppImage.sig"));
});

test("stagedName 按 macOS 架构重命名", () => {
  assert.equal(
    stagedName("darwin-aarch64", "Moon.app.tar.gz", "0.1.6"),
    "Moon_0.1.6_aarch64.app.tar.gz",
  );
  assert.equal(
    stagedName("darwin-x86_64", "Moon.app.tar.gz", "0.1.6"),
    "Moon_0.1.6_x86_64.app.tar.gz",
  );
  assert.equal(
    stagedName("windows-x86_64", "Moon_0.1.6_x64-setup.exe", "0.1.6"),
    "Moon_0.1.6_x64-setup.exe",
  );
});

test("buildManifest 生成四平台 URL、签名与校验和", () => {
  const root = fixture();
  const output = join(root, "out");
  const platforms = collectPlatforms(root);
  const staged = stagePlatforms({
    platforms,
    outputDir: output,
    version: "0.1.6",
  });
  const extras = stageExtras(collectExtraFiles(root, platforms), output);

  const { manifest, checksums } = buildManifest({
    platforms: staged,
    version: "0.1.6",
    tag: "v0.1.6",
    repo: "fishlikewater/moon",
    notes: "Moon 0.1.6",
    pubDate: "2026-11-30T00:00:00Z",
  });

  assert.deepEqual(
    Object.keys(manifest.platforms).sort(),
    [...PLATFORM_KEYS].sort(),
  );
  assert.equal(
    manifest.platforms["darwin-aarch64"].url,
    "https://github.com/fishlikewater/moon/releases/download/v0.1.6/Moon_0.1.6_aarch64.app.tar.gz",
  );
  assert.equal(manifest.platforms["darwin-aarch64"].signature, "sig-arm");
  assert.equal(manifest.platforms["windows-x86_64"].signature, "sig-win");
  assert.equal(checksums.length, 8);
  assert.match(checksums[0], /^[0-9a-f]{64}  /);
  assert.ok(extras.some((file) => file.endsWith("Moon_0.1.6_aarch64.dmg")));
});

test("缺少签名时明确报错", () => {
  const root = mkdtempSync(join(tmpdir(), "moon-release-missing-"));
  writeFixture(root, "windows-x86_64", "nsis/Moon.exe", "win");
  assert.throws(() => collectPlatforms(root), /缺少签名/);
});

test("sha256 对相同内容稳定", () => {
  const root = fixture();
  const file = join(root, "windows-x86_64/nsis/Moon_0.1.6_x64-setup.exe");
  assert.equal(sha256(file), sha256(file));
  assert.match(sha256(file), /^[0-9a-f]{64}$/);
});
