use base64::{Engine as _, engine::general_purpose::STANDARD};
use ratatui::{Frame, layout::Rect, widgets::Paragraph};
use std::{
    env,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

enum Content {
    Text(String),
    Image(Vec<u8>),
    Displayed,
}

struct Render {
    child: Child,
    output: Receiver<io::Result<Vec<u8>>>,
    graphics: bool,
}

impl Drop for Render {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) struct PagePreview {
    selected: Option<(PathBuf, u32)>,
    area: Rect,
    cell: (u32, u32),
    graphics: bool,
    render: Option<Render>,
    content: Content,
    image_visible: bool,
}

impl PagePreview {
    pub(crate) fn new() -> Self {
        let term = env::var("TERM").unwrap_or_default();
        Self {
            graphics: env::var_os("TMUX").is_none()
                && (matches!(term.as_str(), "xterm-ghostty" | "xterm-kitty")
                    || env::var_os("TERM_PROGRAM").is_some_and(|value| value == "ghostty")),
            selected: None,
            area: Rect::default(),
            cell: (8, 16),
            render: None,
            content: Content::Text(String::new()),
            image_visible: false,
        }
    }

    pub(crate) fn update(&mut self, selected: Option<(&Path, u32)>, area: Rect) {
        let selected = selected.filter(|_| !area.is_empty());
        if self.area == area && self.selected.as_ref().map(|(p, n)| (p.as_path(), *n)) == selected {
            return;
        }
        self.render = None;
        self.area = area;
        self.selected = selected.map(|(path, page)| (path.to_owned(), page));
        self.content = Content::Text(String::new());
        if selected.is_some() {
            if let Ok(size) = crossterm::terminal::window_size()
                && size.columns > 0
                && size.rows > 0
                && size.width >= size.columns
                && size.height >= size.rows
            {
                self.cell = (
                    (size.width / size.columns).into(),
                    (size.height / size.rows).into(),
                );
            }
            self.start(self.graphics);
        }
    }

    fn start(&mut self, graphics: bool) {
        let (path, page) = self.selected.as_ref().expect("selected PDF");
        let page = page.to_string();
        let mut command = Command::new(if graphics { "pdftoppm" } else { "pdftotext" });
        command.args(["-f", &page, "-l", &page]);
        if graphics {
            let pixels = (u32::from(self.area.width) * self.cell.0)
                .max(u32::from(self.area.height) * self.cell.1)
                .clamp(1, 2048);
            command
                .args(["-singlefile", "-png", "-scale-to", &pixels.to_string()])
                .arg(path);
        } else {
            command
                .args(["-layout", "-nopgbrk", "-enc", "UTF-8"])
                .arg(path)
                .arg("-");
        }
        match crate::terminate_with_parent(&mut command)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
        {
            Ok(mut child) => {
                let mut stdout = child.stdout.take().expect("piped preview");
                let (sender, output) = mpsc::channel();
                thread::spawn(move || {
                    let mut data = Vec::new();
                    let result = stdout.read_to_end(&mut data).map(|_| data);
                    let _ = sender.send(result);
                });
                self.render = Some(Render {
                    child,
                    output,
                    graphics,
                });
                self.content = Content::Text("Loading page…".into());
            }
            Err(_) if graphics => self.start(false),
            Err(error) => self.content = Content::Text(format!("Could not preview page: {error}")),
        }
    }

    pub(crate) fn poll(&mut self) -> bool {
        let Some(job) = &self.render else {
            return false;
        };
        let data = match job.output.try_recv() {
            Ok(result) => result.ok(),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        let mut job = self.render.take().unwrap();
        let data = data.filter(|_| job.child.wait().is_ok_and(|status| status.success()));
        if job.graphics {
            if let Some(data) = data.filter(|data| png_size(data).is_some()) {
                self.content = Content::Image(data);
            } else {
                self.start(false);
            }
        } else if let Some(data) = data {
            let text: String = String::from_utf8_lossy(&data)
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                .collect();
            self.content = Content::Text(text);
        } else {
            self.content = Content::Text("Could not read this PDF page.".into());
        }
        true
    }

    pub(crate) fn draw(&self, frame: &mut Frame, area: Rect) {
        if let Content::Text(text) = &self.content {
            frame.render_widget(Paragraph::new(text.as_str()), area);
        }
    }

    pub(crate) fn after_draw(&mut self) -> io::Result<()> {
        let mut out = io::stdout().lock();
        if self.image_visible && !matches!(self.content, Content::Displayed) {
            delete_image(&mut out)?;
            self.image_visible = false;
        }
        if let Content::Image(data) = &self.content {
            let (width, height) = png_size(data).unwrap();
            let (cols, rows) = fit_cells(width, height, self.cell, self.area);
            let x = self.area.x + (self.area.width - cols) / 2;
            let y = self.area.y + (self.area.height - rows) / 2;
            write!(out, "\x1b7\x1b[{};{}H", u32::from(y) + 1, u32::from(x) + 1)?;
            // Kitty allows at most 4096 base64 bytes in each transmission chunk.
            let mut chunks = data.chunks(3072).peekable();
            let mut first = true;
            while let Some(chunk) = chunks.next() {
                write!(out, "\x1b_G")?;
                if first {
                    write!(
                        out,
                        "a=T,f=100,i={},c={cols},r={rows},C=1,q=2,",
                        std::process::id()
                    )?;
                    first = false;
                }
                write!(
                    out,
                    "m={};{}\x1b\\",
                    u8::from(chunks.peek().is_some()),
                    STANDARD.encode(chunk)
                )?;
            }
            write!(out, "\x1b8")?;
            self.content = Content::Displayed;
            self.image_visible = true;
        }
        out.flush()
    }
}

fn delete_image(out: &mut impl Write) -> io::Result<()> {
    write!(out, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", std::process::id())
}

impl Drop for PagePreview {
    fn drop(&mut self) {
        if self.image_visible {
            let mut out = io::stdout().lock();
            let _ = delete_image(&mut out).and_then(|()| out.flush());
        }
    }
}

fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.get(..8)? != b"\x89PNG\r\n\x1a\n" || data.get(12..16)? != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn fit_cells(width: u32, height: u32, cell: (u32, u32), area: Rect) -> (u16, u16) {
    let width_in_cells = f64::from(width) / f64::from(cell.0);
    let height_in_cells = f64::from(height) / f64::from(cell.1);
    let scale =
        (f64::from(area.width) / width_in_cells).min(f64::from(area.height) / height_in_cells);
    (
        (scale * width_in_cells).round().max(1.0) as u16,
        (scale * height_in_cells).round().max(1.0) as u16,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_landscape_and_portrait_pages_inside_preview() {
        let pane = Rect::new(5, 4, 50, 15);
        assert_eq!(fit_cells(400, 200, (8, 16), pane), (50, 13));
        assert_eq!(fit_cells(200, 400, (8, 16), pane), (15, 15));
        assert_eq!(fit_cells(1, 400, (8, 16), pane), (1, 15));
    }
}
