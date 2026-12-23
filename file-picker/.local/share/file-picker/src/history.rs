//! Picker trails: the views, folders and queries one session passed through and
//! what it finally did. Trails are replayed from the history view and ranked by
//! recency, by how often the exact trail recurs, and by how often its route of
//! views and folders recurs regardless of the queries typed along the way.
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Older trails fade: a trail from two weeks ago counts half as much as one from today.
const HALF_LIFE_SECONDS: f64 = 14.0 * 24.0 * 3600.0;
/// Compact the log once it grows past this size, keeping the newest trails.
const COMPACT_BYTES: u64 = 2 * 1024 * 1024;
const KEPT_TRAILS: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Pdfs,
    Files,
    Contents,
}

impl View {
    fn key(self) -> &'static str {
        match self {
            Self::Pdfs => "pdfs",
            Self::Files => "files",
            Self::Contents => "contents",
        }
    }

    fn parse(key: &str) -> Option<Self> {
        [Self::Pdfs, Self::Files, Self::Contents]
            .into_iter()
            .find(|view| view.key() == key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Step {
    pub view: View,
    pub root: PathBuf,
    /// Hidden, dependency and cache files were included.
    pub all: bool,
    pub query: String,
}

impl Step {
    fn place(&self) -> (View, &Path, bool) {
        (self.view, &self.root, self.all)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Copy,
    Path,
    Drag,
    Open,
    OpenDirectory,
    Trash,
    OpenPdf,
}

impl Action {
    const ALL: [Self; 7] = [
        Self::Copy,
        Self::Path,
        Self::Drag,
        Self::Open,
        Self::OpenDirectory,
        Self::Trash,
        Self::OpenPdf,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Path => "path",
            Self::Drag => "drag",
            Self::Open => "open",
            Self::OpenDirectory => "open-directory",
            Self::Trash => "trash",
            Self::OpenPdf => "open-pdf",
        }
    }

    pub fn verb(self) -> &'static str {
        match self {
            Self::Copy => "copied",
            Self::Path => "copied path of",
            Self::Drag => "dragged",
            Self::Open | Self::OpenPdf => "opened",
            Self::OpenDirectory => "opened folder of",
            Self::Trash => "trashed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Outcome {
    pub action: Action,
    pub paths: Vec<PathBuf>,
    pub page: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trail {
    /// Unix time in seconds when the trail was last updated.
    pub at: u64,
    pub steps: Vec<Step>,
    pub outcome: Option<Outcome>,
}

impl Trail {
    /// The views and folders visited, without the queries typed in them.
    pub fn route(&self) -> Vec<Step> {
        let mut route: Vec<Step> = Vec::new();
        for step in &self.steps {
            if route
                .last()
                .is_some_and(|last| last.place() == step.place())
            {
                continue;
            }
            route.push(Step {
                query: String::new(),
                ..step.clone()
            });
        }
        route
    }

    /// Every query typed in this trail, each with the route that led to it.
    pub fn searches(&self) -> Vec<Vec<Step>> {
        let mut searches: Vec<Vec<Step>> = Vec::new();
        for (index, step) in self.steps.iter().enumerate() {
            if step.query.is_empty() {
                continue;
            }
            let mut route = Trail {
                steps: self.steps[..=index].to_vec(),
                outcome: None,
                at: self.at,
            }
            .route();
            if let Some(last) = route.last_mut() {
                last.query = step.query.clone();
            }
            if !searches.contains(&route) {
                searches.push(route);
            }
        }
        searches
    }

    fn to_json(&self) -> Option<Value> {
        let text = |path: &Path| path.to_str().map(str::to_owned);
        let steps = self
            .steps
            .iter()
            .map(|step| {
                Some(json!({
                    "view": step.view.key(),
                    "root": text(&step.root)?,
                    "all": step.all,
                    "query": step.query,
                }))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut trail = Map::new();
        trail.insert("at".into(), self.at.into());
        trail.insert("steps".into(), steps.into());
        if let Some(outcome) = &self.outcome {
            let paths = outcome
                .paths
                .iter()
                .map(|path| text(path))
                .collect::<Option<Vec<_>>>()?;
            trail.insert(
                "outcome".into(),
                json!({
                    "action": outcome.action.key(),
                    "paths": paths,
                    "page": outcome.page,
                }),
            );
        }
        Some(trail.into())
    }

    fn from_json(value: &Value) -> Option<Self> {
        let steps = value["steps"]
            .as_array()?
            .iter()
            .map(|step| {
                Some(Step {
                    view: View::parse(step["view"].as_str()?)?,
                    root: PathBuf::from(step["root"].as_str()?),
                    all: step["all"].as_bool().unwrap_or(false),
                    query: step["query"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        if steps.is_empty() || steps.iter().any(|step| !step.root.is_absolute()) {
            return None;
        }
        let outcome = match value.get("outcome") {
            None | Some(Value::Null) => None,
            Some(outcome) => {
                let key = outcome["action"].as_str()?;
                Some(Outcome {
                    action: Action::ALL.into_iter().find(|a| a.key() == key)?,
                    paths: outcome["paths"]
                        .as_array()?
                        .iter()
                        .map(|path| path.as_str().map(PathBuf::from))
                        .collect::<Option<_>>()?,
                    page: outcome["page"].as_u64().and_then(|p| u32::try_from(p).ok()),
                })
            }
        };
        Some(Self {
            at: value["at"].as_u64()?,
            steps,
            outcome,
        })
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// `FILE_PICKER_HISTORY` overrides the log path; an empty value turns history off.
pub fn default_path() -> Option<PathBuf> {
    match env::var_os("FILE_PICKER_HISTORY") {
        Some(path) if path.is_empty() => None,
        Some(path) => Some(PathBuf::from(path)),
        None => Some(
            env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| crate::home().join(".local/state"))
                .join("file-picker/history.jsonl"),
        ),
    }
}

/// A trail tagged with the picker session that wrote it. A session rewrites
/// its trail as it moves, so only its newest line counts.
struct Record {
    session: Option<String>,
    trail: Trail,
}

impl Record {
    fn to_json(&self) -> Option<Value> {
        let mut value = self.trail.to_json()?;
        if let Some(session) = &self.session {
            value["session"] = session.as_str().into();
        }
        Some(value)
    }
}

/// Identifies this process's session in the log.
pub fn new_session() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

/// Each session's newest trail, ordered by when it was last written.
/// Skip damaged lines individually. Never rewrite a log after an I/O failure.
fn records(path: &Path) -> io::Result<Vec<Record>> {
    let bytes = fs::read(path)?;
    let mut records: Vec<Option<Record>> = Vec::new();
    let mut latest: HashMap<String, usize> = HashMap::new();
    for value in bytes
        .split(|&byte| byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
    {
        let Some(trail) = Trail::from_json(&value) else {
            continue;
        };
        let session = value["session"].as_str().map(str::to_owned);
        if let Some(session) = &session
            && let Some(previous) = latest.insert(session.clone(), records.len())
        {
            records[previous] = None;
        }
        records.push(Some(Record { session, trail }));
    }
    Ok(records.into_iter().flatten().collect())
}

/// Every readable trail, oldest first. Damaged lines are skipped.
#[cfg(test)]
pub fn load(path: &Path) -> Vec<Trail> {
    load_except(path, "")
}

/// Trails from sessions other than `session`, oldest first.
pub fn load_except(path: &Path, session: &str) -> Vec<Trail> {
    records(path)
        .unwrap_or_default()
        .into_iter()
        .filter(|record| record.session.as_deref() != Some(session))
        .map(|record| record.trail)
        .collect()
}

/// Records `trail` as `session`'s current trail, replacing what it wrote
/// before. Trails whose paths are not valid UTF-8 are not recorded.
pub fn save(path: &Path, session: &str, trail: &Trail) -> io::Result<()> {
    let record = Record {
        session: (!session.is_empty()).then(|| session.to_owned()),
        trail: trail.clone(),
    };
    let Some(value) = record.to_json() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    let size = file.metadata()?.len();
    let mut line = value.to_string();
    // Keep an interrupted final record from swallowing the next append.
    if size > 0 {
        let mut last = [0];
        file.read_exact_at(&mut last, size - 1)?;
        if last[0] != b'\n' {
            line.insert(0, '\n');
        }
    }
    line.push('\n');
    file.write_all(line.as_bytes())?;
    if size + line.len() as u64 > COMPACT_BYTES {
        let records = records(path)?;
        let keep = records.len().saturating_sub(KEPT_TRAILS);
        rewrite(path, &records[keep..])?;
    }
    Ok(())
}

/// Removes every trail that `matches` accepts.
pub fn forget(path: &Path, matches: impl Fn(&Trail) -> bool) -> io::Result<()> {
    let records: Vec<_> = records(path)?
        .into_iter()
        .filter(|record| !matches(&record.trail))
        .collect();
    rewrite(path, &records)
}

fn rewrite(path: &Path, records: &[Record]) -> io::Result<()> {
    let temporary = path.with_extension(format!("jsonl.{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)?;
    for value in records.iter().filter_map(Record::to_json) {
        writeln!(file, "{value}")?;
    }
    file.sync_all()?;
    fs::rename(&temporary, path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ranking {
    /// Newest first, one row per distinct trail.
    Recent,
    /// Distinct trails by how often and how recently they recur.
    Frequent,
    /// Each distinct query and the place it was typed, by frequency.
    Searches,
    /// Multi-step routes of views and folders, ignoring queries.
    Routes,
}

impl Ranking {
    pub const ALL: [Self; 4] = [Self::Recent, Self::Searches, Self::Frequent, Self::Routes];

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Frequent => "Frequent",
            Self::Searches => "Searches",
            Self::Routes => "Routes",
        }
    }

    pub fn next(self, backwards: bool) -> Self {
        let index = Self::ALL.iter().position(|r| *r == self).unwrap();
        let step = if backwards { Self::ALL.len() - 1 } else { 1 };
        Self::ALL[(index + step) % Self::ALL.len()]
    }

    /// The rows `trail` contributes to this tab, each a trail to replay.
    fn rows(self, trail: &Trail) -> Vec<Trail> {
        let bare = |steps| Trail {
            steps,
            outcome: None,
            ..trail.clone()
        };
        match self {
            Self::Recent | Self::Frequent => vec![trail.clone()],
            Self::Searches => trail.searches().into_iter().map(bare).collect(),
            Self::Routes => {
                let route = trail.route();
                if route.len() < 2 {
                    Vec::new()
                } else {
                    vec![bare(route)]
                }
            }
        }
    }

    /// Whether `trail` contributes to the row `entry`.
    pub fn covers(self, trail: &Trail, entry: &Trail) -> bool {
        self.rows(trail)
            .iter()
            .any(|row| row.steps == entry.steps && row.outcome == entry.outcome)
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// The newest trail in the group; route entries carry its route only.
    pub trail: Trail,
    pub count: usize,
    score: f64,
}

pub fn rank(trails: &[Trail], ranking: Ranking, now: u64) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut groups: HashMap<String, usize> = HashMap::new();
    for trail in trails.iter().rev() {
        let age = now.saturating_sub(trail.at) as f64;
        let weight = 0.5_f64.powf(age / HALF_LIFE_SECONDS);
        for row in ranking.rows(trail) {
            let key = format!("{:?}{:?}", row.steps, row.outcome);
            if let Some(&index) = groups.get(&key) {
                entries[index].count += 1;
                entries[index].score += weight;
                continue;
            }
            groups.insert(key, entries.len());
            entries.push(Entry {
                trail: row,
                count: 1,
                score: weight,
            });
        }
    }
    if ranking != Ranking::Recent {
        // Stable: equal scores keep newest-first order.
        entries.sort_by(|a, b| b.score.total_cmp(&a.score));
    }
    entries
}

/// A compact age such as `now`, `5m`, `3h`, `2d`, `6w` or `1y`.
pub fn ago(at: u64, now: u64) -> String {
    let seconds = now.saturating_sub(at);
    for (unit, size) in [
        ("y", 31_536_000),
        ("w", 604_800),
        ("d", 86_400),
        ("h", 3600),
        ("m", 60),
    ] {
        if seconds >= size {
            return format!("{}{unit}", seconds / size);
        }
    }
    "now".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(view: View, root: &str, query: &str) -> Step {
        Step {
            view,
            root: root.into(),
            all: false,
            query: query.into(),
        }
    }

    fn trail(at: u64, steps: Vec<Step>, opened: Option<&str>) -> Trail {
        Trail {
            at,
            steps,
            outcome: opened.map(|path| Outcome {
                action: Action::OpenPdf,
                paths: vec![path.into()],
                page: Some(3),
            }),
        }
    }

    #[test]
    fn trails_round_trip_and_damaged_or_foreign_lines_are_skipped() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state/history.jsonl");
        let lecture = trail(
            10,
            vec![
                step(View::Pdfs, "/home/u", ""),
                step(View::Pdfs, "/home/u/ml", "week"),
                step(View::Contents, "/home/u/ml", "backprop “quoted”\n"),
            ],
            Some("/home/u/ml/week3.pdf"),
        );
        let closed = trail(20, vec![step(View::Files, "/", "x")], None);
        save(&path, "", &lecture).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(
                b"{broken\n\xff\n{\"at\":1,\"steps\":[{\"view\":\"pdfs\",\"root\":\"relative\"}]}\n",
            )
            .unwrap();
        save(&path, "", &closed).unwrap();
        assert_eq!(load(&path), [lecture.clone(), closed]);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        forget(&path, |t| Ranking::Recent.covers(t, &lecture)).unwrap();
        assert_eq!(load(&path).len(), 1);
    }

    #[test]
    fn compaction_keeps_valid_trails_and_the_first_append_after_an_interrupted_write() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.jsonl");
        let mut bytes = Vec::new();
        let mut previous = trail(0, vec![step(View::Pdfs, "/h", &"x".repeat(400))], None);
        for at in 0..=KEPT_TRAILS {
            previous.at = at as u64;
            writeln!(bytes, "{}", previous.to_json().unwrap()).unwrap();
        }
        assert!(bytes.len() as u64 > COMPACT_BYTES);
        bytes.extend_from_slice(b"{\"query\":\"\xc3");
        fs::write(&path, bytes).unwrap();

        let newest = trail(9000, vec![step(View::Pdfs, "/h", "æ")], None);
        save(&path, "latest", &newest).unwrap();
        let kept = load(&path);
        assert_eq!(kept.len(), KEPT_TRAILS);
        assert_eq!(kept[0].at, 2);
        assert_eq!(kept.last(), Some(&newest));
        assert_eq!(kept[KEPT_TRAILS - 2], previous);
        assert!(fs::read_to_string(&path).is_ok());
    }

    #[test]
    fn forget_does_not_replace_a_log_it_cannot_read() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.jsonl");
        assert!(load(&path).is_empty());
        std::os::unix::fs::symlink(&path, &path).unwrap();
        assert!(forget(&path, |_| true).is_err());
        assert!(path.is_symlink());
    }

    #[test]
    fn a_session_keeps_only_its_newest_trail_and_can_be_excluded() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.jsonl");
        let first = trail(1, vec![step(View::Pdfs, "/h", "")], None);
        let deeper = trail(
            2,
            vec![step(View::Pdfs, "/h", ""), step(View::Pdfs, "/h/ml", "")],
            None,
        );
        let other = trail(3, vec![step(View::Pdfs, "/h", "x")], None);
        save(&path, "a", &first).unwrap();
        save(&path, "b", &other).unwrap();
        save(&path, "a", &deeper).unwrap();
        assert_eq!(load(&path), [other.clone(), deeper]);
        assert_eq!(load_except(&path, "a"), [other]);
        forget(&path, |t| t.at == 3).unwrap();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("\"session\":\"a\"")
        );
        assert_eq!(load_except(&path, "a"), []);
    }

    #[test]
    fn frequent_ranks_recurring_trails_and_routes_ignore_queries() {
        let day = 86_400;
        let now = 100 * day;
        let into_ml = |query: &str| {
            vec![
                step(View::Pdfs, "/h", ""),
                step(View::Pdfs, "/h/ml", ""),
                step(View::Contents, "/h/ml", query),
            ]
        };
        let lone = vec![step(View::Pdfs, "/h", "taxes")];
        let trails = [
            trail(now - 3 * day, into_ml("loss"), Some("/h/ml/a.pdf")),
            trail(now - 2 * day, into_ml("loss"), Some("/h/ml/a.pdf")),
            trail(now - 2 * day, into_ml("kernel"), Some("/h/ml/b.pdf")),
            trail(now - 60, lone.clone(), Some("/h/taxes.pdf")),
        ];

        let recent = rank(&trails, Ranking::Recent, now);
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].trail.steps, lone);

        let frequent = rank(&trails, Ranking::Frequent, now);
        assert_eq!(frequent[0].count, 2);
        assert_eq!(frequent[0].trail.steps, into_ml("loss"));

        let searches = rank(&trails, Ranking::Searches, now);
        assert_eq!(
            searches
                .iter()
                .map(|e| (e.trail.steps.last().unwrap().query.as_str(), e.count))
                .collect::<Vec<_>>(),
            [("loss", 2), ("taxes", 1), ("kernel", 1)]
        );
        assert_eq!(searches[0].trail.steps, into_ml("loss"));
        assert!(searches.iter().all(|e| e.trail.outcome.is_none()));

        let routes = rank(&trails, Ranking::Routes, now);
        assert_eq!(routes.len(), 1, "single-place sessions are not routes");
        assert_eq!(routes[0].count, 3);
        assert_eq!(routes[0].trail.steps, into_ml(""));
        assert!(routes[0].trail.outcome.is_none());
    }

    #[test]
    fn routes_merge_repeated_places_and_ages_are_compact() {
        let repeated = trail(
            0,
            vec![
                step(View::Pdfs, "/h", "a"),
                step(View::Pdfs, "/h", "b"),
                step(View::Files, "/h", "c"),
            ],
            None,
        );
        assert_eq!(
            repeated.route(),
            [step(View::Pdfs, "/h", ""), step(View::Files, "/h", "")]
        );
        assert_eq!(ago(100, 100), "now");
        assert_eq!(ago(0, 7_200), "2h");
        assert_eq!(ago(0, 90 * 86_400), "12w");
    }
}
