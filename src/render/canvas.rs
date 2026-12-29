use std::io::{BufReader, Write};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use swash::scale::image::{Content, Image};

use crate::theme::Rgb8;

pub type Pixel = [u8; 4];

pub fn opaque([r, g, b]: Rgb8) -> Pixel {
    [r, g, b, 255]
}

pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Pixel>,
}

impl Canvas {
    pub fn new(width: u32, height: u32, color: Pixel) -> Self {
        Self {
            width,
            height,
            pixels: vec![color; width as usize * height as usize],
        }
    }

    pub fn row_mut(&mut self, y: u32) -> &mut [Pixel] {
        let start = (y * self.width) as usize;
        &mut self.pixels[start..start + self.width as usize]
    }

    pub fn rect(&mut self, x: i32, y: i32, width: u32, height: u32, color: Rgb8) {
        let end_x = (x + width as i32).clamp(0, self.width as i32) as usize;
        let end_y = (y + height as i32).clamp(0, self.height as i32);
        let start_x = x.max(0) as usize;
        if start_x >= end_x {
            return;
        }
        for row in y.max(0)..end_y {
            self.row_mut(row as u32)[start_x..end_x].fill(opaque(color));
        }
    }

    pub fn blend(&mut self, x: i32, y: i32, color: Rgb8, alpha: u8) {
        if x < 0 || x >= self.width as i32 || y < 0 || y >= self.height as i32 || alpha == 0 {
            return;
        }
        let px = &mut self.pixels[y as usize * self.width as usize + x as usize];
        if alpha == 255 || px[3] == 0 {
            *px = [color[0], color[1], color[2], alpha];
            return;
        }
        let a = u16::from(alpha);
        for i in 0..3 {
            px[i] = ((u16::from(color[i]) * a + u16::from(px[i]) * (255 - a) + 127) / 255) as u8;
        }
    }

    pub fn glyph(&mut self, x: i32, y: i32, image: &Image, fg: Rgb8) {
        let width = image.placement.width as usize;
        if width == 0 {
            return;
        }
        match image.content {
            Content::Mask => {
                for (dy, row) in image.data.chunks_exact(width).enumerate() {
                    for (dx, &alpha) in row.iter().enumerate() {
                        self.blend(x + dx as i32, y + dy as i32, fg, alpha);
                    }
                }
            }
            Content::Color | Content::SubpixelMask => {
                for (dy, row) in image.data.chunks_exact(width * 4).enumerate() {
                    for (dx, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                        self.blend(
                            x + dx as i32,
                            y + dy as i32,
                            [pixel[0], pixel[1], pixel[2]],
                            pixel[3],
                        );
                    }
                }
            }
        }
    }

    pub fn png(&self, writer: impl Write) -> Result<()> {
        let mut encoder = png::Encoder::new(writer, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(self.pixels.as_flattened())?;
        writer.finish()?;
        Ok(())
    }

    pub fn background(path: &Path, width: u32, height: u32) -> Result<Self> {
        let path = path
            .canonicalize()
            .with_context(|| format!("cannot open margin image {}", path.display()))?;
        let mut dst = Self::new(width, height, [0, 0, 0, 255]);
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("png"))
        {
            dst.load_png(&path)?;
        } else {
            // For other image formats reuse the optional video decoder.
            let result = Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-i"])
                .arg(&path)
                .args([
                    "-vf",
                    &format!("scale={width}:{height}"),
                    "-frames:v",
                    "1",
                    "-pix_fmt",
                    "rgba",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .output()
                .context("non-PNG margin images require ffmpeg")?;
            let bytes = dst.pixels.as_flattened_mut();
            ensure!(
                result.status.success() && result.stdout.len() == bytes.len(),
                "cannot decode margin image: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            bytes.copy_from_slice(&result.stdout);
            for px in &mut dst.pixels {
                px[3] = 255;
            }
        }
        Ok(dst)
    }

    fn load_png(&mut self, path: &Path) -> Result<()> {
        let mut decoder = png::Decoder::new(BufReader::new(std::fs::File::open(path)?));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info()?;
        let size = reader
            .output_buffer_size()
            .context("invalid PNG dimensions")?;
        ensure!(size <= 256 * 1024 * 1024, "margin image too large");
        let mut data = vec![0; size];
        let info = reader.next_frame(&mut data)?;
        let channels = info.color_type.samples();
        let sample = |x: usize, y: usize| {
            let i = (y * info.width as usize + x) * channels;
            if channels < 3 {
                [data[i]; 3]
            } else {
                [data[i], data[i + 1], data[i + 2]]
            }
        };
        // Sample at pixel centers. The margin is scaled only once per tape.
        let axis = |n: u32, src: u32, dst: u32| {
            let v = ((n as f32 + 0.5) * src as f32 / dst as f32 - 0.5).clamp(0., (src - 1) as f32);
            (v.floor() as usize, v.ceil() as usize, v.fract())
        };
        for y in 0..self.height {
            let (top, bottom, ty) = axis(y, info.height, self.height);
            for x in 0..self.width {
                let (left, right, tx) = axis(x, info.width, self.width);
                let (a, b, c, d) = (
                    sample(left, top),
                    sample(right, top),
                    sample(left, bottom),
                    sample(right, bottom),
                );
                let rgb = std::array::from_fn(|i| {
                    let high = f32::from(a[i]) * (1. - tx) + f32::from(b[i]) * tx;
                    let low = f32::from(c[i]) * (1. - tx) + f32::from(d[i]) * tx;
                    (high * (1. - ty) + low * ty).round() as u8
                });
                self.row_mut(y)[x as usize] = opaque(rgb);
            }
        }
        Ok(())
    }
}
