//! 回放协议帧夹具：把录制文件当作 harness，按顺序应答 Moon 的请求。
//!
//! 用法：
//!   moon-replay --fixture <path> --protocol acp|zcode|codex
//!
//! 等价环境变量：`MOON_REPLAY_FIXTURE`、`MOON_REPLAY_PROTOCOL`。命令行优先。
//! 适配器可能向本程序追加自己的位置参数（如 zcode 的 `app-server`、codex 的
//! `exec`），这里一律忽略。
//!
//! - `codex`：先读完 stdin，再把夹具里所有 `dir=in` 的行按原顺序写到 stdout。
//! - `acp` / `zcode`：逐行读 stdin 的 JSON-RPC 请求，按 method 在夹具里找对应的
//!   `dir=out` 请求，回放它之后到下一个 out 请求之前的 `dir=in` 帧；响应帧的 `id`
//!   替换为当前请求 id，通知与反向请求保持原样。Moon 对反向请求的回应不需要回放。
//!
//! 找不到匹配帧时以非零码退出，并在 stderr 打印缺失的 method/id。

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::Value;

const FIXTURE_ENV: &str = "MOON_REPLAY_FIXTURE";
const PROTOCOL_ENV: &str = "MOON_REPLAY_PROTOCOL";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    In,
    Out,
}

struct Frame {
    seq: u64,
    direction: Direction,
    frame: Value,
}

fn main() -> ExitCode {
    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("moon-replay: {message}");
            return ExitCode::from(2);
        }
    };
    let frames = match read_fixture(&options.fixture) {
        Ok(frames) => frames,
        Err(message) => {
            eprintln!("moon-replay: {message}");
            return ExitCode::from(2);
        }
    };
    let result = match options.protocol.as_str() {
        "codex" => replay_codex(&frames),
        "acp" | "zcode" => replay_stdio(&frames),
        other => Err(format!(
            "未知协议 {other:?}，只支持 acp、zcode、codex"
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("moon-replay: {message}");
            ExitCode::from(1)
        }
    }
}

struct Options {
    fixture: PathBuf,
    protocol: String,
}

impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut fixture = std::env::var_os(FIXTURE_ENV).map(PathBuf::from);
        let mut protocol = std::env::var(PROTOCOL_ENV).ok();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--fixture" => {
                    fixture = Some(PathBuf::from(
                        args.next().ok_or("--fixture 缺少路径")?,
                    ));
                }
                "--protocol" => {
                    protocol = Some(args.next().ok_or("--protocol 缺少值")?);
                }
                other if other.starts_with("--fixture=") => {
                    fixture = Some(PathBuf::from(&other["--fixture=".len()..]));
                }
                other if other.starts_with("--protocol=") => {
                    protocol = Some(other["--protocol=".len()..].to_string());
                }
                // 适配器附加的位置参数：zcode 的 `app-server`、codex 的 `exec` 等。
                _ => {}
            }
        }
        Ok(Self {
            fixture: fixture.ok_or("缺少 --fixture 或 MOON_REPLAY_FIXTURE")?,
            protocol: protocol.ok_or("缺少 --protocol 或 MOON_REPLAY_PROTOCOL")?,
        })
    }
}

fn read_fixture(path: &Path) -> Result<Vec<Frame>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("无法读取夹具 {}：{error}", path.display()))?;
    let mut frames: Vec<Frame> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|error| format!("夹具第 {} 行不是合法 JSON：{error}", index + 1))?;
        let seq = value
            .get("seq")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("夹具第 {} 行缺少 seq", index + 1))?;
        let direction = match value.get("dir").and_then(Value::as_str) {
            Some("in") => Direction::In,
            Some("out") => Direction::Out,
            other => {
                return Err(format!(
                    "夹具第 {} 行的 dir 只能是 in/out，实际 {other:?}",
                    index + 1
                ))
            }
        };
        let frame = value
            .get("frame")
            .cloned()
            .ok_or_else(|| format!("夹具第 {} 行缺少 frame", index + 1))?;
        if let Some(previous) = frames.last() {
            if seq <= previous.seq {
                return Err(format!(
                    "夹具第 {} 行的 seq 应严格递增：{} <= {}",
                    index + 1,
                    seq,
                    previous.seq
                ));
            }
        }
        frames.push(Frame {
            seq,
            direction,
            frame,
        });
    }
    if frames.is_empty() {
        return Err(format!("夹具 {} 没有帧", path.display()));
    }
    if !frames.iter().any(|frame| frame.direction == Direction::In) {
        return Err(format!(
            "夹具 {} 里没有 harness→Moon 的帧（dir=in）",
            path.display()
        ));
    }
    Ok(frames)
}

fn replay_codex(frames: &[Frame]) -> Result<(), String> {
    // 先读完 stdin：codex 适配器会把提示词写进管道，提前退出可能让它遇到 EPIPE。
    let mut sink = Vec::new();
    std::io::stdin()
        .read_to_end(&mut sink)
        .map_err(|error| format!("读取 stdin 失败：{error}"))?;

    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    for frame in frames.iter().filter(|frame| frame.direction == Direction::In) {
        write_line(&mut stdout, &frame.frame)?;
    }
    stdout
        .flush()
        .map_err(|error| format!("写入 stdout 失败：{error}"))
}

fn replay_stdio(frames: &[Frame]) -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    let mut cursor = 0usize;

    for line in stdin.lock().lines() {
        let line = line.map_err(|error| format!("读取 stdin 失败：{error}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let method = message.get("method").and_then(Value::as_str);
        let id = message.get("id");

        let is_response = id.is_some()
            && method.is_none()
            && (message.get("result").is_some() || message.get("error").is_some());
        if is_response {
            // Moon 对夹具反向请求的回应：协议上本程序已经发过请求，无需回放。
            continue;
        }
        let (Some(method), Some(request_id)) = (method, id) else {
            // Moon 发出的通知（如取消）不产生回放。
            continue;
        };

        let offset = frames[cursor..]
            .iter()
            .position(|frame| {
                frame.direction == Direction::Out
                    && frame.frame.get("method").and_then(Value::as_str) == Some(method)
                    && frame.frame.get("id").is_some()
            })
            .ok_or_else(|| {
                format!(
                    "夹具里找不到请求 method={method:?} id={request_id}；已回放到第 {} 条帧",
                    frames.get(cursor).map(|frame| frame.seq).unwrap_or_default()
                )
            })?;
        let request_index = cursor + offset;

        let mut index = request_index + 1;
        while index < frames.len() {
            let frame = &frames[index];
            if frame.direction == Direction::Out {
                if frame.frame.get("method").is_some() {
                    break;
                }
                // out 响应：Moon 对夹具反向请求的回应，跳过。
                index += 1;
                continue;
            }
            let mut replayed = frame.frame.clone();
            if replayed.get("method").is_none() && replayed.get("id").is_some() {
                replayed["id"] = request_id.clone();
            }
            write_line(&mut stdout, &replayed)?;
            index += 1;
        }
        stdout
            .flush()
            .map_err(|error| format!("写入 stdout 失败：{error}"))?;
        cursor = index;
    }
    Ok(())
}

fn write_line(stdout: &mut impl Write, frame: &Value) -> Result<(), String> {
    let text = serde_json::to_string(frame)
        .map_err(|error| format!("序列化回放帧失败：{error}"))?;
    writeln!(stdout, "{text}").map_err(|error| format!("写入 stdout 失败：{error}"))
}
