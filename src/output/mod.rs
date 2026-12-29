mod animation;
pub mod file;
mod video;

use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::Result;

use crate::check_cancelled;
use crate::config::Plan;
use crate::layout::Layout;
use crate::render::{Renderer, canvas::Canvas, fonts::Fonts};
use crate::timeline::Timeline;
use file::Staged;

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
    let mut renderer = Renderer::new(&plan.settings, layout, fonts)?;
    for (path, snapshot) in &timeline.shots {
        plan.check()?;
        if !quiet {
            eprintln!("Creating {}...", path.display());
        }
        renderer.draw(&timeline.load(*snapshot)?);
        let file = Staged::new(path)?;
        let mut writer = BufWriter::new(file.file()?);
        renderer.composed.png(&mut writer)?;
        writer.flush()?;
        drop(writer);
        file.commit()?;
    }
    let rate = f64::from(plan.settings.fps) * plan.settings.speed;
    let mut gif = plan
        .outputs
        .gif
        .as_deref()
        .map(|path| {
            if !quiet {
                eprintln!("Creating {}...", path.display());
            }
            animation::Animation::new(path, layout.width, layout.height, rate)
        })
        .transpose()?;
    let mut video = video::Video::start(plan, layout, quiet)?;
    let mut frame_no = 1;
    if let Some(dir) = &plan.outputs.frames {
        fs::create_dir_all(dir)?;
    }
    for run in &timeline.runs {
        plan.check()?;
        renderer.draw(&timeline.load(run.frame)?);
        if let Some(dir) = &plan.outputs.frames {
            write_frames(dir, frame_no, run.ticks, &renderer.text, &renderer.cursor)?;
        }
        if let Some(gif) = &mut gif {
            gif.push(&renderer.composed, run.ticks)?;
        }
        if let Some(video) = &mut video {
            video.push(&renderer.composed, run.ticks)?;
        }
        frame_no += run.ticks;
    }
    if let Some(video) = video {
        video.finish()?;
    }
    if let Some(gif) = gif {
        gif.finish()?;
    }
    Ok(())
}

fn write_frames(dir: &Path, first: u64, count: u64, text: &Canvas, cursor: &Canvas) -> Result<()> {
    for (layer, canvas) in [("text", text), ("cursor", cursor)] {
        let mut bytes = Vec::new();
        canvas.png(&mut bytes)?;
        for i in first..first + count {
            check_cancelled()?;
            let f = Staged::new(&dir.join(format!("frame-{layer}-{i:05}.png")))?;
            f.file()?.write_all(&bytes)?;
            f.commit()?;
        }
    }
    Ok(())
}
