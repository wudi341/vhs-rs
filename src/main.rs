mod config;
mod console;
mod ffmpeg;
mod interactive;
mod keys;
mod layout;
mod output;
mod pty;
mod recorder;
mod render;
mod ssh;
mod tape;
mod terminal;
mod theme;
mod timeline;

use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, ensure};
use clap::{ArgAction, CommandFactory, Parser, Subcommand};
use clap_complete::Shell;

use config::Plan;
use layout::Layout;
use render::fonts::Fonts;

static CANCELLED: AtomicBool = AtomicBool::new(false);

fn check_cancelled() -> Result<()> {
    ensure!(!CANCELLED.load(Ordering::Relaxed), "recording cancelled");
    Ok(())
}

#[derive(Parser)]
#[command(
    name = "vhs",
    version=concat!("version v",env!("CARGO_PKG_VERSION")),
    about = "Script and record a terminal session using a VHS tape.",
    disable_version_flag = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,

    /// Tape file, with optional .tape extension. Read standard input with -.
    #[arg(value_name = "FILE")]
    file: Option<PathBuf>,

    /// Override video outputs (.gif, .mp4, .webm). Repeatable, accepts comma-separated paths.
    #[arg(short, long, value_name = "FILE", value_delimiter = ',')]
    output: Vec<PathBuf>,

    /// Publish the resulting GIF to vhs.charm.sh.
    #[arg(short, long)]
    publish: bool,

    /// Suppress progress messages.
    #[arg(short, long, global = true)]
    quiet: bool,

    /// Print version information.
    #[arg(short='v', short_alias='V', long, action=ArgAction::Version)]
    version: (),
}

#[derive(Subcommand)]
enum Action {
    /// Create a sample .tape file.
    New { name: String },
    /// Validate one or more tapes or globs without executing them.
    Validate {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// List available terminal themes.
    Themes {
        #[arg(long, hide = true)]
        markdown: bool,
    },
    /// Print the Tape command reference.
    #[command(alias = "man")]
    Manual,
    /// Record an interactive session to a tape on stdout.
    Record {
        #[arg(short, long)]
        shell: Option<String>,
    },
    /// Publish a GIF to vhs.charm.sh.
    Publish { gif: PathBuf },
    /// Serve VHS over SSH.
    Serve,
    /// Generate shell completions.
    #[command(hide = true)]
    Completion { shell: Shell },
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    // In single-session mode we own all child processes. Avoid inheriting
    // orphaned jobs into a long-running SSH server with concurrent sessions.
    #[cfg(target_os = "linux")]
    let _reaper = matches!(cli.command, None | Some(Action::Record { .. })).then(pty::Reaper::new);
    match run(cli) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(io::stderr(), "{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    // The global quiet flag remains usable on either side of a subcommand.
    ensure!(
        cli.command.is_none() || (cli.file.is_none() && cli.output.is_empty() && !cli.publish),
        "a tape file, --output and --publish cannot be combined with a subcommand"
    );
    match cli.command {
        Some(Action::New { name }) => {
            let base = name.strip_suffix(".tape").unwrap_or(&name);
            let path = format!("{base}.tape");
            let output = format!("{base}.gif");
            let quoted = quote_path(&output)?;
            let template = include_str!("../examples/demo.tape").replacen("demo.gif", &quoted, 1);
            let dest = Path::new(&path);
            if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
                ensure!(parent.is_dir(), "cannot create {path}: missing directory");
            }
            let file = output::file::Staged::new(dest)?;
            file.file()?.write_all(template.as_bytes())?;
            file.commit()?;
            if !cli.quiet {
                writeln!(io::stderr(), "Created {path}")?;
            }
        }
        Some(Action::Validate { files }) => validate(&files)?,
        Some(Action::Themes { markdown }) => {
            if !cli.quiet {
                let mut out = io::stderr().lock();
                if markdown {
                    writeln!(out, "# Themes\n")?;
                }
                for name in theme::names() {
                    if markdown {
                        writeln!(out, "* `{name}`")?;
                    } else {
                        writeln!(out, "{name}")?;
                    }
                }
            }
        }
        Some(Action::Manual) => manual()?,
        Some(Action::Completion { shell }) => {
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "vhs", &mut script);
            io::stdout().write_all(&script)?;
        }
        Some(Action::Record { shell }) => {
            ctrlc::set_handler(|| CANCELLED.store(true, Ordering::Relaxed))?;
            interactive::record(shell)?;
        }
        Some(Action::Publish { gif }) => ssh::publish(&gif, cli.quiet)?,
        Some(Action::Serve) => ssh::serve(cli.quiet)?,
        None => {
            let (name, input) = match cli.file {
                Some(name) if name != Path::new("-") => {
                    if !cli.quiet {
                        console::status(format_args!("File: {}", name.display()));
                    }
                    let mut path = name.into_os_string();
                    if !path.to_string_lossy().ends_with(".tape") {
                        path.push(".tape");
                    }
                    let path = PathBuf::from(path);
                    let input = read_tape(&path)?;
                    (path, input)
                }
                _ => {
                    if io::stdin().is_terminal() {
                        Cli::command().print_help()?;
                        return Ok(());
                    }
                    let mut input = String::new();
                    io::stdin().read_to_string(&mut input)?;
                    (PathBuf::from("<stdin>"), input)
                }
            };
            let commands = tape::parse(&name, &input)?;
            let plan = Plan::build(commands, &cli.output, cli.quiet)?;
            ctrlc::set_handler(|| CANCELLED.store(true, Ordering::Relaxed))?;
            render_plan(&plan, cli.quiet)?;
            if !cli.quiet && !cli.publish && std::env::var_os("VHS_PUBLISH").is_none() {
                console::hint();
            }
            if (cli.publish || std::env::var("VHS_PUBLISH").as_deref() == Ok("true"))
                && let Some(file) = &plan.outputs.gif
            {
                ssh::publish(file, cli.quiet)?;
            }
        }
    }
    Ok(())
}

