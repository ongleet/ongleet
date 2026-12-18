//! All C handles stay on the creating thread. Only owned bytes cross its boundary.
use ghostty_vt::{
    fmt::{Format, Formatter, FormatterOptions},
    screen::Screen,
    selection::Selection,
    terminal::{Event, Options, Terminal},
    terminal::{Point, PointCoordinate},
};

pub(super) struct Engine(Terminal);

impl Engine {
    pub fn new(cols: u16, rows: u16) -> Result<Self, String> {
        let mut vt = Terminal::new(Options {
            cols,
            rows,
            max_scrollback: 16 << 20,
        })
        .map_err(|e| e.to_string())?;
        vt.set_scrollback_max_lines(Some(2000))
            .map_err(|e| e.to_string())?;
        Ok(Self(vt))
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<u8> {
        self.0.vt_write(data);
        let mut replies = Vec::new();
        for event in self.0.events() {
            if let Event::PtyWrite(bytes) = event {
                if replies.len() + bytes.len() <= 8192 {
                    replies.extend(bytes);
                }
            }
        }
        replies
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), String> {
        self.0.resize(cols, rows, 0, 0).map_err(|e| e.to_string())
    }

    pub fn snapshot(&self, vt: bool) -> Result<Snapshot, String> {
        // Ghostty prunes whole pages. Restrict the exported range exactly.
        let rows = self.0.rows().map_err(|e| e.to_string())?;
        let cols = self.0.cols().map_err(|e| e.to_string())?;
        let end = self.0.total_rows().map_err(|e| e.to_string())?;
        let total = end.min(2000 + usize::from(rows));
        let point = |x, y| {
            self.0
                .grid_ref(Point::Screen(PointCoordinate { x, y }))
                .map_err(|e| e.to_string())
        };
        let range = Selection::new(
            point(0, (end - total) as u32)?,
            point(cols - 1, (end - 1) as u32)?,
            false,
        );
        let options = if vt {
            FormatterOptions::new()
                .with_format(Format::Vt)
                .with_modes(true)
                .with_cursor(true)
                .with_style(true)
                .with_scrolling_region(true)
                .with_keyboard(true)
                .with_palette(true)
                .with_hyperlink(true)
        } else {
            FormatterOptions::new().with_trim(true)
        };
        let mut formatter =
            Formatter::new(&self.0, options.with_selection(&range)).map_err(|e| e.to_string())?;
        let size = formatter.format_len().map_err(|e| e.to_string())?;
        if size > super::REPLAY_LIMIT {
            return Err("Terminal snapshot exceeds 4 MiB".into());
        }
        let mut bytes = vec![0; size];
        let written = formatter
            .format_buf(&mut bytes)
            .map_err(|e| e.to_string())?;
        bytes.truncate(written);
        Ok(Snapshot {
            bytes,
            cols: self.0.cols().map_err(|e| e.to_string())?,
            rows: self.0.rows().map_err(|e| e.to_string())?,
            total,
            alternate: self.0.active_screen().map_err(|e| e.to_string())? == Screen::Alternate,
        })
    }
}

pub(super) struct Snapshot {
    pub bytes: Vec<u8>,
    pub cols: u16,
    pub rows: u16,
    pub total: usize,
    pub alternate: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_reference_trace() {
        let mut vt = Engine::new(80, 24).unwrap();
        for byte in "split: café λ 🙂".bytes() {
            vt.feed(&[byte]);
        }
        let first = vt.snapshot(false).unwrap();
        assert_eq!(
            String::from_utf8(first.bytes).unwrap().lines().next(),
            Some("split: café λ 🙂")
        );
        vt.feed(b"\x1b[?1049hALT");
        assert!(vt.snapshot(false).unwrap().alternate);
        vt.feed(b"\x1b[?1049l\x1b[?1000h\x1b[?1006h\x1b[?2004h");
        assert!(vt.0.is_mouse_tracking().unwrap());
        assert!(vt.feed(b"\x1b[6n").ends_with(b"R"));
        assert!(!vt.snapshot(false).unwrap().alternate);
        vt.resize(100, 32).unwrap();
        let image = vt.snapshot(true).unwrap();
        assert_eq!((image.cols, image.rows), (100, 32));
        assert!(String::from_utf8_lossy(&image.bytes).contains("split: café λ 🙂"));
    }

    #[test]
    fn large_stream() {
        let mut vt = Engine::new(80, 24).unwrap();
        let block = "0123456789abcd\r\n".repeat(1024);
        for _ in 0..6400 {
            vt.feed(block.as_bytes());
        }
        vt.feed(b"final-marker");
        let image = vt.snapshot(false).unwrap();
        assert!(image.total <= 2024, "{}", image.total);
        assert!(String::from_utf8_lossy(&image.bytes).contains("final-marker"));
    }
}

use std::sync::mpsc;

// The flow mutex serializes feeds, resizes and reconnect snapshots. CLI
// readers clone this handle and release the registry before formatting.
#[derive(Clone)]
pub(crate) struct Worker(mpsc::SyncSender<Task>);
type Task = Box<dyn FnOnce(&mut Engine) + Send>;

impl Worker {
    pub fn start(cols: u16, rows: u16) -> Result<Self, String> {
        let (sender, receiver) = mpsc::sync_channel::<Task>(1);
        let (init, ready) = mpsc::channel();
        std::thread::Builder::new()
            .name("terminal-vt".into())
            .spawn(move || match Engine::new(cols, rows) {
                Ok(mut engine) => {
                    let _ = init.send(Ok(()));
                    for job in receiver {
                        job(&mut engine);
                    }
                }
                Err(error) => {
                    let _ = init.send(Err(error));
                }
            })
            .map_err(|e| e.to_string())?;
        ready.recv().map_err(|e| e.to_string())??;
        Ok(Self(sender))
    }

    fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Engine) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (reply, result) = mpsc::channel();
        self.0
            .send(Box::new(move |engine| {
                let _ = reply.send(f(engine));
            }))
            .map_err(|_| "Terminal emulator stopped")?;
        result.recv().map_err(|_| "Terminal emulator stopped")?
    }

    pub fn feed(&self, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
        self.call(move |engine| Ok(engine.feed(&bytes)))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        self.call(move |engine| engine.resize(cols, rows))
    }

    pub(super) fn restore(&self) -> Result<Snapshot, String> {
        self.call(|engine| engine.snapshot(true))
    }

    pub fn state(&self, lines: usize, status: super::Status) -> Result<serde_json::Value, String> {
        use serde_json::json;
        let image = self.call(|engine| engine.snapshot(false))?;
        let text = String::from_utf8(image.bytes).map_err(|e| e.to_string())?;
        let mut output = Vec::new();
        let mut budget = 48 * 1024;
        for line in text.rsplit('\n').take(lines) {
            let cost = json!(line).to_string().len() + 1;
            if cost > budget {
                break;
            }
            budget -= cost;
            output.push(line.trim_end_matches('\r'));
        }
        output.reverse();
        let status = json!(status);
        Ok(json!({
            "summary": format!("Terminal {}", status["state"].as_str().unwrap_or_default()),
            "data": {"lines": output, "status":status, "cols":image.cols,"rows":image.rows,
                "screen":if image.alternate {"alternate"} else {"normal"},
                "replaying":false, "totalLines":image.total, "returnedLines":output.len(),
                "truncated":output.len()<image.total},
            "observedAt":null, "stale":false
        }))
    }
}
