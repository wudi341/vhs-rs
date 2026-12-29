//! Native GIF encoder. Quantize only the pixels that changed. A short key
//! press usually fits an exact local palette and a one- or two-cell rectangle.
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Result, ensure};
use gif::{Encoder, Frame, Repeat};

use super::file::Staged;
use crate::render::canvas::{Canvas, Pixel};
use crate::theme::Rgb8;

pub struct Animation {
    output: Staged,
    encoder: Encoder<BufWriter<File>>,
    previous: Vec<Pixel>,
    last_indices: Vec<u8>,
    last_lzw: Vec<u8>,
    rate: f64,
    ticks: u64,
    written_cs: u64,
}

impl Animation {
    pub fn new(path: &Path, width: u32, height: u32, rate: f64) -> Result<Self> {
        let output = Staged::new(path)?;
        let mut encoder = Encoder::new(
            BufWriter::new(output.file()?),
            width as u16,
            height as u16,
            &[],
        )?;
        encoder.set_repeat(Repeat::Infinite)?;
        Ok(Self {
            output,
            encoder,
            previous: vec![[0; 4]; width as usize * height as usize],
            last_indices: Vec::new(),
            last_lzw: Vec::new(),
            rate,
            ticks: 0,
            written_cs: 0,
        })
    }

    pub fn push(&mut self, image: &Canvas, ticks: u64) -> Result<()> {
        // Round cumulative time, not each frame. At high playback speeds
        // skip samples shorter than the GIF time base.
        self.ticks += ticks;
        let end = (self.ticks as f64 * 100. / self.rate).round().max(1.) as u64;
        let mut delay = end.saturating_sub(self.written_cs);
        if delay == 0 {
            return Ok(());
        }
        ensure!(
            delay <= 100 * 86400 * 365,
            "GIF frame duration exceeds one year"
        );
        let mut frame = difference(&mut self.previous, image);
        loop {
            frame.delay = delay.min(u16::MAX as u64) as u16;
            delay -= u64::from(frame.delay);
            self.write(frame)?;
            if delay == 0 {
                break;
            }
            frame = hold();
        }
        self.written_cs = end;
        Ok(())
    }

    // GIF LZW encodes only the indices. When a TUI recolors an otherwise
    // identical region we can keep the compressed bytes and swap the palette.
    fn write(&mut self, frame: Frame<'_>) -> Result<()> {
        if frame.buffer.len() < 16 * 1024 {
            self.encoder.write_frame(&frame)?;
            return Ok(());
        }
        if self.last_indices != frame.buffer.as_ref() {
            self.last_indices = frame.buffer.into_owned();
            let mut raw = Frame {
                buffer: Cow::Borrowed(&self.last_indices),
                ..Frame::default()
            };
            raw.make_lzw_pre_encoded();
            self.last_lzw = raw.buffer.into_owned();
        }
        self.encoder.write_lzw_pre_encoded_frame(&Frame {
            buffer: Cow::Borrowed(&self.last_lzw),
            ..frame
        })?;
        Ok(())
    }

    pub fn finish(self) -> Result<()> {
        self.encoder.into_inner()?.flush()?;
        self.output.commit()
    }
}

fn hold() -> Frame<'static> {
    Frame {
        width: 1,
        height: 1,
        transparent: Some(0),
        palette: Some(vec![0; 6]),
        buffer: Cow::Borrowed(&[0]),
        ..Frame::default()
    }
}

