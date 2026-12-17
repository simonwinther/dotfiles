//! Downsample ordinary clipboard PNGs by scanline. A large photo never needs
//! a full-resolution pixel buffer or an ImageMagick disk cache.
use std::{
    fs::{self, OpenOptions},
    io::BufReader,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};
use tiny_skia::Pixmap;

/// Prefer already cached previews, then small screenshots over large photos.
pub fn priority(source: &str) -> (bool, u64) {
    let cached = super::path(source, "preview").is_some_and(|path| path.is_file());
    (!cached, fs::metadata(source).map_or(u64::MAX, |m| m.len()))
}

pub fn preview(source: &str, cancelled: &impl Fn() -> bool) -> Option<Pixmap> {
    let target = super::path(source, "preview");
    if let Some(image) = target.as_deref().and_then(super::read) {
        return Some(image);
    }
    let (image, resized) = decode(source, cancelled)?;
    if resized
        && !cancelled()
        && let Some(target) = target
    {
        let _ = cache(&target, &image);
    }
    Some(image)
}

fn decode(source: &str, cancelled: &impl Fn() -> bool) -> Option<(Pixmap, bool)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(source)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 64 * 1024 * 1024 {
        return None;
    }
    let mut decoder = png::Decoder::new_with_limits(
        BufReader::new(file),
        png::Limits {
            bytes: 8 * 1024 * 1024,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let (width, height) = decoder.read_header_info().ok()?.size();
    if width > 16384 || height > 16384 || width * height > 64 * 1024 * 1024 {
        return None;
    }

    // Leave orientation, animation and interlacing to the existing converter.
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.interlaced || info.animation_control.is_some() || info.exif_metadata.is_some() {
        return None;
    }
    if width <= 1440 && height <= 720 {
        return Some((crate::assets::png(source)?, false));
    }
    let reduce = match reader.output_color_type().0 {
        png::ColorType::Rgb => reduce_row::<3>,
        png::ColorType::Rgba => reduce_row::<4>,
        _ => return None,
    };
    let scale = (1440.0 / width as f64).min(720.0 / height as f64);
    let w = (width as f64 * scale).round().max(1.0) as u32;
    let h = (height as f64 * scale).round().max(1.0) as u32;
    let mut image = Pixmap::new(w, h)?;

    // Integrate each source pixel's coverage in integer units. Each output
    // pixel covers width * height units, including fractional edge samples.
    let mut line = vec![[0u32; 4]; w as usize];
    let mut sums = vec![[0u64; 4]; w as usize];
    let mut output = image.data_mut().as_chunks_mut::<4>().0.iter_mut();
    let mut remaining_y = height;
    let divisor = u64::from(width * height) * 255;
    for _ in 0..height {
        if cancelled() {
            return None;
        }
        let row = reader.next_row().ok()??;
        reduce(row.data(), &mut line, width);
        let mut dy = h;
        while dy > 0 {
            let weight = remaining_y.min(dy);
            for (sum, color) in sums.iter_mut().zip(&line) {
                for (value, &component) in sum.iter_mut().zip(color) {
                    *value += u64::from(weight) * u64::from(component);
                }
            }
            dy -= weight;
            remaining_y -= weight;
            if remaining_y == 0 {
                remaining_y = height;
                for sum in &mut sums {
                    for (byte, value) in output.next()?.iter_mut().zip(sum) {
                        *byte = ((*value + divisor / 2) / divisor) as u8;
                        *value = 0;
                    }
                }
            }
        }
    }
    reader.finish().ok()?;
    Some((image, true))
}

// A source pixel spans at most two output columns when shrinking.
fn reduce_row<const N: usize>(source: &[u8], line: &mut [[u32; 4]], width: u32) {
    let step = line.len() as u32;
    let mut remaining = width;
    let mut sum = [0; 4];
    let mut x = 0;
    for pixel in source.as_chunks::<N>().0 {
        let a = pixel.get(3).copied().unwrap_or(255) as u32;
        let color = [
            pixel[0] as u32 * a,
            pixel[1] as u32 * a,
            pixel[2] as u32 * a,
            255 * a,
        ];
        let weight = remaining.min(step);
        for (total, value) in sum.iter_mut().zip(color) {
            *total += weight * value;
        }
        remaining -= weight;
        if remaining == 0 {
            line[x] = sum;
            x += 1;
            let spill = step - weight;
            sum = color.map(|value| spill * value);
            remaining = width - spill;
        }
    }
}

fn cache(target: &Path, image: &Pixmap) -> anyhow::Result<()> {
    let directory = target.parent().unwrap();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    anyhow::ensure!(
        directory.symlink_metadata()?.is_dir(),
        "Invalid thumbnail directory"
    );
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    let mut encoder = png::Encoder::new(&mut file, image.width(), image.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fastest);
    let mut writer = encoder.write_header()?;
    if image.pixels().iter().all(|pixel| pixel.is_opaque()) {
        writer.write_image_data(image.data())?;
    } else {
        writer.write_image_data(&image.clone().take_demultiplied())?;
    }
    writer.finish()?;
    file.persist(target)?;

    // Match desktopctl's shared least-recently-used cache limit.
    let mut entries: Vec<_> = fs::read_dir(directory)?
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "png"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    entries.sort_unstable_by_key(|(time, _)| std::cmp::Reverse(*time));
    for (_, old) in entries.into_iter().skip(256) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs::File};

    fn fixture(
        width: u32,
        height: u32,
        color: png::ColorType,
        pixels: &[u8],
    ) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut encoder = png::Encoder::new(file.as_file(), width, height);
        encoder.set_color(color);
        encoder.set_compression(png::Compression::Fastest);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(pixels).unwrap();
        writer.finish().unwrap();
        file
    }

    #[test]
    fn large_rgb_is_cancellable_and_retains_the_whole_portrait() {
        let (width, height) = (1203, 1604);
        let mut data = vec![0; width * height * 3];
        let half = data.len() / 2;
        data[..half].fill(255);
        let file = fixture(width as u32, height as u32, png::ColorType::Rgb, &data);
        let path = file.path().to_str().unwrap();
        let rows = Cell::new(0);
        assert!(
            decode(path, &|| {
                rows.set(rows.get() + 1);
                rows.get() == 5
            })
            .is_none()
        );
        assert_eq!(rows.get(), 5);
        let (image, resized) = decode(path, &|| false).unwrap();
        assert!(resized);
        assert_eq!((image.width(), image.height()), (540, 720));
        assert_eq!(image.pixel(0, 0).unwrap().red(), 255);
        assert_eq!(image.pixel(539, 719).unwrap().red(), 0);
        assert!(image.pixels().iter().all(|pixel| pixel.is_opaque()));
    }

    #[test]
    fn non_integer_reduction_shares_boundary_pixels_between_columns() {
        let data = [255, 0, 0, 0, 255, 0, 0, 0, 255].repeat(720);
        let file = fixture(2160, 1, png::ColorType::Rgb, &data);
        let (image, _) = decode(file.path().to_str().unwrap(), &|| false).unwrap();
        assert_eq!((image.width(), image.height()), (1440, 1));
        assert_eq!(image.data(), [170, 85, 0, 255, 0, 85, 170, 255].repeat(720));
    }

    #[test]
    fn translucent_edges_are_averaged_in_premultiplied_color() {
        let data = [255, 0, 0, 255, 0, 255, 0, 0].repeat(1440);
        let file = fixture(2880, 1, png::ColorType::Rgba, &data);
        let (image, _) = decode(file.path().to_str().unwrap(), &|| false).unwrap();
        assert_eq!((image.width(), image.height()), (1440, 1));
        assert!(
            image
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [128, 0, 0, 128])
        );
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("preview.png");
        cache(&target, &image).unwrap();
        assert_eq!(crate::assets::png(&target).unwrap().data(), image.data());
        assert_eq!(
            target.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            directory.path().metadata().unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[test]
    fn small_images_keep_their_dimensions_and_invalid_inputs_fall_back() {
        let file = fixture(2, 1, png::ColorType::Rgb, &[1, 2, 3, 4, 5, 6]);
        let path = file.path().to_str().unwrap();
        let (image, resized) = decode(path, &|| false).unwrap();
        assert!(!resized);
        assert_eq!(image.data(), &[1, 2, 3, 255, 4, 5, 6, 255]);
        fs::write(path, b"not a PNG").unwrap();
        assert!(decode(path, &|| false).is_none());
        let wide = fixture(16385, 1, png::ColorType::Rgb, &vec![0; 16385 * 3]);
        assert!(decode(wide.path().to_str().unwrap(), &|| false).is_none());
        File::create(path)
            .unwrap()
            .set_len(64 * 1024 * 1024 + 1)
            .unwrap();
        assert!(decode(path, &|| false).is_none());
    }
}
