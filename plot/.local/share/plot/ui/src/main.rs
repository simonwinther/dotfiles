//! Draws functions, vectors and matrices, in a window or into a file.
mod actions;
mod app;
mod document;
mod engine;
mod export;
mod fit;
mod graph;
mod help;
mod hints;
mod hover;
mod icons;
mod list;
mod motion;
mod paint;
mod plane;
mod preview;
mod ring;
mod space;
mod suggest;
mod theme;
mod typeset;
mod window;
mod worker;
use anyhow::{Result, bail, ensure};
use clap::Parser;
use engine::{Engine, Row, Stage};
use export::Export;
use fit::Fit;
use plot_core::{functions, program::Stop, sheet, syntax, view::View};
use std::{env, ffi::OsString, path::PathBuf, thread};
use theme::Palette;
use window::Start;

#[derive(Parser)]
#[command(
    name = "plot",
    bin_name = "plot",
    version,
    about = "Draw functions, vectors and matrices.",
    after_help = "Examples:\n  plot 'sin(x), cos(x)'\n  plot 'y = 2x + 1' --range -5 5\n  plot 'A = [2, 1; 0, 1], v = (1, 2), A v'\n  plot 'z = sin(x) cos(y)' --output waves.png\n\nWithout a formula, the last sheet opens again. Press ? in the window for help."
)]
struct Cli {
    /// Formulas, one per argument or separated by commas, or a saved sheet
    formula: Vec<String>,
    /// Horizontal range
    #[arg(short, long, num_args = 2, allow_hyphen_values = true, value_names = ["MIN", "MAX"])]
    range: Option<Vec<f64>>,
    /// Save a PNG, SVG or PDF picture without opening a window
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,
    /// Width of the picture in pixels
    #[arg(long, default_value_t = 1000)]
    width: u32,
    /// Height of the picture in pixels
    #[arg(long, default_value_t = 600)]
    height: u32,
    /// Size of texts and lines in the picture
    #[arg(long, default_value_t = 1.0)]
    scale: f64,
    /// Black on white instead of the desktop's colors
    #[arg(long)]
    paper: bool,
    /// Leave out the list of formulas
    #[arg(long)]
    bare: bool,
    /// Draw pictures for the launcher while someone types there
    #[arg(long, hide = true)]
    previews: bool,
}

fn save(cli: &Cli, rows: &[Row], path: &std::path::Path, range: Option<(f64, f64)>) -> Result<()> {
    let sizes = 100..=8192;
    ensure!(
        sizes.contains(&cli.width)
            && sizes.contains(&cli.height)
            && cli.width * cli.height <= 32_000_000,
        "Pictures can be 100 to 8192 pixels wide and high, with at most 32 million pixels"
    );
    ensure!(
        (0.25..=8.0).contains(&cli.scale),
        "The scale can be 0.25 to 8"
    );
    ensure!(!rows.is_empty(), "Write a formula to draw");
    let stop = Stop::default();
    stop.listen();
    thread::spawn(move || {
        thread::sleep(worker::LONGEST);
        stop.raise();
    });
    let mut engine = Engine::default();
    let size = [
        f64::from(cli.width) / cli.scale,
        f64::from(cli.height) / cli.scale,
    ];
    let stage = Stage::Plane(View::standard(size));
    let lines = engine.lines(rows, stage.ranges());
    let middle = if cli.bare {
        size.map(|v| v / 2.0)
    } else {
        export::middle(size, &lines, rows)
    };
    let stage = fit::find(Fit::First(range), &lines, rows, &stage, middle).unwrap_or(stage);
    let lines = engine.lines(rows, stage.ranges());
    for (row, line) in rows.iter().zip(lines.iter()) {
        match &line.problem {
            Some(problem) => eprintln!("plot: {}: {}", row.text, problem.message),
            None => {
                let result = sheet::text(line);
                if !result.is_empty() {
                    println!("{} = {result}", row.text);
                }
            }
        }
    }
    if lines.iter().all(|line| line.problem.is_some()) {
        bail!("There is nothing to draw");
    }
    let palette = Palette::load();
    let palette = if cli.paper { palette.paper() } else { palette };
    let export = Export {
        rows,
        stage,
        size,
        scale: cli.scale,
        middle,
        palette,
        pi: false,
        legend: !cli.bare,
    };
    export.save(&mut engine, path)?;
    println!("Saved {}", path.display());
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    if cli.previews {
        return preview::run();
    }
    let range = match cli.range.as_deref() {
        Some([low, high]) => {
            ensure!(
                low < high && (high - low).is_finite(),
                "The range has to go from a smaller to a larger number"
            );
            Some((*low, *high))
        }
        _ => None,
    };
    if let [name] = &cli.formula[..]
        && name.ends_with(".plot")
    {
        ensure!(cli.output.is_none(), "Open the sheet to export it");
        return window::run(Start::File(name.into()));
    }
    let rows: Vec<Row> = formulas(&cli.formula).into_iter().map(Row::new).collect();
    if let Some(path) = &cli.output {
        return save(&cli, &rows, path, range);
    }
    window::run(if rows.is_empty() {
        Start::Last
    } else {
        Start::Formulas(rows, range)
    })
}

