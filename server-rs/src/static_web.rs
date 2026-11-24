//! 内置前端静态资源：构建期嵌入 `web/dist`，运行时按精确路径返回。
//!
//! 不读取磁盘、不接受相对路径跳转；未命中且无扩展名的路径回落
//! `index.html` 支持 SPA 路由。

use std::path::Path;

use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::Response;

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

/// 一份内嵌资源。
#[derive(Debug, Clone, Copy)]
pub struct WebAsset {
    pub path: &'static str,
    pub bytes: &'static [u8],
    pub mime: &'static str,
}

/// 资源表；生产使用构建期嵌入表，测试可构造小表。
#[derive(Debug, Clone, Default)]
pub struct StaticAssets {
    entries: Vec<WebAsset>,
}

impl StaticAssets {
    pub fn embedded() -> Self {
        let entries = WEB_ASSETS
            .iter()
            .map(|(path, bytes, mime)| WebAsset {
                path,
                bytes,
                mime,
            })
            .collect();
        Self { entries }
    }

    pub fn from_entries(entries: Vec<WebAsset>) -> Self {
        Self { entries }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 返回对应响应；未命中且路径无扩展名时回落 `index.html`。
    pub fn serve(&self, path: &str) -> Option<Response> {
        let key = path.trim_start_matches('/');
        let key = if key.is_empty() { "index.html" } else { key };
        if let Some(asset) = self.entries.iter().find(|asset| asset.path == key) {
            return Some(asset_response(asset));
        }
        // 有扩展名视为静态文件缺失，不能拿 index.html 冒充；
        // 无扩展名视为前端路由，交给 SPA。
        if Path::new(key).extension().is_some() {
            return None;
        }
        self.entries
            .iter()
            .find(|asset| asset.path == "index.html")
            .map(asset_response)
    }
}

fn asset_response(asset: &WebAsset) -> Response {
    let cache = if asset.path == "index.html" {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, asset.mime)
        .header(header::CACHE_CONTROL, cache)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(Body::from(asset.bytes))
        .expect("静态资源响应构建失败")
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;

    fn assets() -> StaticAssets {
        StaticAssets::from_entries(vec![
            WebAsset {
                path: "index.html",
                bytes: b"<html></html>",
                mime: "text/html; charset=utf-8",
            },
            WebAsset {
                path: "assets/app.js",
                bytes: b"console.log(1)",
                mime: "text/javascript; charset=utf-8",
            },
        ])
    }

    async fn body_text(response: Response) -> String {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn serves_index_and_asset() {
        let assets = assets();
        let index = assets.serve("/").expect("index");
        assert_eq!(index.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(body_text(index).await, "<html></html>");

        let script = assets.serve("/assets/app.js").expect("asset");
        assert_eq!(
            script.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        assert_eq!(body_text(script).await, "console.log(1)");
    }

    #[test]
    fn unknown_asset_returns_none() {
        assert!(assets().serve("/assets/missing.js").is_none());
    }

    #[tokio::test]
    async fn spa_path_falls_back_to_index() {
        let response = assets().serve("/rooms/12").expect("spa");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(body_text(response).await, "<html></html>");
    }

    #[test]
    fn traversal_path_is_not_served_as_file() {
        assert!(assets().serve("/../Cargo.toml").is_none());
    }

    #[test]
    fn empty_assets_serve_nothing() {
        assert!(StaticAssets::default().serve("/").is_none());
    }
}
