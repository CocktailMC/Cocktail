//! 统一日志的实时输出层：跑马灯进度行（[`LiveLine`]）+ tracing 适配（[`CocktailFormat`]）。
//!
//! 输出目标统一为 stderr。运行中行在 TTY 上用 `\r` 原地刷新并在行尾追加跑马灯，
//! 由独立 `std::thread` 驱动——绝不在 tokio runtime 上阻塞。init 进程的 stdout
//! 是 RPC 通道，日志只能走 stderr，这里正是为此设计。

use std::fmt;

use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::Local;

use crate::logfmt::{self, Badge};

/// 跑马灯刷新周期。
const SPINNER_INTERVAL: Duration = Duration::from_millis(120);
/// 跑马灯条内宽与星块宽度。
const MARQUEE_WIDTH: usize = 16;
const MARQUEE_BLOCK: usize = 6;

const CLEAR: &[u8] = b"\r\x1b[2K";

#[derive(Default)]
struct Terminal {
    owner: u64,
    frame: String,
}

impl Terminal {
    fn record(&self, mut out: impl Write, line: &[u8]) -> std::io::Result<()> {
        if !self.frame.is_empty() {
            out.write_all(CLEAR)?;
        }
        out.write_all(line)?;
        out.write_all(self.frame.as_bytes())?;
        out.flush()
    }

    fn release(&mut self, id: u64, mut out: impl Write) {
        if self.owner == id {
            self.owner = 0;
            if !self.frame.is_empty() {
                self.frame.clear();
                let _ = out.write_all(CLEAR);
                let _ = out.flush();
            }
        }
    }
}

fn terminal() -> std::sync::MutexGuard<'static, Terminal> {
    static SCREEN: Mutex<Terminal> = Mutex::new(Terminal {
        owner: 0,
        frame: String::new(),
    });
    SCREEN.lock().unwrap_or_else(|err| err.into_inner())
}

fn next_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

fn json_mode() -> bool {
    static JSON: OnceLock<bool> = OnceLock::new();
    *JSON.get_or_init(|| {
        std::env::var("COCKTAIL_LOG_FORMAT").is_ok_and(|v| v.eq_ignore_ascii_case("json"))
    })
}

pub fn is_tty() -> bool {
    !json_mode()
        && std::io::stderr().is_terminal()
        && std::env::var("TERM").as_deref() != Ok("dumb")
}

fn render(json: bool, badge: Badge, source: &str, event: &str, kv: &[(String, String)]) -> String {
    if json {
        let level = if badge == Badge::Running {
            "RUNNING"
        } else {
            badge.text()
        };
        return serde_json::json!({
            "timestamp":Local::now().to_rfc3339(), "level":level, "source":source, "event":event,
            "fields":kv.iter().map(|(k,v)|(k,v)).collect::<std::collections::BTreeMap<_,_>>()
        })
        .to_string();
    }
    logfmt::render_line(Local::now(), badge, source, event, kv)
}

// tracing creates a writer per event. Commit only the complete record, even
// when a formatter writes the timestamp, fields and newline separately.
#[derive(Default)]
pub struct LogWriter(Vec<u8>);

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let result = terminal().record(std::io::stderr().lock(), &self.0);
        self.0.clear();
        result
    }
}

impl Drop for LogWriter {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

pub fn emit(badge: Badge, source: &str, event: &str, kv: Vec<(String, String)>) {
    let line = render(json_mode(), badge, source, event, &kv);
    let _ = writeln!(LogWriter::default(), "{line}");
}

/// 实时进度行句柄：TTY 上原地刷新（`\r` + 跑马灯），非 TTY 只打印静态行。
///
/// 内部跑马灯线程通过 `Drop` 保证 join，避免残留 `\r` 行。`LiveLine` 是 `Send`，
/// 可在 `tokio::spawn` 的 future 里创建并跨 `await` 持有。
pub struct LiveLine {
    id: u64,
    source: String,
    kv: Arc<Mutex<Vec<(String, String)>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    tty: bool,
}

impl LiveLine {
    /// 开一行运行中（[`Badge::Running`]）。
    pub fn begin(
        source: impl Into<String>,
        event: impl Into<String>,
        kv: Vec<(String, String)>,
    ) -> Self {
        let source = source.into();
        let event = event.into();
        let kv = Arc::new(Mutex::new(kv));
        let stop = Arc::new(AtomicBool::new(false));
        let tty = is_tty();
        let id = next_id();

        let handle = if tty {
            terminal().owner = id;
            let kv_c = Arc::clone(&kv);
            let stop_c = Arc::clone(&stop);
            Some(std::thread::spawn(move || {
                let mut tick = 0u64;
                while !stop_c.load(Ordering::Relaxed) {
                    let detail = kv_c
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|(k, _)| matches!(k.as_str(), "method" | "received" | "total"))
                        .map(|(_, v)| v.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    // Keep paths, URLs, control characters and long labels out of the live row.
                    let label: String = (if detail.is_empty() { &event } else { &detail })
                        .chars()
                        .filter(|c| c.is_ascii_graphic() || *c == ' ')
                        .take(32)
                        .collect();
                    {
                        let mut screen = terminal();
                        if screen.owner != id {
                            break;
                        }
                        screen.frame = format!(
                            "{} {label}",
                            logfmt::marquee(tick, MARQUEE_WIDTH, MARQUEE_BLOCK)
                        );
                        let mut err = std::io::stderr().lock();
                        let _ = err.write_all(CLEAR);
                        let _ = err.write_all(screen.frame.as_bytes());
                        let _ = err.flush();
                    }
                    tick = tick.wrapping_add(1);
                    std::thread::park_timeout(SPINNER_INTERVAL);
                }
            }))
        } else {
            // 非 TTY：只打一行静态 Running
            emit(Badge::Running, &source, &event, kv.lock().unwrap().clone());
            None
        };

        Self {
            id,
            source,
            kv,
            stop,
            handle,
            tty,
        }
    }

