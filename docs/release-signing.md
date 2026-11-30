# macOS 签名与公证

## 行为

- **有 Apple 凭据**：`release.yml` 的 macOS job 让 Tauri 导入 Developer ID Application 证书、签名 `.app`，并用 `notarytool` 公证 dmg；用户下载后可直接打开。
- **无 Apple 凭据**：自动降级为 ad-hoc 签名（`APPLE_SIGNING_IDENTITY=-`）。dmg 仍会产出，但 Gatekeeper 会拦截首次打开；job summary 会标注“未公证”。

## 需要的 GitHub Secrets

| Secret | 说明 |
| --- | --- |
| `APPLE_CERTIFICATE` | Developer ID Application 证书导出为 `.p12` 后的 Base64 |
| `APPLE_CERTIFICATE_PASSWORD` | `.p12` 导出密码 |
| `APPLE_SIGNING_IDENTITY` | 证书 Common Name，例如 `Developer ID Application: Example (TEAMID)` |
| `APPLE_ID` | 用于公证的 Apple ID 邮箱 |
| `APPLE_PASSWORD` | App 专用密码，在 appleid.apple.com 生成，不是账号密码 |
| `APPLE_TEAM_ID` | Apple Developer Team ID |

## 导出证书

1. 在 macOS 钥匙串访问中找到 `Developer ID Application: ...` 证书。
2. 右键导出为 `.p12`，设置密码。
3. 生成 Base64：`base64 -i cert.p12 | pbcopy`（macOS）或 `base64 -w0 cert.p12`（Linux）。
4. 把结果与密码分别写入上面的 Secrets。

## 验证

有凭据时，在 Release dry-run 或正式发布后检查：

```bash
codesign -dv --verbose=4 /Applications/Moon.app   # Authority=Developer ID Application
spctl -a -vv /Applications/Moon.app               # accepted
xcrun notarytool log <submission-id> ...          # 无 error
```

无凭据时：

```bash
codesign -dv /Applications/Moon.app               # Signature=adhoc
```

用户首次打开需要右键 → 打开，或执行 `xattr -cr /Applications/Moon.app`。

## 约束

- 凭据只放在 GitHub Secrets，不写入仓库、日志或 job summary。
- 没有凭据不得让 macOS 构建失败；ad-hoc 必须继续产出产物。
- Apple 变量只在 `APPLE_CERTIFICATE` 非空时写入 `GITHUB_ENV`，且 `Build bundles` 步骤不得直接注入可能为空的 `APPLE_*` secrets：Tauri 对空字符串的 `APPLE_CERTIFICATE` 仍会尝试 `security import`，并以「证书必须是 .p12 或 PEM」失败。
- Windows/Linux 构建不受 macOS 签名配置影响。
