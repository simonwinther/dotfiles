//! The conversation with the launcher, which wants a picture for every key that is typed.
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
};

struct Launcher {
    helper: Child,
    answers: BufReader<ChildStdout>,
    folder: tempfile::TempDir,
    asked: u64,
}

impl Launcher {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut helper = Command::new(env!("CARGO_BIN_EXE_plot-native"))
            .arg("--previews")
            .env("XDG_STATE_HOME", folder.path())
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let answers = BufReader::new(helper.stdout.take().unwrap());
        Self {
            helper,
            answers,
            folder,
            asked: 0,
        }
    }
    fn picture(&self, id: u64) -> PathBuf {
        self.folder.path().join(format!("{id}.png"))
    }
    fn ask(&mut self, text: &str) {
        self.asked += 1;
        let request = serde_json::json!({
            "id": self.asked, "text": text, "file": self.picture(self.asked),
            "size": [300, 160], "scale": 1.5, "background": "#010203",
        });
        writeln!(self.helper.stdin.as_mut().unwrap(), "{request}").unwrap();
    }
    fn answer(&mut self) -> serde_json::Value {
        let mut line = String::new();
        self.answers.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    /// Whether there is a new picture, and what the launcher says about it.
    fn shows(&mut self, text: &str) -> (bool, String) {
        self.ask(text);
        let answer = self.answer();
        assert_eq!(answer["id"], self.asked);
        (
            answer["drawn"].as_bool().unwrap(),
            answer["note"].as_str().unwrap().into(),
        )
    }
}

fn pixels(path: &Path) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(BufReader::new(fs::File::open(path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut data).unwrap();
    (info.width, info.height, data)
}

#[test]
fn every_picture_replaces_the_one_before() {
    let mut launcher = Launcher::new();
    assert_eq!(launcher.shows("sin(x)"), (true, String::new()));
    let (width, height, data) = pixels(&launcher.picture(1));
    assert_eq!((width, height), (450, 240));
    assert!(
        data.chunks(3).any(|pixel| pixel == [1, 2, 3]),
        "the launcher's own background"
    );
    assert_eq!(
        launcher.shows("sin(x) + cros"),
        (false, String::new()),
        "the last picture stays while a word grows"
    );
    assert!(launcher.picture(1).exists());
    assert_eq!(
        launcher.shows("hello"),
        (false, "Unknown name hello".into())
    );
    assert_eq!(
        launcher.shows("[1, 2; 3, 4], hello"),
        (true, "Unknown name hello".into())
    );
    assert!(launcher.picture(4).exists() && !launcher.picture(1).exists());
    drop(launcher.helper.stdin.take());
    assert!(launcher.helper.wait().unwrap().success());
    assert!(!launcher.picture(4).exists(), "nothing stays behind");
}

#[test]
fn nothing_typed_shows_the_last_sheet() {
    let mut launcher = Launcher::new();
    assert_eq!(
        launcher.shows(""),
        (true, "Type a formula, such as sin(x)/x".into())
    );
    fs::create_dir(launcher.folder.path().join("plot")).unwrap();
    fs::write(
        launcher.folder.path().join("plot/1-999999999.plot"),
        r#"{"rows":[{"text":"x^2"}]}"#,
    )
    .unwrap();
    assert_eq!(launcher.shows(" "), (true, "Last sheet".into()));
}

#[test]
fn typing_on_ends_slow_formulas() {
    let mut launcher = Launcher::new();
    launcher.ask("sum(sum(sum(sin(i j k x), i, 1, 9000), j, 1, 9000), k, 1, 9000)");
    launcher.ask("cos(x)");
    assert_eq!(
        launcher.answer(),
        serde_json::json!({"id": 2, "drawn": true, "note": "", "problem": false})
    );
}
