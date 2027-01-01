//! The list of formulas: editing, undoing, sliders, dragging, and files.
use crate::engine::Row;
use anyhow::{Context, Result};
use plot_core::{
    format,
    mesh::Space,
    sheet::{Line, Object},
    syntax::{self, Slot},
    view::{Spot, View, step},
};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MOST_STEPS: usize = 200;

/// Rows with everything needed to go back.
#[derive(Debug, Default)]
pub struct Document {
    pub rows: Vec<Row>,
    past: Vec<Vec<Row>>,
    future: Vec<Vec<Row>>,
    /// The slider that the last step has moved.
    sliding: Option<usize>,
}

fn differ(a: &[Row], b: &[Row]) -> bool {
    // Colors come from drawing, not from the person who writes.
    let same =
        |(a, b): (&Row, &Row)| a.text == b.text && a.hidden == b.hidden && a.range == b.range;
    a.len() != b.len() || !a.iter().zip(b).all(same)
}

impl Document {
    pub fn new(rows: Vec<Row>) -> Self {
        Self {
            past: vec![rows.clone()],
            rows,
            ..Self::default()
        }
    }

    /// Remember the rows as one step, once an edit is complete.
    pub fn commit(&mut self) {
        self.sliding = None;
        let last = self.past.last_mut();
        if let Some(last) = last
            && !differ(last, &self.rows)
        {
            last.clone_from(&self.rows);
            return;
        }
        self.past.push(self.rows.clone());
        self.future.clear();
        if self.past.len() > MOST_STEPS {
            self.past.remove(0);
        }
    }
    /// Moving a slider with many keys is a single step.
    pub fn commit_slider(&mut self, row: usize) {
        if self.sliding == Some(row) && self.past.len() > 1 {
            self.past.pop();
        }
        self.commit();
        self.sliding = Some(row);
    }
    pub fn undo(&mut self) -> bool {
        self.commit();
        if self.past.len() < 2 {
            return false;
        }
        self.future.extend(self.past.pop());
        self.rows.clone_from(&self.past[self.past.len() - 1]);
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.future.pop() else {
            return false;
        };
        self.rows.clone_from(&next);
        self.past.push(next);
        true
    }

    /// Put lines for letters without a value, such as "a = 1", below the row that uses them.
    pub fn define(&mut self, row: usize, lines: &[String]) {
        let below = row + 1..row + 1;
        self.rows.splice(below, lines.iter().map(Row::new));
    }

    pub fn slider(&self, row: usize, lines: &[Line]) -> Option<Slider> {
        let line = lines.get(row).filter(|l| l.slider)?;
        // The text is ahead of the drawing while keys move a slider quickly.
        let written = self.rows[row]
            .text
            .split_once(['=', ':'])
            .and_then(|(_, value)| value.trim().parse().ok());
        let value = written.or(line.number)?;
        let (low, high) = self.rows[row].range.unwrap_or_else(|| usual(value));
        Some(Slider {
            value,
            low: low.min(value),
            high: high.max(value),
        })
    }

    /// Replace the number of a row like "a = 2".
    pub fn set_number(&mut self, row: usize, value: f64) {
        if let Some((name, _)) = self.rows[row].text.split_once(['=', ':']) {
            self.rows[row].text = format!("{} = {}", name.trim(), format::plain(value, 10));
        }
    }

    /// "a = 0..5" sets the ends of a slider, so take them out of the text.
    pub fn take_range(&mut self, row: usize) {
        let text = &self.rows[row].text;
        let Some((name, low, high)) = range(text) else {
            return;
        };
        let (low, high) = (low.min(high), low.max(high));
        let before = self
            .past
            .last()
            .and_then(|rows| rows.get(row))
            .and_then(|r| {
                let (own, value) = r.text.split_once('=')?;
                (own.trim() == name).then(|| value.trim().parse::<f64>().ok())?
            });
        let middle = format::rounded(0.5 * (low + high), (high - low) / 20.0);
        let value = before.unwrap_or(middle).clamp(low, high);
        let name = name.to_string();
        self.rows[row].text = format!("{name} = {}", format::plain(value, 10));
        self.rows[row].range = Some((low, high));
    }

