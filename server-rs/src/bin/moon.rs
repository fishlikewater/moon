//! `moon` 命令行入口：本机脚本通过数据目录端点调用 Moon API。
//!
//! 实际命令解析与执行在 `moon_server::cli::run`；本文件只负责进程退出码。

#[tokio::main]
async fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Err(error) = moon_server::cli::run(argv).await {
        eprintln!("moon: {error}");
        std::process::exit(if error.is_usage() { 2 } else { 1 });
    }
}
