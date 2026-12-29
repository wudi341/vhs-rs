use std::path::PathBuf;
use std::sync::Arc;

use crate::terminal::Snapshot;

/// A run holds all identical consecutive samples, irrespective of the FPS.
/// Rendering and encoding happen after recording to keep the PTY clock stable.
pub struct Run {
    pub frame: Arc<Snapshot>,
    pub ticks: u64,
}

#[derive(Default)]
pub struct Timeline {
    pub runs: Vec<Run>,
    pub shots: Vec<(PathBuf, Arc<Snapshot>)>,
}

impl Timeline {
    pub fn push(&mut self, frame: Arc<Snapshot>) {
        if let Some(last) = self.runs.last_mut()
            && Arc::ptr_eq(&last.frame, &frame)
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
        let mut offset = ((percent % 100. / 100. * total as f64).ceil() as u64) % total;
        for (index, run) in self.runs.iter_mut().enumerate() {
            if offset < run.ticks {
                if offset > 0 {
                    run.ticks -= offset;
                    let before = Run {
                        frame: run.frame.clone(),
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