fn difference(previous: &mut [Pixel], current: &Canvas) -> Frame<'static> {
    let stride = current.width as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (stride, current.height as usize, 0, 0);
    for (y, (prev, now)) in previous
        .chunks_exact(stride)
        .zip(current.pixels.chunks_exact(stride))
        .enumerate()
    {
        if prev == now {
            continue;
        }
        y0 = y0.min(y);
        y1 = y + 1;
        if x0 > 0
            && let Some(x) = prev[..x0].iter().zip(&now[..x0]).position(|(a, b)| a != b)
        {
            x0 = x;
        }
        if x1 < stride
            && let Some(x) = prev[x1..].iter().zip(&now[x1..]).rposition(|(a, b)| a != b)
        {
            x1 += x + 1;
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return hold();
    }
    let (w, h) = (x1 - x0, y1 - y0);
    // Quantize through a repeatable view. This avoids another full-size
    // RGBA buffer on a complete screen refresh.
    let pixels =
        previous
            .chunks_exact(stride)
            .zip(current.pixels.chunks_exact(stride))
            .skip(y0)
            .take(h)
            .flat_map(|(old, new)| {
                old[x0..x1].iter().zip(&new[x0..x1]).map(|(before, after)| {
                    if before == after { [0; 4] } else { *after }
                })
            });
    let (palette, buffer) = quantize(pixels, w * h);
    for y in y0..y1 {
        let start = y * stride + x0;
        previous[start..start + w].copy_from_slice(&current.pixels[start..start + w]);
    }
    Frame {
        top: y0 as u16,
        left: x0 as u16,
        width: w as u16,
        height: h as u16,
        palette: Some(palette),
        buffer: Cow::Owned(buffer),
        transparent: Some(0),
        ..Frame::default()
    }
}

fn quantize(pixels: impl Iterator<Item = Pixel> + Clone, len: usize) -> (Vec<u8>, Vec<u8>) {
    let mut palette = vec![0, 0, 0];
    let mut indices = Vec::with_capacity(len);
    let mut map = HashMap::new();
    let (mut last, mut index) = ([0; 4], 0u8);
    let exact = pixels.clone().try_for_each(|p| {
        if p != last {
            index = if p[3] == 0 {
                0
            } else if let Some(&n) = map.get(&p) {
                n
            } else {
                if palette.len() == 768 {
                    return Err(());
                }
                let n = (palette.len() / 3) as u8;
                palette.extend_from_slice(&p[..3]);
                map.insert(p, n);
                n
            };
            last = p;
        }
        indices.push(index);
        Ok(())
    });
    if exact.is_ok() {
        (palette, indices)
    } else {
        reduce(pixels, indices)
    }
}

#[derive(Clone, Copy, Default)]
struct Bin {
    sum: [u64; 3],
    count: u64,
}

impl Bin {
    fn mean(&self) -> Rgb8 {
        self.sum.map(|s| ((s + self.count / 2) / self.count) as u8)
    }
}

fn bucket([r, g, b, _]: Pixel) -> usize {
    (usize::from(r >> 3) << 10) | (usize::from(g >> 3) << 5) | usize::from(b >> 3)
}

struct Region {
    bins: Vec<usize>,
    axis: usize,
    priority: u64,
}

impl Region {
    fn new(bins: Vec<usize>, histogram: &[Bin]) -> Self {
        let mut low = [255; 3];
        let mut high = [0; 3];
        let mut count = 0;
        for &i in &bins {
            let c = histogram[i].mean();
            count += histogram[i].count;
            for k in 0..3 {
                low[k] = low[k].min(c[k]);
                high[k] = high[k].max(c[k]);
            }
        }
        let ranges = [0, 1, 2].map(|i| u64::from(high[i] - low[i]));
        let axis = (0..3).max_by_key(|&i| ranges[i]).unwrap();
        let priority = ranges[axis].pow(2) * (count as f64).sqrt().ceil() as u64;
        Self {
            bins,
            axis,
            priority,
        }
    }
}

