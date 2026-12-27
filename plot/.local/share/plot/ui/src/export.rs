//! Pictures of a sheet as files.
use crate::{
    engine::{Drawing, Engine, Job, Row, Stage},
    graph::{Graph, Legend},
    paint::{Brush, Rect, ink},
    theme::Palette,
};
use anyhow::{Context, Result, bail, ensure};
use gtk::prelude::*;
use plot_core::{program::stopped, sheet::Line, view::Spot};
use std::{fs, io::Write, path::Path};

pub struct Export<'a> {
    pub rows: &'a [Row],
    pub stage: Stage,
    /// In pixels, before the scale.
    pub size: Spot,
    pub scale: f64,
    /// Where the middle of the graph appears.
    pub middle: Spot,
    pub palette: Palette,
    pub pi: bool,
    pub legend: bool,
}

/// The middle of what a large legend leaves free, beside it or below it.
pub fn middle(size: Spot, lines: &[Line], rows: &[Row]) -> Spot {
    let [width, height] = size;
    let context = pangocairo::FontMap::default().create_context();
    let card = Legend::new(&context, lines, rows).map_or(Rect::default(), |legend| legend.card);
    // Typing another letter should hardly ever move the graph.
    let half = |covered: f64, whole: f64| ((covered / 60.0).ceil() * 60.0 + whole) / 2.0;
    if card.right() < width / 3.0 || card.bottom() < height / 3.0 {
        [width / 2.0, height / 2.0]
    } else if card.right() < 0.55 * width {
        [half(card.right(), width), height / 2.0]
    } else if card.bottom() < 0.55 * height {
        [width / 2.0, half(card.bottom(), height)]
    } else {
        [width / 2.0, height / 2.0]
    }
}

impl Export<'_> {
    fn job(&self) -> Job {
        Job {
            rows: self.rows.to_vec(),
            stage: self.stage,
            size: self.size,
            density: self.scale,
            middle: self.middle,
            rough: false,
            play: None,
            strong: vec![],
            palette: self.palette,
            fit: None,
        }
    }

    fn show(&self, cr: &cairo::Context, drawing: &Drawing) {
        ink(cr, self.palette.background, 1.0);
        let _ = cr.paint();
        let context = pangocairo::FontMap::default().create_context();
        let graph = Graph {
            brush: Brush::on(cr),
            context: &context,
            palette: &self.palette,
            density: self.scale,
            room: Rect::new(0.0, 0.0, self.size[0], self.size[1]),
            pi: self.pi,
            strong: &[],
        };
        graph.draw(drawing, &self.stage);
        let legend = self
            .legend
            .then(|| Legend::new(&context, &drawing.lines, self.rows));
        if let Some(legend) = legend.flatten() {
            legend.draw(cr, &self.palette, &drawing.colors);
        }
    }

    pub fn image(&self, engine: &mut Engine) -> Result<cairo::ImageSurface> {
        self.paint(&engine.draw(&self.job()))
    }
    pub fn paint(&self, drawing: &Drawing) -> Result<cairo::ImageSurface> {
        let [width, height] = self.size.map(|v| (v * self.scale).round() as i32);
        let surface = cairo::ImageSurface::create(cairo::Format::Rgb24, width, height)?;
        let cr = cairo::Context::new(&surface)?;
        cr.scale(self.scale, self.scale);
        self.show(&cr, drawing);
        Ok(surface)
    }

    /// Write a picture in the format that the file's ending asks for.
    pub fn save(&self, engine: &mut Engine, path: &Path) -> Result<()> {
        let kind = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_lowercase();
        let [width, height] = self.size.map(|v| v * self.scale);
        let mut data = vec![];
        match kind.as_str() {
            "png" => png(&mut self.image(engine)?, &mut data)?,
            "svg" => {
                let surface = cairo::SvgSurface::for_stream(width, height, data)?;
                data = self.vector(engine, &surface, |s| s.finish_output_stream())?;
                data = titled(data, self.rows)?;
            }
            "pdf" => {
                let surface = cairo::PdfSurface::for_stream(width, height, data)?;
                data = self.vector(engine, &surface, |s| s.finish_output_stream())?;
            }
            _ => bail!("Unknown format, so end the name in .png, .svg or .pdf"),
        }
        ensure!(!stopped(), "This takes too long to draw");
        replace(path, &data).with_context(|| format!("Cannot write {}", path.display()))
    }

    fn vector<S: AsRef<cairo::Surface>>(
        &self,
        engine: &mut Engine,
        surface: &S,
        finish: impl FnOnce(&S) -> Result<Box<dyn std::any::Any>, cairo::StreamWithError>,
    ) -> Result<Vec<u8>> {
        // Surfaces in space are pictures even in vector files, so give them enough pixels.
        let detail = if matches!(self.stage, Stage::Space(_)) {
            2.5
        } else {
            self.scale
        };
        let export = Export {
            scale: detail,
            ..*self
        };
        let cr = cairo::Context::new(surface)?;
        cr.scale(self.scale, self.scale);
        export.show(&cr, &engine.draw(&export.job()));
        drop(cr);
        let stream = finish(surface).map_err(|e| e.error)?;
        Ok(*stream
            .downcast::<Vec<u8>>()
            .map_err(|_| anyhow::anyhow!("The picture was lost"))?)
    }
}

/// Name the picture after its formulas, for screen readers and for searching.
fn titled(svg: Vec<u8>, rows: &[Row]) -> Result<Vec<u8>> {
    let text = String::from_utf8(svg)?;
    let formulas = rows
        .iter()
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let formulas = formulas
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let start = text
        .find("<svg")
        .and_then(|at| Some(at + text[at..].find('>')? + 1));
    let start = start.context("The picture is not an SVG file")?;
    Ok(format!(
        "{}\n<title>{formulas}</title>{}",
        &text[..start],
        &text[start..]
    )
    .into_bytes())
}

/// Write a file completely or not at all.
pub fn replace(path: &Path, data: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .context("The name is missing")?
        .to_string_lossy();
    let part = path.with_file_name(format!(".{name}.{}", std::process::id()));
    let written = fs::File::create(&part).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&part, path)
    });
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    Ok(written?)
}

pub fn png(surface: &mut cairo::ImageSurface, out: impl Write) -> Result<()> {
    surface.flush();
    let (width, height, stride) = (
        surface.width() as usize,
        surface.height() as usize,
        surface.stride() as usize,
    );
    let data = surface.data()?;
    let mut pixels = Vec::with_capacity(width * height * 3);
    for row in data.chunks(stride).take(height) {
        for pixel in row[..width * 4].as_chunks::<4>().0 {
            let pixel = u32::from_ne_bytes(*pixel);
            pixels.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
    }
    let mut encoder = png::Encoder::new(out, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(())
}