    /// Everything on the plane that can be dragged.
    pub fn handles(&self, lines: &[Line]) -> Vec<Handle> {
        let mut handles = vec![];
        for (row, line) in lines.iter().enumerate().take(self.rows.len()) {
            if self.rows[row].hidden || line.objects.len() != 1 {
                continue;
            }
            let Some(slots) = syntax::slots(&self.rows[row].text) else {
                continue;
            };
            let mut add = |at: [f64; 2], slots: [Option<&Slot>; 2]| {
                let movable = |slot: Option<&Slot>| match slot {
                    Some(Slot::Name(name)) => self.named(name, lines).is_some(),
                    Some(Slot::Literal(_)) => true,
                    _ => false,
                };
                if slots.iter().any(|s| movable(*s)) {
                    handles.push(Handle {
                        row,
                        at,
                        slots: slots.map(|s| s.cloned().unwrap_or(Slot::Fixed)),
                    });
                }
            };
            let flat: Vec<&Slot> = slots.iter().flatten().collect();
            match &line.objects[0] {
                Object::Point(p) if p.len() == 2 && flat.len() == 2 => {
                    add([p[0], p[1]], [Some(flat[0]), Some(flat[1])])
                }
                Object::Vector { to, .. } if to.len() == 2 && flat.len() == 2 => {
                    add([to[0], to[1]], [Some(flat[0]), Some(flat[1])]);
                }
                Object::Matrix(m) if m.rows == 2 && slots.len() == 2 => {
                    for column in 0..2 {
                        add(
                            [m.at(0, column), m.at(1, column)],
                            [slots[0].get(column), slots[1].get(column)],
                        );
                    }
                }
                _ => {}
            }
        }
        handles
    }

    fn named(&self, name: &str, lines: &[Line]) -> Option<usize> {
        lines
            .iter()
            .take(self.rows.len())
            .position(|l| l.slider && l.name() == Some(name))
    }

    /// Move a handle, given what one pixel measures along each axis.
    pub fn drag(&mut self, handle: &Handle, to: Spot, pixel: Spot, lines: &[Line]) {
        let mut literals = vec![];
        for axis in 0..2 {
            let value = format::plain(format::rounded(to[axis], pixel[axis] * 2.0), 10);
            match &handle.slots[axis] {
                Slot::Literal(at) => literals.push((at.clone(), value)),
                Slot::Name(name) => {
                    if let (Some(row), Ok(value)) = (self.named(name, lines), value.parse()) {
                        self.set_number(row, value);
                    }
                }
                Slot::Fixed => {}
            }
        }
        // From the end, so that the first replacement does not move the second.
        literals.sort_by_key(|(at, _)| std::cmp::Reverse(at.start));
        for (at, value) in literals {
            let text = &mut self.rows[handle.row].text;
            if text.is_char_boundary(at.start)
                && text.is_char_boundary(at.end)
                && at.end <= text.len()
            {
                text.replace_range(at, &value);
            }
        }
    }
}

