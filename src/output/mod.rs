mod animation;
pub mod file;
mod video;

use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Result, ensure};

use crate::config::{Cancellation, Plan};
use crate::layout::Layout;
use crate::render::{Renderer, canvas::Canvas, fonts::Fonts};
use crate::timeline::Timeline;
use file::Staged;

// The VHS v2 FFmpeg pipeline presents frames on the 25 Hz clock of its
// auxiliary streams. Set Framerate still controls PTY samples and PNG layers.
const OUTPUT_FPS: u64 = 25;

/// Exclusive end of a run on the output clock. setpts truncates to whole
/// input ticks *before* resampling. If two ticks share a timestamp, the first
/// is displayed at the boundary and the later one only after it. At EOF
/// the last PTS is inclusive, even at 1 FPS or with slow playback.
fn presentation_end(ticks: u64, fps: u32, speed: f64, last: bool) -> Result<u64> {
    let pts = |tick: u64| (tick as f64 / speed) as u64;
    let current = pts(ticks - 1);
    let next = pts(ticks);
    let fps = u64::from(fps);
    let end = if last || current == next {
        (current.saturating_mul(OUTPUT_FPS) / fps).saturating_add(1)
    } else {
        next.saturating_mul(OUTPUT_FPS).div_ceil(fps)
    };
    ensure!(
        end <= OUTPUT_FPS * 86400 * 365,
        "recording duration exceeds one year"
    );
    Ok(end)
}

pub fn save(
    plan: &Plan,
    layout: Layout,
    fonts: Fonts,
    timeline: &Timeline,
    quiet: bool,
) -> Result<()> {
    if timeline.shots.is_empty() && timeline.runs.is_empty() {
        return Ok(());
    }
    let mut renderer = Renderer::new(&plan.settings, layout, fonts, &plan.cancellation)?;
    for (path, snapshot) in &timeline.shots {
        plan.check()?;
        renderer.draw(&timeline.load(*snapshot)?);
        let file = Staged::new(path)?;
        let mut writer = BufWriter::new(file.file()?);
        renderer.composed.png(&mut writer)?;
        writer.flush()?;
        drop(writer);
        plan.check()?;
        file.commit()?;
    }
    let mut gif = plan
        .outputs
        .gif
        .as_deref()
        .map(|path| {
            if !quiet {
                crate::console::status(format_args!("Creating {}...", path.display()));
            }
            animation::Animation::new(path, layout.width, layout.height)
        })
        .transpose()?;
    let mut video = video::Video::start(plan, layout, quiet)?;
    let mut ticks = 0;
    let mut written = 0;
    if let Some(dir) = &plan.outputs.frames {
        fs::create_dir_all(dir)?;
    }
    for (index, run) in timeline.runs.iter().enumerate() {
        plan.check()?;
        let first = 1 + timeline.skipped_prefix + ticks;
        ticks += run.ticks;
        let frames = if gif.is_some() || video.is_some() {
            let end = presentation_end(
                ticks,
                plan.settings.fps,
                plan.settings.speed,
                index + 1 == timeline.runs.len(),
            )?;
            let count = end - written;
            written = end;
            count
        } else {
            0
        };
        if frames == 0 && plan.outputs.frames.is_none() {
            continue;
        }
        renderer.draw(&timeline.load(run.frame)?);
        if let Some(dir) = &plan.outputs.frames {
            write_frames(
                dir,
                first,
                run.ticks,
                &renderer.text,
                &renderer.cursor,
                &plan.cancellation,
            )?;
        }
        if frames > 0 {
            if let Some(gif) = &mut gif {
                gif.push(&renderer.composed, frames, &plan.cancellation)?;
            }
            if let Some(video) = &mut video {
                video.push(&renderer.composed, frames)?;
            }
        }
    }
    if let Some(video) = video {
        video.finish()?;
    }
    if let Some(gif) = gif {
        plan.check()?;
        gif.finish()?;
    }
    Ok(())
}

fn write_frames(
    dir: &Path,
    first: u64,
    count: u64,
    text: &Canvas,
    cursor: &Canvas,
    cancel: &Cancellation,
) -> Result<()> {
    for (layer, canvas) in [("text", text), ("cursor", cursor)] {
        let mut bytes = Vec::new();
        canvas.png(&mut bytes)?;
        for i in first..first + count {
            cancel.check()?;
            let f = Staged::new(&dir.join(format!("frame-{layer}-{i:05}.png")))?;
            f.file()?.write_all(&bytes)?;
            f.commit()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_clock_matches_reference_frames_and_duplicate_timestamps() {
        // Input frame counts from VHS v2.0.1 PNG sequences, with the sizes
        // of the corresponding decoded GIF streams. No wall clock involved.
        for (fps, speed, ticks, count) in [
            (1, 1., 3, 51),
            (4, 1., 13, 76),
            (10, 1., 14, 33),
            (24, 1., 30, 31),
            (30, 1., 40, 33),
            (50, 1., 55, 28),
            (60, 1., 63, 26),
            (100, 1., 115, 29),
            (15, 2., 20, 16),
            (60, 2., 76, 16),
            (10, 0.5, 14, 66),
            (25, 0.5, 34, 67),
        ] {
            assert_eq!(presentation_end(ticks, fps, speed, true).unwrap(), count);
        }
        let selected = |fps, speed| {
            let mut frames = Vec::new();
            for i in 0..12 {
                let end = presentation_end(i + 1, fps, speed, i == 11).unwrap();
                frames.resize(end as usize, i);
            }
            frames
        };
        assert_eq!(selected(50, 1.), [0, 2, 4, 6, 8, 10]);
        assert_eq!(selected(25, 2.), [0, 2, 4, 6, 8, 10]);
        assert_eq!(selected(30, 2.), [0, 3, 5, 7, 9]);
        assert_eq!(selected(60, 1.), [0, 2, 4, 7, 9]);
        assert!(presentation_end(2, 1, 1e-25, true).is_err());
    }
}
