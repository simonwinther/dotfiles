//! Searching by typing: every entry of the ring, or every package in nixpkgs.
use super::menu::{self, Entry, Menu};
use std::{collections::HashSet, path::Path};

/// As many as the ring shows at once.
const RESULTS: usize = 8;
/// Separates the menus on the way to an entry in the identity of a result.
const STEP: char = '\n';

/// The best results of a search, and how many there are in all.
#[derive(Default)]
pub struct Matches {
    pub best: Vec<Entry>,
    pub count: usize,
}

/// An entry together with the menus that lead to it.
pub struct Found<'a> {
    pub path: Vec<&'a Entry>,
    pub entry: &'a Entry,
    /// Its own name on the command line, such as `sound/speakers`.
    pub address: String,
}

/// Everything in a menu and the menus below it, in the order of the ring.
pub fn all(menu: &Menu) -> Vec<Found<'_>> {
    fn visit<'a>(
        menu: &'a Menu,
        path: &[&'a Entry],
        parent: &str,
        taken: &mut HashSet<String>,
        found: &mut Vec<Found<'a>>,
    ) {
        for entry in &menu.entries {
            let below = [path, &[entry]].concat();
            if menu::continues(entry) {
                let rest = entry.submenu().into_iter();
                rest.for_each(|rest| visit(rest, &below, parent, taken, found));
                continue;
            }
            let own = Some(slug(entry.name())).filter(|name| !name.is_empty());
            let own = format!("{parent}{}", own.unwrap_or_else(|| slug(&entry.id)));
            // Two devices may share a name, but not an address.
            let mut address = own.clone();
            let mut number = 1;
            while !taken.insert(address.clone()) {
                number += 1;
                address = format!("{own}-{number}");
            }
            let parent = format!("{address}/");
            let path = path.to_vec();
            found.push(Found {
                path,
                entry,
                address,
            });
            if let Some(submenu) = entry.submenu() {
                visit(submenu, &below, &parent, taken, found);
            }
        }
    }
    let mut found = vec![];
    visit(menu, &[], "", &mut HashSet::new(), &mut found);
    found
}

fn slug(name: &str) -> String {
    let words = name.split(|c: char| !c.is_alphanumeric());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join("-").to_lowercase()
}

/// The entries that match best. Their identity is their path, for `steps`.
pub fn search(root: &Menu, hidden: &[Entry], query: &str) -> Matches {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Matches {
            best: root.entries.clone(),
            count: root.entries.len(),
        };
    }
    let hidden = hidden.iter().map(|entry| Found {
        path: vec![],
        entry,
        address: String::new(),
    });
    let mut matches: Vec<_> = all(root)
        .into_iter()
        .chain(hidden)
        .filter_map(|found| {
            let name = found.entry.name().to_lowercase();
            let menus: Vec<_> = found.path.iter().map(|e| e.label.as_str()).collect();
            let context = format!("{} {}", found.entry.terms, menus.join(" ")).to_lowercase();
            let rank = rank(&query, &name, &context)
                .or_else(|| abbreviates(&query, &name).then_some(LOOSE))?;
            // What cannot be chosen right now comes last among equals.
            Some(((rank, !found.entry.enabled, found.path.len()), found))
        })
        .collect();
    matches.sort_by_key(|(rank, _)| *rank);
    let count = matches.len();
    let best = matches
        .into_iter()
        .take(RESULTS)
        .map(|(_, found)| {
            let mut entry = found.entry.clone();
            let steps = found.path.iter().filter(|step| !menu::continues(step));
            let menus: Vec<_> = steps.map(|step| step.label.as_str()).collect();
            if entry.note.is_empty() {
                entry.note = [menus.as_slice(), &[entry.name()]].concat().join("  ›  ");
            }
            let path: Vec<_> = found.path.iter().map(|e| e.id.as_str()).collect();
            entry.id = [path.as_slice(), &[&found.entry.id]]
                .concat()
                .join(&STEP.to_string());
            entry
        })
        .collect();
    Matches { best, count }
}
/// The path of a result, ending with the identity that the entry has in its own menu.
pub fn steps(result: &str) -> impl DoubleEndedIterator<Item = &str> {
    result.split(STEP)
}

/// The worst rank, for names that only contain the letters in order.
const LOOSE: u8 = 9;

