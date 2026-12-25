pub mod record;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    Pass,
    Fail,
    Timeout,
    Error,
    Skip,
    Infra,
}

impl Status {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Timeout => "TIMEOUT",
            Self::Error => "ERROR",
            Self::Skip => "SKIP",
            Self::Infra => "INFRA",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Testharness,
    Crashtest,
    Reftest,
    Testdriver,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubtestStatus {
    Pass,
    Fail,
    Timeout,
    #[serde(rename = "NOTRUN")]
    NotRun,
    Error,
    PreconditionFailed,
    Skip,
}

impl SubtestStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Timeout => "TIMEOUT",
            Self::NotRun => "NOTRUN",
            Self::Error => "ERROR",
            Self::PreconditionFailed => "PRECONDITION_FAILED",
            Self::Skip => "SKIP",
        }
    }

    pub fn of(subtest: &Value) -> Result<Self, String> {
        let status = subtest.get("status").unwrap_or(&Value::Null);
        Self::deserialize(status).map_err(|error| format!("subtest status {status}: {error}"))
    }

    #[must_use]
    pub fn is_failure(self) -> bool {
        match self {
            Self::Fail | Self::Timeout | Self::NotRun | Self::Error | Self::PreconditionFailed => {
                true
            }
            Self::Pass | Self::Skip => false,
        }
    }

    #[must_use]
    pub fn from_harness_code(code: u64) -> Option<Self> {
        match code {
            0 => Some(Self::Pass),
            1 => Some(Self::Fail),
            2 => Some(Self::Timeout),
            3 => Some(Self::NotRun),
            4 => Some(Self::PreconditionFailed),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Subtest {
    pub name: String,
    pub status: SubtestStatus,
    pub message: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Outcome {
    pub id: String,
    pub status: Status,
    pub message: Option<String>,
    pub duration: Duration,
    pub subtests: Vec<Subtest>,
    pub testharness: bool,
}

pub fn write_report(path: &Path, outcomes: &[Outcome]) -> io::Result<()> {
    let results: Vec<Value> = outcomes
        .iter()
        .map(|outcome| {
            let overall = if outcome.testharness {
                match outcome.status {
                    Status::Pass | Status::Fail => "OK",
                    Status::Timeout => "TIMEOUT",
                    Status::Error => "ERROR",
                    Status::Skip => "SKIP",
                    Status::Infra => "INFRA",
                }
            } else {
                outcome.status.as_str()
            };
            let subtests: Vec<Value> = if outcome.testharness {
                outcome
                    .subtests
                    .iter()
                    .map(|subtest| {
                        json!({
                            "name": subtest.name,
                            "status": subtest.status.as_str(),
                            "message": subtest.message,
                            "expected": "PASS",
                            "known_intermittent": [],
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            json!({
                "test": outcome.id,
                "subsuite": "",
                "status": overall,
                "message": outcome.message,
                "duration": outcome.duration.as_secs_f64() * 1000.0,
                "known_intermittent": [],
                "subtests": subtests,
            })
        })
        .collect();
    let report = json!({ "results": results });
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer(&mut writer, &report)?;
    writer.write_all(b"\n")
}

pub struct Comparison {
    pub regressions: Vec<String>,
    pub fixes: Vec<String>,
    pub new_failures: Vec<String>,
    pub missing: Vec<String>,
}

impl Comparison {
    #[must_use]
    pub fn failed(&self) -> bool {
        !self.regressions.is_empty() || !self.new_failures.is_empty()
    }
}

pub fn compare(baseline: &Path, outcomes: &[Outcome]) -> io::Result<Comparison> {
    let text = std::fs::read_to_string(baseline)?;
    let report: Value = serde_json::from_str(&text).map_err(io::Error::other)?;
    let results = report
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| io::Error::other("baseline has no results array"))?;
    let mut previous = BTreeMap::new();
    for result in results {
        let Some(id) = result.get("test").and_then(Value::as_str) else {
            continue;
        };
        previous.insert(id.to_owned(), verdict(result).to_owned());
    }
    let mut comparison = Comparison {
        regressions: Vec::new(),
        fixes: Vec::new(),
        new_failures: Vec::new(),
        missing: Vec::new(),
    };
    let mut seen = BTreeSet::new();
    for outcome in outcomes {
        seen.insert(outcome.id.as_str());
        let current = outcome.status.as_str();
        match previous.get(&outcome.id).map(String::as_str) {
            previous
                if matches!(previous, Some("INFRA" | "FLAKY"))
                    || (previous.is_none() && matches!(current, "INFRA" | "FLAKY")) => {}
            Some("PASS" | "SKIP") if current == "FAIL" => {
                comparison.regressions.push(outcome.id.clone());
            }
            Some("PASS") if matches!(current, "SKIP" | "TIMEOUT" | "ERROR") => {
                comparison.regressions.push(outcome.id.clone());
            }
            Some("FAIL" | "TIMEOUT" | "ERROR" | "CRASH") if current == "PASS" => {
                comparison.fixes.push(outcome.id.clone());
            }
            None if current == "FAIL" => comparison.new_failures.push(outcome.id.clone()),
            _ => {}
        }
    }
    for test in previous.keys() {
        if !seen.contains(test.as_str()) {
            comparison.missing.push(test.clone());
        }
    }
    Ok(comparison)
}

#[must_use]
pub fn verdict(result: &Value) -> &str {
    let status = result.get("status").and_then(Value::as_str);
    if let Some(status) = status
        && matches!(status, "TIMEOUT" | "ERROR" | "CRASH" | "INFRA" | "FLAKY")
    {
        return status;
    }
    let subtests = result.get("subtests").and_then(Value::as_array);
    if let Some(subtests) = subtests
        && subtests
            .iter()
            .any(|subtest| SubtestStatus::of(subtest).map_or(true, SubtestStatus::is_failure))
    {
        return "FAIL";
    }
    match status {
        Some("OK" | "PASS") => "PASS",
        Some(other) => other,
        None => {
            if subtests.is_some_and(|subtests| {
                subtests
                    .iter()
                    .any(|subtest| SubtestStatus::of(subtest) == Ok(SubtestStatus::Pass))
            }) {
                "PASS"
            } else {
                "SKIP"
            }
        }
    }
}

pub fn summarize(outcomes: &[Outcome], wall: Duration, verbose: bool) {
    let mut pass = 0;
    let mut fail = 0;
    let mut timeout = 0;
    let mut error = 0;
    let mut skip = 0;
    let mut infra = 0;
    let mut failures = Vec::new();
    let mut slowest: Vec<&Outcome> = outcomes.iter().collect();
    for outcome in outcomes {
        match outcome.status {
            Status::Pass => pass += 1,
            Status::Fail => {
                fail += 1;
                failures.push(outcome);
            }
            Status::Timeout => timeout += 1,
            Status::Error => error += 1,
            Status::Skip => skip += 1,
            Status::Infra => infra += 1,
        }
    }
    slowest.sort_by_key(|outcome| std::cmp::Reverse(outcome.duration));
    let count = u32::try_from(outcomes.len()).unwrap_or(u32::MAX);
    println!(
        "{} tests in {:.1?} ({:.2} ms/test): {pass} pass, {fail} fail, {timeout} timeout, \
         {error} error, {skip} skip, {infra} infra",
        outcomes.len(),
        wall,
        wall.as_secs_f64() * 1000.0 / f64::from(count)
    );
    if verbose {
        for outcome in failures {
            println!(
                "FAIL {} :: {}",
                outcome.id,
                outcome.message.as_deref().unwrap_or("")
            );
        }
        for outcome in slowest.iter().take(10) {
            println!("SLOW {:>8.1?} {}", outcome.duration, outcome.id);
        }
    }
}

pub fn print_comparison(comparison: &Comparison) {
    for test in &comparison.regressions {
        println!("REGRESSION {test}");
    }
    for test in &comparison.new_failures {
        println!("NEW-FAILURE {test}");
    }
    for test in &comparison.fixes {
        println!("FIXED {test}");
    }
    println!(
        "baseline diff: {} regressions, {} new failures, {} fixes, {} tests not selected",
        comparison.regressions.len(),
        comparison.new_failures.len(),
        comparison.fixes.len(),
        comparison.missing.len()
    );
}