// Bounded histogram for antialiased text, color emoji and image margins.
// Split the most visually varied region until the local table fits.
fn reduce(pixels: impl Iterator<Item = Pixel> + Clone, mut indices: Vec<u8>) -> (Vec<u8>, Vec<u8>) {
    let mut histogram = vec![Bin::default(); 1 << 15];
    let mut used = Vec::new();
    for p in pixels.clone() {
        if p[3] == 0 {
            continue;
        }
        let i = bucket(p);
        let bin = &mut histogram[i];
        if bin.count == 0 {
            used.push(i);
        }
        bin.count += 1;
        for (sum, component) in bin.sum.iter_mut().zip(p) {
            *sum += u64::from(component);
        }
    }
    let mut regions = vec![Region::new(used, &histogram)];
    while regions.len() < 255 {
        let Some((i, _)) = regions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.priority > 0)
            .max_by_key(|(_, r)| r.priority)
        else {
            break;
        };
        let Region { mut bins, axis, .. } = regions.swap_remove(i);
        bins.sort_unstable_by_key(|&b| histogram[b].mean()[axis]);
        let min = histogram[bins[0]].mean()[axis];
        let max = histogram[*bins.last().unwrap()].mean()[axis];
        let pivot = min + (max - min) / 2;
        let split = bins.partition_point(|&b| histogram[b].mean()[axis] <= pivot);
        let right = bins.split_off(split);
        regions.push(Region::new(bins, &histogram));
        regions.push(Region::new(right, &histogram));
    }
    let mut lookup = vec![0; 1 << 15];
    let mut palette = vec![0, 0, 0];
    for region in regions {
        let index = (palette.len() / 3) as u8;
        let mut total = Bin::default();
        for i in region.bins {
            lookup[i] = index;
            total.count += histogram[i].count;
            for c in 0..3 {
                total.sum[c] += histogram[i].sum[c];
            }
        }
        palette.extend_from_slice(&total.mean());
    }
    indices.clear();
    indices.extend(pixels.map(|p| if p[3] == 0 { 0 } else { lookup[bucket(p)] }));
    (palette, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difference_uses_minimum_rectangle_and_transparency() {
        let mut canvas = Canvas::new(12, 9, [22, 22, 22, 255]);
        let mut previous = canvas.pixels.clone();
        canvas.rect(4, 3, 1, 1, [255, 0, 0]);
        canvas.rect(6, 4, 1, 1, [0, 255, 0]);
        let frame = difference(&mut previous, &canvas);
        assert_eq!(
            (frame.left, frame.top, frame.width, frame.height),
            (4, 3, 3, 2)
        );
        assert_eq!(frame.buffer.as_ref(), [1, 0, 0, 0, 0, 2]);
        assert_eq!(previous, canvas.pixels);
        let same = difference(&mut previous, &canvas);
        assert_eq!(same.buffer.as_ref(), [0]);
    }

    #[test]
    fn large_palette_is_bounded_and_deterministic() {
        let pixels: Vec<_> = (0..4096)
            .map(|v| [(v & 255) as u8, (v >> 4) as u8, (v % 43) as u8, 255])
            .collect();
        let (palette, indices) = quantize(pixels.iter().copied(), pixels.len());
        assert_eq!(palette.len(), 768);
        assert!(indices.iter().all(|&i| i > 0));
        assert_eq!(
            (palette, indices),
            quantize(pixels.iter().copied(), pixels.len())
        );
    }

    #[test]
    fn cumulative_timing_and_long_idle_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.gif");
        let mut gif = Animation::new(&path, 16, 8, 24.).unwrap();
        let mut image = Canvas::new(16, 8, [4, 4, 4, 255]);
        for i in 0..24 {
            image.rect(i % 16, 0, 1, 1, [0, i as u8, 0]);
            gif.push(&image, 1).unwrap();
        }
        gif.push(&image, 24 * 700).unwrap();
        gif.finish().unwrap();
        let mut decoder = gif::DecodeOptions::new()
            .read_info(File::open(path).unwrap())
            .unwrap();
        let mut cs = 0;
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            cs += u32::from(frame.delay);
        }
        assert_eq!(cs, 70_100);
    }

    #[test]
    fn palette_changes_keep_compressed_indices_and_decode_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("palette.gif");
        let mut encoder = Animation::new(&path, 200, 100, 25.).unwrap();
        let colors = [[5, 55, 245, 255], [200, 0, 10, 255], [45, 160, 100, 255]];
        let mut cached = None;
        for color in colors {
            let img = Canvas::new(200, 100, color);
            encoder.push(&img, 1).unwrap();
            assert!(!encoder.last_lzw.is_empty());
            assert_eq!(
                encoder.last_lzw,
                *cached.get_or_insert_with(|| encoder.last_lzw.clone())
            );
        }
        encoder.finish().unwrap();
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = options.read_info(File::open(path).unwrap()).unwrap();
        for color in colors {
            let frame = decoder.read_next_frame().unwrap().unwrap();
            assert_eq!(frame.delay, 4);
            assert_eq!(frame.buffer.len(), 200 * 100 * 4);
            assert!(
                frame
                    .buffer
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|px| *px == color)
            );
        }
        assert!(decoder.read_next_frame().unwrap().is_none());
    }
}
