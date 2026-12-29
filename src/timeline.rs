use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::terminal::{Cursor, Snapshot};
use crate::theme::Theme;

/// Bound the grid cache on very long recordings or frequently changing TUIs.
/// The compact index, current screen, glyphs and render buffers are separate.
const GRID_CACHE_BYTES: usize = 16 * 1024 * 1024;

enum Frame {
    Memory(Arc<Snapshot>),
    OnDisk {
        offset: u64,
        len: usize,
        colors: Arc<Theme>,
        cursor: Option<Cursor>,
    },
}

/// A run holds all identical consecutive samples, irrespective of the FPS.
/// Rendering and encoding happen after recording to keep the PTY clock stable.
#[derive(Clone, Copy)]
pub struct Run {
    pub frame: usize,
    pub ticks: u64,
}

#[derive(Default)]
pub struct Timeline {
    pub runs: Vec<Run>,
    pub shots: Vec<(PathBuf, usize)>,
    /// The upstream encoder moves the first N PNG pairs to the end without
    /// renumbering the remaining files. The new sequence starts at N + 1.
    pub skipped_prefix: u64,
    frames: Vec<Frame>,
    resident: usize,
    spool: Option<File>,
}

impl Timeline {
    /// Record each distinct screen only once. Most tapes never need a file.
    pub fn store(&mut self, frame: &Arc<Snapshot>, previous: Option<&Snapshot>) -> Result<usize> {
        let id = self.frames.len();
        let size = frame
            .rows
            .iter()
            .enumerate()
            .filter(|(i, r)| {
                let repeated = *i > 0 && Arc::ptr_eq(r, &frame.rows[*i - 1]);
                let retained = previous.is_some_and(|p| {
                    Arc::ptr_eq(r, &p.rows[*i])
                        || p.rows.get(i + 1).is_some_and(|next| Arc::ptr_eq(r, next))
                });
                !repeated && !retained
            })
            .map(|(_, r)| std::mem::size_of_val(r.as_ref()))
            .sum::<usize>()
            + std::mem::size_of_val(frame.rows.as_slice());
        if self.spool.is_none() && self.resident + size <= GRID_CACHE_BYTES {
            self.resident += size;
            self.frames.push(Frame::Memory(frame.clone()));
        } else {
            if self.spool.is_none() {
                self.spool = Some(tempfile::tempfile().context("cannot spool terminal frames")?);
            }
            let file = self.spool.as_mut().unwrap();
            let offset = file.stream_position()?;
            let bytes = postcard::to_allocvec(&frame.rows)?;
            file.write_all(&bytes)
                .context("cannot save terminal frame")?;
            self.frames.push(Frame::OnDisk {
                offset,
                len: bytes.len(),
                colors: frame.colors.clone(),
                cursor: frame.cursor,
            });
        }
        Ok(id)
    }

    pub fn load(&self, id: usize) -> Result<Arc<Snapshot>> {
        match &self.frames[id] {
            Frame::Memory(frame) => Ok(frame.clone()),
            Frame::OnDisk {
                offset,
                len,
                colors,
                cursor,
            } => {
                let mut file = self.spool.as_ref().context("missing frame spool")?;
                file.seek(SeekFrom::Start(*offset))?;
                let mut bytes = vec![0; *len];
                file.read_exact(&mut bytes)?;
                Ok(Arc::new(Snapshot {
                    rows: postcard::from_bytes(&bytes)?,
                    colors: colors.clone(),
                    cursor: *cursor,
                }))
            }
        }
    }

    pub fn push(&mut self, frame: usize) {
        if let Some(last) = self.runs.last_mut()
            && last.frame == frame
        {
            last.ticks += 1;
        } else {
            self.runs.push(Run { frame, ticks: 1 });
        }
    }

    pub fn rotate(&mut self, percent: f64) {
        let total: u64 = self.runs.iter().map(|r| r.ticks).sum();
        if total == 0 || percent == 0. {
            return;
        }
        let mut offset = ((percent / 100. * total as f64).ceil() as u64) % total;
        self.skipped_prefix = offset;
        for (index, run) in self.runs.iter_mut().enumerate() {
            if offset < run.ticks {
                if offset > 0 {
                    run.ticks -= offset;
                    let before = Run {
                        frame: run.frame,
                        ticks: offset,
                    };
                    self.runs.insert(index, before);
                    self.runs.rotate_left(index + 1);
                } else {
                    self.runs.rotate_left(index);
                }
                return;
            }
            offset -= run.ticks;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::term::cell::Cell;

    #[test]
    fn rotations_preserve_holds_and_wrap_at_the_boundary() {
        let mut line = Timeline::default();
        for id in [0, 0, 1, 1, 1, 2] {
            line.push(id);
        }
        assert_eq!(line.runs.len(), 3);
        line.rotate(50.);
        assert_eq!(line.skipped_prefix, 3);
        assert_eq!(
            line.runs
                .iter()
                .map(|r| (r.frame, r.ticks))
                .collect::<Vec<_>>(),
            [(1, 2), (2, 1), (0, 2), (1, 1)]
        );
        line.rotate(100.);
        line.rotate(33.);
        assert_eq!(line.runs[0].frame, 2);
        assert_eq!(line.runs.iter().map(|r| r.ticks).sum::<u64>(), 6);
    }

    #[test]
    fn spilled_cells_round_trip_in_nonsequential_order() {
        let mut line = Timeline {
            resident: GRID_CACHE_BYTES,
            ..Timeline::default()
        };
        let make = |c| {
            let mut cell = Cell {
                c,
                flags: crate::terminal::OVERLINE,
                ..Cell::default()
            };
            cell.push_zerowidth('\u{0301}');
            Arc::new(Snapshot {
                rows: vec![Arc::from([cell])],
                colors: Arc::new(Theme::default()),
                cursor: None,
            })
        };
        let (a, b) = (make('a'), make('b'));
        line.store(&a, None).unwrap();
        line.store(&b, Some(&a)).unwrap();
        assert!(line.spool.is_some());
        assert!(*line.load(1).unwrap() == *b);
        assert!(*line.load(0).unwrap() == *a);
    }
}