fn render_plan(plan: &Plan, quiet: bool) -> Result<()> {
    let (fonts, cell) = Fonts::new(&plan.settings)?;
    let layout = Layout::new(&plan.settings, cell)?;
    let timeline = recorder::record(plan, layout, quiet)?;
    output::save(plan, layout, fonts, &timeline, quiet)?;

    Ok(())
}

fn read_tape(file: &Path) -> Result<String> {
    fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))
}

fn validate(files: &[PathBuf]) -> Result<()> {
    let mut valid = true;
    for path in files {
        let paths = if path.exists() {
            vec![path.clone()]
        } else {
            glob::glob(&path.to_string_lossy())?.collect::<Result<Vec<_>, _>>()?
        };
        if paths.is_empty() {
            writeln!(io::stderr(), "{}: no matching files", path.display())?;
            valid = false;
        }
        for file in paths {
            if let Err(e) = read_tape(&file).and_then(|text| tape::parse(&file, &text)) {
                writeln!(io::stderr(), "{e:#}")?;
                valid = false;
            }
        }
    }
    ensure!(valid, "invalid tape file(s)");
    Ok(())
}

fn quote_path(path: &str) -> Result<String> {
    ensure!(Path::new(path).extension().is_some(), "missing tape name");
    ensure!(
        !path.contains(|c: char| c.is_control() && c != '\t'),
        "unsupported control character in tape name"
    );
    if tape::bare_string(path) {
        return Ok(path.to_owned());
    }
    let delimiter = ['"', '\'', '`']
        .into_iter()
        .find(|c| !path.contains(*c))
        .context("cannot quote output path")?;
    Ok(format!("{delimiter}{path}{delimiter}"))
}

fn manual() -> Result<()> {
    let text = include_str!("../assets/manual.txt");
    let mut out = io::stdout().lock();
    if out.is_terminal() {
        out.write_all(text.as_bytes())?;
        return Ok(());
    }
    writeln!(
        out,
        ".TH VHS 1 \"December 29, 2026\" \"VHS-RS {}\" \"User Commands\"",
        env!("CARGO_PKG_VERSION")
    )?;
    for line in text.lines().skip(1) {
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') {
            writeln!(
                out,
                "{}",
                line.strip_prefix("    ")
                    .unwrap_or(line)
                    .replace('\\', r"\e")
            )?;
        } else {
            writeln!(out, ".SH {line}\n.nf")?;
        }
    }
    writeln!(out, ".fi")?;
    Ok(())
}
