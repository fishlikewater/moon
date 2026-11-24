//! 构建脚本：把 `web/dist` 的前端产物生成为内嵌静态资源表。
//!
//! 目录不存在时生成空表，cargo test 与无前端的构建不依赖 web 构建产物；
//! 桌面与独立部署在构建前由 `npm run build -w @moon/web` 生成 dist。

use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR 未设置"),
    );
    let dist = manifest_dir.join("../web/dist");
    println!("cargo:rerun-if-changed={}", dist.display());

    let mut files = Vec::new();
    if dist.is_dir() {
        collect(&dist, &dist, &mut files);
    }
    // 稳定排序让构建产物可复现。
    files.sort_by(|left, right| left.0.cmp(&right.0));

    let mut code = String::from("/// 构建期嵌入的前端资源：(相对路径, 内容, MIME)。\n");
    code.push_str("pub static WEB_ASSETS: &[(&str, &[u8], &str)] = &[\n");
    for (relative, absolute) in &files {
        println!("cargo:rerun-if-changed={}", absolute.display());
        let mime = mime_for(relative);
        code.push_str(&format!(
            "    ({:?}, include_bytes!({:?}), {:?}),\n",
            relative,
            absolute.to_string_lossy(),
            mime
        ));
    }
    code.push_str("];\n");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR 未设置"));
    let out = out_dir.join("web_assets.rs");
    std::fs::write(&out, code).expect("写入 web_assets.rs 失败");
}

/// 递归收集文件；返回 (URL 风格相对路径, 绝对路径)。
fn collect(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, files);
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        files.push((
            relative.to_string_lossy().replace('\\', "/"),
            path.clone(),
        ));
    }
}

fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