/// A place that dragging can move, and the texts that say where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Handle {
    pub row: usize,
    pub at: Spot,
    slots: [Slot; 2],
}
impl Handle {
    /// The same handle after its row's text has changed.
    pub fn is(&self, other: &Handle) -> bool {
        let part = |h: &Handle| h.slots.clone().map(|s| matches!(s, Slot::Literal(_)));
        self.row == other.row && part(self) == part(other)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider {
    pub value: f64,
    pub low: f64,
    pub high: f64,
}
impl Slider {
    pub fn share(&self) -> f64 {
        ((self.value - self.low) / (self.high - self.low)).clamp(0.0, 1.0)
    }
    /// A round value at a share of the way.
    pub fn at(&self, share: f64) -> f64 {
        let value = self.low + (self.high - self.low) * share.clamp(0.0, 1.0);
        format::rounded(value, (self.high - self.low) / 90.0).clamp(self.low, self.high)
    }
    pub fn moved(&self, steps: f64) -> f64 {
        let step = step((self.high - self.low) / 100.0).0;
        format::rounded(self.value + steps * step, step * 1.000_001).clamp(self.low, self.high)
    }
}

/// The ends of a slider that nobody has set.
fn usual(value: f64) -> (f64, f64) {
    let reach = [10.0, 100.0, 1e3, 1e4, 1e5, 1e6]
        .into_iter()
        .find(|r| value.abs() <= *r);
    let reach = reach.unwrap_or(2.0 * value.abs());
    if value.abs() > 10.0 && value > 0.0 {
        (0.0, reach)
    } else {
        (-reach, reach)
    }
}

/// The parts of a text like "a = 0..5".
pub fn range(text: &str) -> Option<(&str, f64, f64)> {
    let (name, ends) = text.split_once('=')?;
    let (low, high) = ends.split_once("..")?;
    let (low, high) = (
        low.trim().parse::<f64>().ok()?,
        high.trim_matches(['.', ' ']).parse::<f64>().ok()?,
    );
    let name = name.trim();
    let named = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    (named && low != high && low.is_finite() && high.is_finite()).then_some((name, low, high))
}

/// A sheet as it is kept in a file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plane: Option<SavedPlane>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    space: Option<SavedSpace>,
    #[serde(default)]
    pub pi: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct SavedPlane {
    center: Spot,
    unit: Spot,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct SavedSpace {
    center: [f64; 3],
    half: [f64; 3],
    turn: f64,
    tilt: f64,
}

impl Saved {
    pub fn new(rows: &[Row], view: Option<&View>, space: Option<&Space>, pi: bool) -> Self {
        Self {
            rows: rows
                .iter()
                .filter(|r| !r.text.trim().is_empty())
                .cloned()
                .collect(),
            plane: view.map(|v| SavedPlane {
                center: v.center,
                unit: v.unit,
            }),
            space: space.map(|s| SavedSpace {
                center: s.center,
                half: s.half,
                turn: s.turn,
                tilt: s.tilt,
            }),
            pi,
        }
    }
    pub fn view(&self, size: Spot) -> Option<View> {
        let plane = self
            .plane
            .filter(|p| p.unit.iter().all(|u| u.is_finite() && *u > 0.0))?;
        let half = [0, 1].map(|k| 0.5 * size[k] / plane.unit[k]);
        let range = |k: usize| (plane.center[k] - half[k], plane.center[k] + half[k]);
        Some(View::new(range(0), range(1), size))
    }
    pub fn space(&self) -> Option<Space> {
        let space = self
            .space
            .filter(|s| s.half.iter().all(|h| h.is_finite() && *h > 0.0))?;
        Some(Space {
            center: space.center,
            half: space.half,
            turn: space.turn,
            tilt: space.tilt,
        })
    }

    pub fn read(path: &Path) -> Result<Self> {
        let text =
            fs::read_to_string(path).with_context(|| format!("Cannot open {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("{} is not a sheet", path.display()))
    }
    pub fn write(&self, path: &Path) -> Result<()> {
        crate::export::replace(path, &serde_json::to_vec_pretty(self)?)
    }
}

/// Sheets that were open before, kept without asking so that nothing is lost.
pub struct Sessions {
    folder: PathBuf,
}
const KEPT: usize = 40;

impl Sessions {
    pub fn new() -> Option<Self> {
        let state = env::var_os("XDG_STATE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let state =
            state.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/state")))?;
        Some(Self::within(state.join("plot")))
    }
    pub fn within(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// A new file for this process. Names start with the time, so the latest comes last.
    pub fn fresh(&self) -> Result<PathBuf> {
        fs::create_dir_all(&self.folder)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        Ok(self
            .folder
            .join(format!("{now}-{}.plot", std::process::id())))
    }

    /// All files, the latest first.
    fn files(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return vec![];
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "plot"))
            .collect();
        files.sort();
        files.reverse();
        files
    }

    /// Sheets that no other window has open.
    pub fn recent(&self) -> impl Iterator<Item = (PathBuf, Saved)> {
        let free = self.files().into_iter().filter(|p| !in_use(p));
        free.filter_map(|p| {
            Saved::read(&p)
                .ok()
                .filter(|s| !s.rows.is_empty())
                .map(|s| (p, s))
        })
    }

    /// Whether a file is one of these sheets.
    pub fn has(&self, path: &Path) -> bool {
        path.parent() == Some(&self.folder)
    }

    /// Take over a sheet from an earlier window. Fails if another window was faster.
    pub fn claim(&self, path: &Path) -> Result<PathBuf> {
        let own = self.fresh()?;
        fs::rename(path, &own)?;
        Ok(own)
    }

    pub fn tidy(&self) {
        for old in self.files().into_iter().skip(KEPT).filter(|p| !in_use(p)) {
            let _ = fs::remove_file(old);
        }
    }
}

/// Whether the process that a file belongs to still runs.
fn in_use(path: &Path) -> bool {
    let owner = path
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.split('-').next_back());
    let Some(owner) = owner
        .and_then(|o| o.parse::<u32>().ok())
        .filter(|o| *o != std::process::id())
    else {
        return false;
    };
    let name = |id: &str| fs::read_to_string(format!("/proc/{id}/comm")).ok();
    name(&owner.to_string()).is_some_and(|other| name("self").is_some_and(|own| own == other))
}

#[cfg(test)]
mod tests {
    use super::*;
    use plot_core::sheet::evaluate;

    fn document(texts: &[&str]) -> Document {
        Document::new(texts.iter().map(|t| Row::new(*t)).collect())
    }
    fn lines(document: &Document) -> Vec<Line> {
        let texts: Vec<String> = document.rows.iter().map(|r| r.text.clone()).collect();
        evaluate(&texts, [(-10.0, 10.0); 3], true)
    }
    fn texts(document: &Document) -> Vec<&str> {
        document.rows.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn undo_and_redo_walk_through_complete_edits() {
        let mut document = document(&["sin(x)"]);
        document.rows[0].text = "cos(x)".into();
        document.commit();
        document.rows.push(Row::new("x^2"));
        // Colors alone are no step.
        document.rows[0].color = Some(3);
        assert!(document.undo());
        assert_eq!(texts(&document), ["cos(x)"]);
        assert!(document.undo());
        assert_eq!(texts(&document), ["sin(x)"]);
        assert!(!document.undo());
        assert!(document.redo() && document.redo() && !document.redo());
        assert_eq!(texts(&document), ["cos(x)", "x^2"]);
        document.undo();
        document.rows[0].text = "tan(x)".into();
        document.commit();
        assert!(!document.redo(), "a new edit replaces what was undone");
    }

    #[test]
    fn unknown_letters_become_sliders() {
        let mut document = document(&["a sin(b x)", "x"]);
        let missing = lines(&document)[0].missing.clone();
        document.define(0, &missing);
        assert_eq!(texts(&document), ["a sin(b x)", "a = 1", "b = 1", "x"]);
        let slider = document.slider(1, &lines(&document)).unwrap();
        assert_eq!((slider.low, slider.high, slider.value), (-10.0, 10.0, 1.0));
        document.set_number(1, slider.moved(1.0));
        assert_eq!(document.rows[1].text, "a = 1.2");
        assert_eq!(slider.at(0.5), 0.0);
        assert_eq!(document.slider(0, &lines(&document)), None);
    }

    #[test]
    fn a_range_sets_the_ends_of_a_slider() {
        let mut document = document(&["a = 3"]);
        for (text, value, ends) in [
            ("a = 0..5", "a = 3", (0.0, 5.0)),
            ("a=4 .. 5", "a = 4", (4.0, 5.0)),
            ("b = -2..2", "b = 0", (-2.0, 2.0)),
        ] {
            document.rows[0].text = text.into();
            document.take_range(0);
            assert_eq!(
                (document.rows[0].text.as_str(), document.rows[0].range),
                (value, Some(ends)),
                "{text}"
            );
            document.rows[0].text = "a = 3".into();
        }
        assert_eq!(range("f(x) = 0..5"), None);
        assert_eq!(range("a = 1..1"), None);
    }

    #[test]
    fn dragging_rewrites_the_numbers_in_the_text() {
        let mut document = document(&[
            "P = (1, 2)",
            "v = (a, -3)",
            "a = 2",
            "A = [1, 0; 0, 1]",
            "Q = (P)",
            "w = (2+1, 1)",
        ]);
        let known = lines(&document);
        let handles = document.handles(&known);
        assert_eq!(
            handles.iter().map(|h| h.row).collect::<Vec<_>>(),
            [0, 1, 3, 3, 5]
        );
        let pixel = [0.01, 0.01];
        document.drag(&handles[0], [3.1432, -2.0], pixel, &known);
        document.drag(&handles[1], [4.0, 0.5], pixel, &known);
        document.drag(&handles[3], [1.5, 2.0], pixel, &known);
        document.drag(&handles[4], [9.0, 5.0], pixel, &known);
        assert_eq!(
            texts(&document),
            [
                "P = (3.14, -2)",
                "v = (a, 0.5)",
                "a = 4",
                "A = [1, 1.5; 0, 2]",
                "Q = (P)",
                "w = (2+1, 5)"
            ]
        );
    }

    #[test]
    fn sheets_survive_being_saved() {
        let folder = tempfile::tempdir().unwrap();
        let view = View::new((-3.0, 5.0), (0.0, 2.0), [400.0, 300.0]);
        let mut row = Row::new("a = 2");
        row.range = Some((0.0, 5.0));
        let saved = Saved::new(
            &[row, Row::default(), Row::new("π x")],
            Some(&view),
            Some(&Space::default()),
            true,
        );
        assert_eq!(saved.rows.len(), 2, "empty rows are left out");
        let path = folder.path().join("sheet.plot");
        saved.write(&path).unwrap();
        let read = Saved::read(&path).unwrap();
        assert_eq!(read, saved);
        let again = read.view([400.0, 300.0]).unwrap();
        assert!((again.range(0).0 + 3.0).abs() < 1e-9 && (again.range(1).1 - 2.0).abs() < 1e-9);
        fs::write(&path, "{\"rows\":[{\"text\":\"x\"}]}").unwrap();
        assert_eq!(
            Saved::read(&path).unwrap().rows,
            [Row::new("x")],
            "only the texts are required"
        );
        fs::write(&path, "nonsense").unwrap();
        assert!(Saved::read(&path).is_err());
    }

    #[test]
    fn the_latest_session_opens_again_and_old_ones_disappear() {
        let folder = tempfile::tempdir().unwrap();
        let sessions = Sessions::within(folder.path().join("plot"));
        assert_eq!(sessions.recent().count(), 0);
        for i in 0..KEPT + 5 {
            let path = sessions
                .fresh()
                .unwrap()
                .with_file_name(format!("{i:03}-999999999.plot"));
            Saved::new(&[Row::new(format!("x + {i}"))], None, None, false)
                .write(&path)
                .unwrap();
        }
        sessions.tidy();
        let recent: Vec<_> = sessions.recent().collect();
        assert_eq!(recent.len(), KEPT);
        assert_eq!(recent[0].1.rows[0].text, format!("x + {}", KEPT + 4));
        let own = sessions.claim(&recent[0].0).unwrap();
        assert!(own.exists() && !recent[0].0.exists());
        assert!(sessions.claim(&recent[0].0).is_err());
    }
}
