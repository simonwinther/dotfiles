//! Daily reference rates of the European Central Bank. The whole table is downloaded, so nobody
//! learns which amounts are converted, and it stays on disk for the time without a connection.
use crate::backend::Backend;
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, NaiveDate};
use std::{
    collections::HashMap,
    io::Write,
    path::Path,
    process::Command,
    time::{Duration, SystemTime},
};

const ADDRESS: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
/// The bank publishes once per working day.
const FRESH: Duration = Duration::from_secs(4 * 60 * 60);
/// Without a connection, typing must not wait for every key.
const RETRY: Duration = Duration::from_secs(5 * 60);

#[derive(Debug)]
pub struct Rates {
    day: NaiveDate,
    per_euro: HashMap<String, f64>,
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let value = tag.split_once(&format!(" {name}="))?.1;
    let quote = value.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    value[1..].split_once(quote).map(|(value, _)| value)
}

impl Rates {
    fn parse(table: &str) -> Result<Self> {
        let day = table
            .split('<')
            .find_map(|tag| attribute(tag, "time"))
            .context("Exchange rates have no date")?
            .parse()?;
        let mut per_euro: HashMap<_, _> = table
            .split('<')
            .filter_map(|tag| {
                let rate = attribute(tag, "rate")?.parse().ok()?;
                (rate > 0.0).then_some((attribute(tag, "currency")?.to_owned(), rate))
            })
            .collect();
        ensure!(!per_euro.is_empty(), "Exchange rates are empty");
        per_euro.insert("EUR".into(), 1.0);
        Ok(Self { day, per_euro })
    }

    /// What one unit of a currency is worth in another.
    pub fn between(&self, from: &str, to: &str) -> Option<f64> {
        Some(self.per_euro.get(to)? / self.per_euro.get(from)?)
    }

    pub fn source(&self) -> String {
        let this_year = self.day.year() == chrono::Local::now().year();
        let day = self
            .day
            .format(if this_year { "%-d %b" } else { "%-d %b %Y" });
        format!("ECB {day}")
    }
}

fn download(file: &Path) -> Result<()> {
    let output = crate::process::output(
        Command::new("curl").args([
            "--disable",
            "--silent",
            "--show-error",
            "--fail",
            "--proto",
            "=https",
            "--max-time",
            "3",
            ADDRESS,
        ]),
        Duration::from_secs(4),
        256 * 1024,
        || false,
    )?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Rates::parse(std::str::from_utf8(&output.stdout)?)?;
    let directory = file.parent().context("Exchange rates have no directory")?;
    std::fs::create_dir_all(directory)?;
    let mut saved = tempfile::NamedTempFile::new_in(directory)?;
    saved.write_all(&output.stdout)?;
    saved.persist(file)?;
    Ok(())
}

/// The newest rates that can be had without a long wait.
pub fn current(backend: &Backend) -> Result<Rates> {
    let file = backend
        .paths
        .cache
        .join("desktop-search/exchange-rates.xml");
    // Parallel queries wait here for one download.
    let mut tried = backend.rates_tried.lock().unwrap();
    let within = |time: Option<SystemTime>, limit| {
        time.and_then(|time| time.elapsed().ok())
            .is_some_and(|age| age < limit)
    };
    let saved = file.metadata().and_then(|file| file.modified()).ok();
    if !within(saved, FRESH) && !within(*tried, RETRY) {
        *tried = Some(SystemTime::now());
        if let Err(error) = download(&file) {
            eprintln!("desktop-search: exchange rates were not updated: {error}");
        }
    }
    drop(tried);
    Rates::parse(&std::fs::read_to_string(file).context("No exchange rates yet")?)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const TABLE: &str = "<Cube><Cube time='2020-02-03'>
        <Cube currency='USD' rate='1.25'/><Cube currency=\"DKK\" rate=\"7.5\"/>
        <Cube currency='JPY' rate='150'/><Cube currency='GBP' rate='0.8'/></Cube></Cube>";

    pub fn rates() -> Rates {
        Rates::parse(TABLE).unwrap()
    }

    #[test]
    fn rates_between_any_two_currencies_go_through_the_euro() {
        let rates = rates();
        assert_eq!(rates.between("EUR", "DKK"), Some(7.5));
        assert_eq!(rates.between("USD", "DKK"), Some(6.0));
        assert_eq!(rates.between("DKK", "DKK"), Some(1.0));
        assert_eq!(rates.between("DKK", "XXX"), None);
        assert_eq!(rates.source(), "ECB 3 Feb 2020");
    }

    #[test]
    fn a_page_without_rates_never_replaces_the_table() {
        for page in [
            "",
            "<html>Sign in to this network</html>",
            "<Cube time='2020-02-03'/>",
            "<Cube time='soon'/><Cube currency='DKK' rate='7.5'/>",
            "<Cube time='2020-02-03'/><Cube currency='DKK' rate='0'/>",
        ] {
            assert!(Rates::parse(page).is_err(), "{page}");
        }
    }
}