/// How well a query fits, from 0 for the very name. None if one of its words is missing.
/// Everything is in lower case.
fn rank(query: &str, name: &str, context: &str) -> Option<u8> {
    if name == query {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(1);
    }
    query
        .split_whitespace()
        .map(|word| {
            Some(match (place(name, word), place(context, word)) {
                (Some(Place::Start), _) => 2,
                (Some(Place::Word), _) => 3,
                (Some(Place::Inside), _) => 5,
                (_, Some(Place::Start | Place::Word)) => 4,
                (_, Some(Place::Inside)) => 6,
                (None, None) => return None,
            })
        })
        .try_fold(0, |worst, rank| Some(rank?.max(worst)))
}
enum Place {
    Start,
    Word,
    Inside,
}
fn place(text: &str, word: &str) -> Option<Place> {
    let first = text.find(word)?;
    if first == 0 {
        return Some(Place::Start);
    }
    let starts = |at: usize| !text.as_bytes()[at - 1].is_ascii_alphanumeric();
    let begins = text.match_indices(word).any(|(at, _)| at > 0 && starts(at));
    Some(if begins { Place::Word } else { Place::Inside })
}
/// Whether the letters appear in this order, so that "shd" finds "shut down".
fn abbreviates(query: &str, name: &str) -> bool {
    let mut letters = name.chars();
    query
        .chars()
        .filter(|c| !c.is_whitespace())
        .all(|wanted| letters.any(|c| c == wanted))
}

/// The command that a package is for counts almost as much as its name, so that "rg"
/// finds ripgrep.
fn rank_package(query: &str, name: &str, program: &str, context: &str) -> Option<u8> {
    match rank(query, name, context) {
        Some(0) => Some(0),
        _ if program == query => Some(1),
        rank => rank.map(|rank| rank + 1),
    }
}

/// An index of nixpkgs, one line per package: name, version, main program, description.
pub struct Packages {
    text: String,
    /// The same bytes in lower case.
    lower: String,
    lines: Vec<Line>,
}
struct Line {
    start: usize,
    name: usize,
    version: usize,
    program: usize,
    end: usize,
}
impl Packages {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::new(std::fs::read_to_string(path)?))
    }
    fn new(text: String) -> Self {
        let mut lines = vec![];
        let mut start = 0;
        for line in text.split_inclusive('\n') {
            let end = start + line.trim_end_matches('\n').len();
            let mut tabs = text[start..end]
                .match_indices('\t')
                .map(|(at, _)| start + at);
            if let (Some(name), Some(version), Some(program)) =
                (tabs.next(), tabs.next(), tabs.next())
            {
                lines.push(Line {
                    start,
                    name,
                    version,
                    program,
                    end,
                });
            }
            start += line.len();
        }
        Self {
            // Unlike full lowercasing, this keeps every byte in its place.
            lower: text.to_ascii_lowercase(),
            text,
            lines,
        }
    }
    pub fn count(&self) -> usize {
        self.lines.len()
    }

    fn entry(&self, line: &Line) -> Entry {
        menu::package(
            &self.text[line.start..line.name],
            &self.text[line.name + 1..line.version],
            &self.text[line.version + 1..line.program],
            &self.text[line.program + 1..line.end],
        )
    }
    /// The packages that match best. Among equals, short names come first.
    pub fn search(&self, query: &str) -> Matches {
        let query = query.trim().to_ascii_lowercase();
        let mut matches: Vec<_> = self
            .lines
            .iter()
            .filter_map(|line| {
                let name = &self.lower[line.start..line.name];
                let program = &self.lower[line.version + 1..line.program];
                let context = &self.lower[line.version + 1..line.end];
                let rank = rank_package(&query, name, program, context)?;
                Some(((rank, name.len(), name), line))
            })
            .collect();
        let count = matches.len();
        if count > RESULTS {
            matches.select_nth_unstable_by_key(RESULTS, |(rank, _)| *rank);
            matches.truncate(RESULTS);
        }
        matches.sort_unstable_by_key(|(rank, _)| *rank);
        let best = matches.iter().map(|(_, line)| self.entry(line)).collect();
        Matches { best, count }
    }
    /// The named packages, leaving out those that do not exist.
    pub fn named(&self, names: &[String]) -> Vec<Entry> {
        let line = |name: &String| {
            let is = |line: &&Line| self.text[line.start..line.name] == **name;
            self.lines.iter().find(is)
        };
        let known = names.iter().filter_map(line).take(RESULTS);
        known.map(|line| self.entry(line)).collect()
    }
}