    /// 更新 kv（如 received/total），原地重绘。
    pub fn update(&self, kv: Vec<(String, String)>) {
        *self.kv.lock().unwrap() = kv;
    }

    /// 收尾为 DONE。
    pub fn done(self, event: impl Into<String>, kv: Vec<(String, String)>) {
        self.finish(Badge::Done, event.into(), kv);
    }

    /// 收尾为 WARN。
    pub fn warn(self, event: impl Into<String>, kv: Vec<(String, String)>) {
        self.finish(Badge::Warn, event.into(), kv);
    }

    /// 收尾为 FAIL；`error` 值一律加双引号，并带上此前的最新 kv。
    pub fn fail(self, event: impl Into<String>, error: &str) {
        let mut kv = self.kv.lock().unwrap().clone();
        kv.push(("error".to_string(), format!("\"{error}\"")));
        self.finish(Badge::Fail, event.into(), kv);
    }

    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            h.thread().unpark();
            let _ = h.join();
        }
    }

    /// 收尾：停线程后，若仍持有终端行则用最终行覆盖跑马灯行，否则退化为普通新行。
    fn finish(mut self, badge: Badge, event: String, kv: Vec<(String, String)>) {
        self.stop_and_join();
        self.release();
        emit(badge, &self.source, &event, kv);
    }

    fn release(&mut self) {
        if self.tty {
            terminal().release(self.id, std::io::stderr().lock());
            self.tty = false;
        }
    }
}

impl Drop for LiveLine {
    fn drop(&mut self) {
        self.stop_and_join();
        self.release();
    }
}

// ---------------------------------------------------------------------------
// tracing 适配
// ---------------------------------------------------------------------------

/// 把 tracing 事件渲染成统一格式：`[ts][ BADG ][source] event  k=v`。
///
/// 级别映射：ERROR→FAIL、WARN→WARN、INFO→INFO、DEBUG→DBUG、TRACE→TRCE。
/// 组件名用 `event.metadata().target()` 过 [`logfmt::source_name`]；message 字段作为
/// 事件名，其余字段作为 kv。
pub struct CocktailFormat;

#[derive(Default)]
struct FieldCollector {
    fields: Vec<(String, String)>,
}

impl tracing::field::Visit for FieldCollector {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.fields
            .push((field.name().to_string(), value.to_string()));
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        self.fields
            .push((field.name().to_string(), format!("{value:?}")));
    }
}

impl<S, N> tracing_subscriber::fmt::FormatEvent<S, N> for CocktailFormat
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    N: for<'a> tracing_subscriber::fmt::FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _ctx: &tracing_subscriber::fmt::FmtContext<'_, S, N>,
        mut writer: tracing_subscriber::fmt::format::Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        let badge = match *meta.level() {
            tracing::Level::ERROR => Badge::Fail,
            tracing::Level::WARN => Badge::Warn,
            tracing::Level::INFO => Badge::Info,
            tracing::Level::DEBUG => Badge::Debug,
            tracing::Level::TRACE => Badge::Trace,
        };
        let source = logfmt::source_name(meta.target());

        let mut collector = FieldCollector::default();
        event.record(&mut collector);
        let mut event_name = String::new();
        let mut kv = Vec::new();
        for (name, value) in collector.fields {
            if name == "message" {
                event_name = value;
            } else {
                kv.push((name, value));
            }
        }

        let line = render(json_mode(), badge, &source, &event_name, &kv);
        writeln!(writer, "{line}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn log_clears_and_restores_only_the_current_frame() {
        let mut out = Vec::new();
        let mut screen = Terminal {
            owner: 2,
            frame: "progress".into(),
        };
        screen.release(1, &mut out);
        screen.record(&mut out, b"short\n").unwrap();
        screen.release(2, &mut out);
        screen.record(&mut out, b"plain\n").unwrap();
        assert_eq!(out, b"\r\x1b[2Kshort\nprogress\r\x1b[2Kplain\n");
    }

    #[test]
    fn json_records_have_no_terminal_sequences() {
        let line = render(
            true,
            Badge::Running,
            "rpc",
            "request.running",
            &[("value".into(), "a\nb".into())],
        );
        assert!(!line.contains(['\n', '\r', '\x1b', '*']));
        let record: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(record["fields"]["value"], "a\nb");
    }
}
