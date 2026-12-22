use std::collections::{BTreeSet, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use wpt_report::Outcome;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stale {
    Died,
    TimedOut,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Record {
    Start { id: String },
    Done { outcome: Outcome },
}

#[derive(Default)]
pub struct Resumed {
    pub done: HashMap<String, Outcome>,
    pub stale: BTreeSet<String>,
}

pub struct Journal {
    file: Mutex<File>,
}

impl Journal {
    pub fn open(path: &Path) -> io::Result<(Self, Resumed)> {
        let resumed = read(path)?;
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok((
            Self {
                file: Mutex::new(file),
            },
            resumed,
        ))
    }

    pub fn start(&self, id: &str) {
        self.append(&Record::Start { id: id.to_owned() });
    }

    pub fn finish(&self, outcome: &Outcome) {
        self.append(&Record::Done {
            outcome: outcome.clone(),
        });
    }

    fn append(&self, record: &Record) {
        let Ok(mut line) = serde_json::to_vec(record) else {
            return;
        };
        line.push(b'\n');
        let mut file = match self.file.lock() {
            Ok(file) => file,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Err(error) = file.write_all(&line) {
            eprintln!("wpt-harness: cannot write the journal: {error}");
        }
    }
}

fn read(path: &Path) -> io::Result<Resumed> {
    let mut resumed = Resumed::default();
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(resumed),
        Err(error) => return Err(error),
    };
    let mut started = BTreeSet::new();
    for line in BufReader::new(file).lines() {
        let line = line?;
        let Ok(record) = serde_json::from_str::<Record>(&line) else {
            continue;
        };
        match record {
            Record::Start { id } => {
                started.insert(id);
            }
            Record::Done { outcome } => {
                resumed.done.insert(outcome.id.clone(), outcome);
            }
        }
    }
    resumed.stale = started
        .into_iter()
        .filter(|id| !resumed.done.contains_key(id))
        .collect();
    Ok(resumed)
}

#[must_use]
pub fn stale_message(stale: Stale) -> &'static str {
    match stale {
        Stale::Died => "the harness process died while this file ran",
        Stale::TimedOut => "the harness attempt timed out while this file ran",
    }
}