/// Arguments that are complete are separate formulas, as in `plot 'f(x) = x^2' 'f(x + 1)'`.
/// Otherwise the shell has split one of them, as in `plot x^2 + 1`.
fn formulas(arguments: &[String]) -> Vec<String> {
    let separate: Vec<String> = arguments.iter().flat_map(|a| syntax::split(a)).collect();
    let names = sheet::names(&separate);
    let sort = |name: &str| names.get(name).copied();
    let complete = |argument: &String| {
        argument.parse::<f64>().is_err()
            && functions::find(argument).is_none()
            && syntax::split(argument)
                .iter()
                .all(|formula| syntax::parse(formula, &sort, false).is_ok())
    };
    let apart = if arguments.iter().all(complete) {
        "\n"
    } else {
        " "
    };
    syntax::split(&arguments.join(apart))
}

/// The command line, where −x² is a formula and not an unknown option.
fn arguments() -> impl Iterator<Item = OsString> {
    env::args_os().map(|argument| match argument.to_str() {
        Some(text) if !["-o", "-r", "-h", "-V"].contains(&text) && text.parse::<f64>().is_err() => {
            match text.strip_prefix('-') {
                Some(rest) if !rest.is_empty() && !rest.starts_with('-') => {
                    format!("−{rest}").into()
                }
                _ => argument,
            }
        }
        _ => argument,
    })
}

/// Return large pictures to the system as soon as they are gone. The allocator would keep them,
/// which doubles the memory of a window that has shown something in space.
fn save_memory() {
    const LARGE: i32 = 256 * 1024;
    // SAFETY: This only changes a setting, before there are other threads.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, LARGE);
    }
}

fn main() {
    save_memory();
    if let Err(error) = run(Cli::parse_from(arguments())) {
        eprintln!("plot: {error:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_formulas_or_pieces_of_one() {
        for (arguments, expected) in [
            (&["sin(x)", "cos(x)"][..], &["sin(x)", "cos(x)"][..]),
            (&["f(x) = x^2", "f'(x)"], &["f(x) = x^2", "f'(x)"]),
            (&["f(x) = x^2", "2 f(x + 1)"], &["f(x) = x^2", "2 f(x + 1)"]),
            (&["v = (1, 2), 2v", "x^2"], &["v = (1, 2)", "2v", "x^2"]),
            (&["x^2", "+", "1"], &["x^2 + 1"]),
            (&["sin(x),", "cos(x)"], &["sin(x)", "cos(x)"]),
            (&["y", "=", "2x"], &["y = 2x"]),
            (&["2", "x"], &["2 x"]),
            (&["sin", "x"], &["sin x"]),
            (&["clip(x,", "-1,", "1)"], &["clip(x, -1, 1)"]),
            (&[], &[]),
        ] {
            let arguments: Vec<String> = arguments.iter().map(|a| (*a).into()).collect();
            assert_eq!(formulas(&arguments), expected);
        }
    }
}
