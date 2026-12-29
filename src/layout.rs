//! Translate VHS pixel settings to the PTY grid, including the historical
//! 5px insets and 15px scrollbar allowance.
use alacritty_terminal::grid::Dimensions;
use anyhow::{Context, Result, bail, ensure};

use crate::config::Settings;

#[derive(Debug, Clone, Copy)]
pub struct CellSize {
    pub w: u32,
    pub h: u32,
    pub baseline: i32,
    pub strike_y: i32,
    pub top: i32,
    pub left: i32,
    pub stroke: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub cols: u16,
    pub rows: u16,
    pub cell: CellSize,
    pub inset: u32,
    pub bar: u32,
}

impl Dimensions for Layout {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

impl Layout {
    pub fn new(s: &Settings, cell: CellSize) -> Result<Self> {
        let inset = s.padding + s.margin();
        let bar = s.bar_height();
        let mut width = s.width.unwrap_or(1200);
        let mut height = s.height.unwrap_or(600);
        ensure!(
            cell.w > 0 && cell.h > 0 && cell.w <= 65535 && cell.h <= 65535,
            "invalid cell dimensions"
        );
        let x = width.saturating_sub(2 * inset);
        let y = height.saturating_sub(2 * inset + bar);
        ensure!(
            x > 0 && y > 0,
            "dimensions must exceed {} x {} to fit padding, margin and window bar",
            2 * inset,
            2 * inset + bar
        );

        if s.columns.is_some() || s.rows.is_some() {
            // VHS estimates a cell from a sufficiently large viewport, then
            // corrects the estimate. Both axes use the same probe scale.
            let scale = [1, 2, 4, 8, 16, 32]
                .into_iter()
                .find(|&scale| {
                    fit(x * scale, cell.w, 25, 2) >= s.columns.unwrap_or(0)
                        && fit(y * scale, cell.h, 10, 1) >= s.rows.unwrap_or(0)
                })
                .context("could not fit requested grid after 6 attempts")?;
            if let Some(cols) = s.columns {
                width = resolve(cols, x * scale, cell.w, 25, 2, 2 * inset)?;
            }
            if let Some(rows) = s.rows {
                height = resolve(rows, y * scale, cell.h, 10, 1, 2 * inset + bar)?;
            }
        }
        // The encoder needs even dimensions. Rounding up one pixel can
        // make room for an extra cell. VHS sizes the PTY after rounding.
        let cols = fit(width - 2 * inset, cell.w, 25, 2);
        let rows = fit(height - 2 * inset - bar, cell.h, 10, 1);
        // Reject impossible allocations before constructing a PTY or a canvas.
        ensure!(
            u64::from(width) * u64::from(height) <= 64 * 1024 * 1024,
            "canvas exceeds 64 megapixels"
        );
        ensure!(
            u64::from(cols) * u64::from(rows) <= 2_000_000,
            "terminal grid is too large"
        );
        Ok(Self {
            width,
            height,
            cols: cols.try_into()?,
            rows: rows.try_into()?,
            cell,
            inset,
            bar,
        })
    }

    pub fn content_width(self) -> u32 {
        self.width - self.inset * 2
    }
    pub fn content_height(self) -> u32 {
        self.height - self.inset * 2 - self.bar
    }
    pub fn origin(self) -> (i32, i32) {
        (
            (self
                .content_width()
                .saturating_sub(u32::from(self.cols) * self.cell.w)
                / 2) as i32,
            (self
                .content_height()
                .saturating_sub(u32::from(self.rows) * self.cell.h)
                / 2) as i32,
        )
    }
}

fn fit(pixels: u32, cell: u32, extra: u32, min: u32) -> u32 {
    (pixels.saturating_sub(extra) / cell).max(min)
}

fn resolve(n: u32, probe: u32, cell: u32, extra: u32, min: u32, decoration: u32) -> Result<u32> {
    let estimated = f64::from(probe) / f64::from(fit(probe, cell, extra, min));
    let mut pixels = (estimated * f64::from(n)).round() as i64;
    for _ in 0..5 {
        let measured = fit(pixels.clamp(0, u32::MAX as i64) as u32, cell, extra, min);
        if measured == n {
            let total = (pixels + i64::from(decoration) + 1) & !1;
            ensure!(
                pixels > 0 && total <= 65535,
                "requested grid exceeds the maximum image dimension"
            );
            return Ok(total as u32);
        }
        pixels += (estimated * (f64::from(n) - f64::from(measured))).round() as i64;
    }
    bail!("could not resolve a viewport for the requested grid after 5 attempts")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(w: u32, h: u32) -> CellSize {
        CellSize {
            w,
            h,
            baseline: 18,
            strike_y: 12,
            left: 0,
            top: 0,
            stroke: 1,
        }
    }

    #[test]
    fn historical_dimensions() {
        assert_eq!(fit(1080, 13, 25, 2), 81);
        assert_eq!(fit(480, 25, 10, 1), 18);
        let s = Settings {
            rows: Some(24),
            columns: Some(110),
            ..Settings::default()
        };
        let layout = Layout::new(&s, cell(13, 23)).unwrap();
        assert_eq!((layout.width, layout.height), (1582, 682));
        assert_eq!((layout.cols, layout.rows), (110, 24));
    }

    #[test]
    fn grid_uses_the_final_even_canvas() {
        let mut s = Settings {
            rows: Some(19),
            columns: Some(81),
            padding: 8,
            ..Settings::default()
        };
        let layout = Layout::new(&s, cell(10, 19)).unwrap();
        assert_eq!((layout.width, layout.height), (860, 406));
        assert_eq!((layout.cols, layout.rows), (81, 20));

        // Doubling the probe for the height also changes the width estimate.
        s.rows = Some(59);
        let layout = Layout::new(&s, cell(10, 19)).unwrap();
        assert_eq!((layout.width, layout.height), (856, 1166));
        assert_eq!((layout.cols, layout.rows), (81, 60));

        let s = Settings {
            rows: Some(6),
            columns: Some(30),
            ..Settings::default()
        };
        let layout = Layout::new(&s, cell(13, 24)).unwrap();
        assert_eq!((layout.width, layout.height), (548, 298));
        assert_eq!((layout.cols, layout.rows), (31, 7));
    }

    #[test]
    fn reject_grids_that_exceed_the_probe_or_correction_limit() {
        let mut s = Settings {
            rows: Some(801),
            ..Settings::default()
        };
        let err = Layout::new(&s, cell(14, 25)).unwrap_err();
        assert!(err.to_string().contains("could not fit"));
        s.rows = Some(5);
        let err = Layout::new(&s, cell(14, 25)).unwrap_err();
        assert!(err.to_string().contains("could not resolve"));
    }
}
