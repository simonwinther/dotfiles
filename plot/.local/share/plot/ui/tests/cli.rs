//! The command line, which the launcher and scripts use without a window.
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_plot-native"))
        .args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .unwrap()
}
/// Save a picture, and return what was printed.
fn save(args: &[&str], path: &Path) -> (String, String) {
    let output = run(&[args, &["--output", path.to_str().unwrap()]].concat());
    let (out, err) = (
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    );
    assert!(output.status.success(), "{args:?}: {err}");
    (out, err)
}

#[test]
fn help_shows_the_options_and_examples() {
    let output = run(&["--help"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("--range <MIN> <MAX>"));
    assert!(text.contains("sin(x), cos(x)"));
}

#[test]
fn formulas_can_be_split_over_arguments() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("curves.png");
    save(&["y=", "2x", "+", "1, sin(x)", "-r", "-5", "5"], &path);
    assert_eq!(&fs::read(&path).unwrap()[..8], b"\x89PNG\r\n\x1a\n");
    save(&["-x^2"], &path);
}

#[test]
fn pictures_have_the_requested_size() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("curves.png");
    save(
        &[
            "z = x y", "--width", "640", "--height", "360", "--scale", "1.5", "--bare",
        ],
        &path,
    );
    let data = fs::read(path).unwrap();
    let size = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
    assert_eq!((size(16), size(20)), (640, 360));
}

#[test]
fn results_are_printed_and_problems_named() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("curves.svg");
    let (out, err) = save(&["A = [1, 2; 3, 4], det(A), bad(x), sin(x)"], &path);
    assert!(out.contains("det(A) = −2"), "{out}");
    assert!(err.contains("Unknown function"), "{err}");
    assert!(fs::read_to_string(path).unwrap().starts_with("<?xml"));
}

#[test]
fn bad_input_fails_before_creating_a_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("curves.svg");
    let name = path.to_str().unwrap();
    for args in [
        &["x", "-r", "5", "-5"][..],
        &["x", "-r", "nan", "10"],
        &["bad(x)"],
        &["x", "--width", "1"],
        &["x", "--width", "8000", "--height", "8000"],
        &[],
    ] {
        let output = run(&[args, &["--output", name]].concat());
        assert!(!output.status.success(), "{args:?}");
        assert!(!output.stderr.is_empty() && !path.exists(), "{args:?}");
    }
    let picture = folder.path().join("curves.jpg");
    assert!(
        !run(&["x", "--output", picture.to_str().unwrap()])
            .status
            .success()
    );
    assert!(!picture.exists());
}

#[test]
fn a_window_needs_a_display() {
    let output = run(&[]);
    assert!(!output.status.success());
    // Libraries may add their own warnings, such as missing fonts.
    let printed = String::from_utf8_lossy(&output.stderr);
    assert!(
        printed.lines().any(|l| l.starts_with("plot: ")),
        "{printed}"
    );
}

#[test]
fn documents_have_a_valid_header() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("curves.pdf");
    save(&["sin(x), x^2, clip(x,-1,1), where(x<0,0,x)"], &path);
    assert!(fs::read(path).unwrap().starts_with(b"%PDF-"));
}
