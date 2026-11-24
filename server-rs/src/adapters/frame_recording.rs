//! 协议帧录制：默认关闭，`MOON_FRAME_RECORD_DIR` 开启。
//!
//! 每个文件是 UTF-8 NDJSON，每行 `{"seq":n,"dir":"out"|"in","frame":{...}}`：
//! `out` 是 Moon → harness，`in` 是 harness → Moon。录制是纯旁路：写文件失败
//! 只记 debug 日志，绝不改变协议数据或运行结果。

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// 录制目录环境变量；未设置或为空时不录制。
pub const RECORD_DIR_ENV: &str = "MOON_FRAME_RECORD_DIR";

/// 一个录制文件；`seq` 单调递增，方向见 [`FrameRecorder::record`]。
pub struct FrameRecorder {
    writer: Mutex<BufWriter<File>>,
    seq: AtomicU64,
    path: PathBuf,
}

impl FrameRecorder {
    /// 每次调用新建一个文件；用于一轮 ACP 运行/探测。
    pub fn from_env(tag: &str) -> Option<Arc<Self>> {
        let dir = record_dir()?;
        Self::open(record_path(&dir, tag))
    }

    /// 同一进程内按 tag 复用文件；供无法传递录制器的行级 I/O 使用。
    ///
    /// 录制目录在进程内变化时重建文件，避免测试或重配置后仍写旧目录。
    pub fn shared(tag: &str) -> Option<Arc<Self>> {
        let dir = record_dir()?;
        static CACHE: OnceLock<Mutex<HashMap<String, (PathBuf, Arc<FrameRecorder>)>>> =
            OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let mut cache = cache.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((cached_dir, recorder)) = cache.get(tag) {
            if cached_dir == &dir {
                return Some(Arc::clone(recorder));
            }
        }
        let recorder = Self::open(record_path(&dir, tag))?;
        cache.insert(tag.to_string(), (dir, Arc::clone(&recorder)));
        Some(recorder)
    }

    fn open(path: PathBuf) -> Option<Arc<Self>> {
        if let Some(parent) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                tracing::debug!(%error, path = %path.display(), "无法创建帧录制目录");
                return None;
            }
        }
        let file = match OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) => {
                tracing::debug!(%error, path = %path.display(), "无法创建帧录制文件");
                return None;
            }
        };
        Some(Arc::new(Self {
            writer: Mutex::new(BufWriter::new(file)),
            seq: AtomicU64::new(0),
            path,
        }))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 追加一帧；`direction` 只接受 `out` 或 `in`。
    pub fn record(&self, direction: &str, frame: &Value) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let line = serde_json::json!({ "seq": seq, "dir": direction, "frame": frame });
        let Ok(text) = serde_json::to_string(&line) else {
            return;
        };
        let mut writer = self
            .writer
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Err(error) = writeln!(writer, "{text}") {
            tracing::debug!(%error, "写入帧录制文件失败");
        }
        let _ = writer.flush();
    }

    /// 原始行：合法 JSON 记 `frame`，否则保留为 `{"raw": "..."}`。
    pub fn record_line(&self, direction: &str, line: &str) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        match serde_json::from_str::<Value>(trimmed) {
            Ok(frame) => self.record(direction, &frame),
            Err(_) => self.record(direction, &serde_json::json!({ "raw": trimmed })),
        }
    }
}

/// 文件名带上时间戳与进程内序号：同一毫秒内多次打开也不会落到同一文件。
fn record_path(dir: &Path, tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let ordinal = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        "{tag}-{stamp}-{}-{ordinal}.jsonl",
        std::process::id()
    ))
}

fn record_dir() -> Option<PathBuf> {
    let raw = std::env::var_os(RECORD_DIR_ENV)?;
    if raw.is_empty() {
        return None;
    }
    Some(PathBuf::from(raw))
}

/// ACP 写入端：把 Moon 实际写出的完整行记为 `out`。
pub struct RecordingWriter<W> {
    inner: W,
    recorder: Option<Arc<FrameRecorder>>,
    buffer: Vec<u8>,
}

impl<W> RecordingWriter<W> {
    pub fn new(inner: W, recorder: Option<Arc<FrameRecorder>>) -> Self {
        Self {
            inner,
            recorder,
            buffer: Vec::new(),
        }
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for RecordingWriter<W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let poll = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(written)) = &poll {
            if *written > 0 {
                let recorder = self.recorder.clone();
                let buffer = &mut self.buffer;
                buffer.extend_from_slice(&buf[..*written]);
                drain_lines(buffer, recorder.as_deref(), "out");
            }
        }
        poll
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        if !self.buffer.is_empty() {
            let rest = String::from_utf8_lossy(&self.buffer).into_owned();
            if let Some(recorder) = self.recorder.as_deref() {
                recorder.record_line("out", &rest);
            }
            self.buffer.clear();
        }
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// ACP 读取端：把 harness 实际写出的完整行记为 `in`。
pub struct RecordingReader<R> {
    inner: R,
    recorder: Option<Arc<FrameRecorder>>,
    buffer: Vec<u8>,
    eof_recorded: bool,
}

impl<R> RecordingReader<R> {
    pub fn new(inner: R, recorder: Option<Arc<FrameRecorder>>) -> Self {
        Self {
            inner,
            recorder,
            buffer: Vec::new(),
            eof_recorded: false,
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for RecordingReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &poll {
            let after = buf.filled().len();
            if after > before {
                let recorder = self.recorder.clone();
                let buffer = &mut self.buffer;
                buffer.extend_from_slice(&buf.filled()[before..after]);
                drain_lines(buffer, recorder.as_deref(), "in");
            } else if !self.eof_recorded {
                // EOF 时把不足一行的残留也保留下来，便于排查非 NDJSON 输出。
                self.eof_recorded = true;
                if !self.buffer.is_empty() {
                    let rest = String::from_utf8_lossy(&self.buffer).into_owned();
                    if let Some(recorder) = self.recorder.as_deref() {
                        recorder.record_line("in", &rest);
                    }
                    self.buffer.clear();
                }
            }
        }
        poll
    }
}

/// 从缓冲区切出完整行并录制；`\n` 之前的 `\r` 一并去掉。
fn drain_lines(buffer: &mut Vec<u8>, recorder: Option<&FrameRecorder>, direction: &str) {
    let Some(recorder) = recorder else {
        buffer.clear();
        return;
    };
    while let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
        let line: Vec<u8> = buffer.drain(..=position).collect();
        let line = String::from_utf8_lossy(&line);
        recorder.record_line(direction, line.trim_end_matches('\r'));
    }
}
