use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::verdict;

pub const RECORD_SCHEMA: u32 = 2;
pub const FAILURES_FILE: &str = "failures.jsonl.gz";
pub const HISTORY_FILE: &str = "history.jsonl.gz";
pub const HISTORY_RUNS: usize = 10;
const MAX_LISTED: usize = 40;
const SUMMARY_FILES: usize = 50;
const SUMMARY_SUBTESTS: usize = 20;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Counters {
    #[serde(default)]
    pub tests: u64,
    #[serde(default)]
    pub pass: u64,
    #[serde(default)]
    pub expected_fail: u64,
    #[serde(default)]
    pub unexpected: u64,
    #[serde(default)]
    pub timeout: u64,
    #[serde(default)]
    pub crash: u64,
    #[serde(default)]
    pub error: u64,
    #[serde(default)]
    pub skip: u64,
    #[serde(default)]
    pub infra: u64,
    #[serde(default)]
    pub flaky: u64,
    #[serde(default)]
    pub subtests: u64,
    #[serde(default)]
    pub subfail: u64,
    #[serde(default)]
    pub subtest_unreported: u64,
    #[serde(default)]
    pub time_ms: f64,
    #[serde(flatten)]
    pub subtest_statuses: BTreeMap<String, u64>,
}

impl Counters {
    pub fn add_assign(&mut self, other: &Self) {
        self.tests += other.tests;
        self.pass += other.pass;
        self.expected_fail += other.expected_fail;
        self.unexpected += other.unexpected;
        self.timeout += other.timeout;
        self.crash += other.crash;
        self.error += other.error;
        self.skip += other.skip;
        self.infra += other.infra;
        self.flaky += other.flaky;
        self.subtests += other.subtests;
        self.subfail += other.subfail;
        self.subtest_unreported += other.subtest_unreported;
        self.time_ms += other.time_ms;
        for (key, value) in &other.subtest_statuses {
            *self.subtest_statuses.entry(key.clone()).or_insert(0) += value;
        }
    }

    #[must_use]
    pub fn subtest_count(&self, key: &str) -> u64 {
        if key == "subtest_unreported" {
            self.subtest_unreported
        } else {
            self.subtest_statuses.get(key).copied().unwrap_or(0)
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Failure {
    pub test: String,
    #[serde(default)]
    pub subtest: String,
    #[serde(default = "default_fail_status")]
    pub status: String,
    #[serde(default)]
    pub chunk: String,
    #[serde(default)]
    pub message: String,
}

fn default_fail_status() -> String {
    String::from("FAIL")
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RunRecord {
    pub schema: u32,
    pub product_revision: Option<String>,
    pub wpt_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite: Option<String>,
    pub time_start: Option<f64>,
    pub time_end: Option<f64>,
    pub totals: Counters,
    pub areas: BTreeMap<String, Counters>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failures: Option<Vec<Failure>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infra: Option<Vec<Failure>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flaky: Option<Vec<Failure>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct IndexEntry {
    pub sha: Option<String>,
    pub date: String,
    pub wpt_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite: Option<String>,
    pub totals: Counters,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Regression {
    pub sha: Option<String>,
    pub previous_sha: Option<String>,
    pub wpt_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite: Option<String>,
    pub comparable: bool,
    pub regressions: Vec<Failure>,
    pub new_timeouts: Vec<Failure>,
    #[serde(default)]
    pub newly_measured: Vec<Failure>,
    pub fixes: Vec<Failure>,
    #[serde(default)]
    pub infra: Vec<Failure>,
    #[serde(default)]
    pub flaky: Vec<Failure>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attention {
    pub test: String,
    pub subtest: String,
    pub detail: String,
    pub status: String,
    pub chunk: String,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct FoldOutput {
    pub merged: Value,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DiffResult {
    pub regressions: Vec<Failure>,
    pub new_timeouts: Vec<Failure>,
    pub newly_measured: Vec<Failure>,
    pub fixes: Vec<Failure>,
    pub flaky: Vec<Failure>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct HistoryRun {
    pub sha: Option<String>,
    pub wpt_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite: Option<String>,
    pub date: String,
    #[serde(default)]
    pub measured: Vec<String>,
    #[serde(default)]
    pub failures: Vec<Failure>,
}

#[derive(Clone, Debug)]
pub struct PublishSummary {
    pub sha: String,
    pub date: String,
    pub diff: Regression,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RetryHistoryState {
    Ok,
    NoHistory,
    RevisionMismatch,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RetrySelection {
    pub state: RetryHistoryState,
    pub wpt_revision: Option<String>,
    pub history_runs: usize,
    pub comparable_runs: usize,
    pub new_results: Vec<Failure>,
    pub files: Vec<String>,
}

#[must_use]
pub fn is_hard_status(status: &str) -> bool {
    matches!(status, "TIMEOUT" | "CRASH" | "ERROR")
}

#[must_use]
pub fn is_infra_status(status: &str) -> bool {
    status == "INFRA"
}

#[must_use]
pub fn is_flaky_status(status: &str) -> bool {
    status == "FLAKY"
}

#[must_use]
pub fn is_timeout_status(status: &str) -> bool {
    matches!(status, "TIMEOUT" | "EXTERNAL-TIMEOUT")
}

#[must_use]
pub fn is_unmeasured_status(status: &str) -> bool {
    is_hard_status(status) || is_timeout_status(status) || matches!(status, "INFRA" | "FLAKY")
}

const INFRA_RENDERER: &str = "renderer unavailable: ";
const INFRA_CAUSES: [(&str, &str); 1] = [(
    "the harness process died while this file ran",
    "harness process died",
)];
const NAVIGATION_FAILURE: (&str, &str) = ("navigation failed: Failed", "navigation failed");

#[must_use]
pub fn infra_cause(message: &str) -> Option<&'static str> {
    let line = message.lines().next().unwrap_or("").trim();
    if line == "renderer unavailable: renderer process budget exhausted" {
        return Some("renderer process budget exhausted");
    }
    if line.starts_with(INFRA_RENDERER) {
        return Some("renderer unavailable");
    }
    INFRA_CAUSES
        .iter()
        .find(|(message, _)| line == *message)
        .map(|(_, cause)| *cause)
}

#[must_use]
pub fn navigation_cause(message: &str) -> Option<&'static str> {
    let line = message.lines().next().unwrap_or("").trim();
    (line == NAVIGATION_FAILURE.0).then_some(NAVIGATION_FAILURE.1)
}

#[must_use]
pub fn unhealthy_chunks(results: &[Value]) -> BTreeSet<String> {
    let mut chunks = BTreeSet::new();
    for result in results {
        if infra_cause(result.get("message").and_then(Value::as_str).unwrap_or("")).is_none() {
            continue;
        }
        let chunk = result
            .get("chunk")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        chunks.insert(chunk);
    }
    chunks
}

#[must_use]
pub fn effective_status<'a>(result: &'a Value, unhealthy: &BTreeSet<String>) -> &'a str {
    let status = verdict(result);
    if matches!(status, "PASS" | "SKIP" | "FLAKY") {
        return status;
    }
    let message = result.get("message").and_then(Value::as_str).unwrap_or("");
    if infra_cause(message).is_some() {
        return "INFRA";
    }
    let chunk = result.get("chunk").and_then(Value::as_str).unwrap_or("");
    if unhealthy.contains(chunk) && navigation_cause(message).is_some() {
        return "INFRA";
    }
    let subtests = result.get("subtests").and_then(Value::as_array);
    if subtests.is_some_and(|subtests| {
        subtests.iter().any(|subtest| {
            infra_cause(subtest.get("message").and_then(Value::as_str).unwrap_or("")).is_some()
        })
    }) {
        return "INFRA";
    }
    status
}

#[must_use]
pub fn group_of(test: &str) -> String {
    let parts: Vec<&str> = test.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() <= 1 {
        return String::from("(root)");
    }
    if parts[0] == "third_party" && parts.get(1) == Some(&"test262") {
        return String::from("test262");
    }
    if parts[1].contains('.') {
        return parts[0].to_owned();
    }
    format!("{}/{}", parts[0], parts[1])
}

#[must_use]
pub fn is_expected(entry: &Value) -> bool {
    let status = entry.get("status").and_then(Value::as_str);
    if let Some(status) = status
        && let Some(intermittent) = entry.get("known_intermittent").and_then(Value::as_array)
        && intermittent
            .iter()
            .any(|item| item.as_str() == Some(status))
    {
        return true;
    }
    match entry.get("expected").and_then(Value::as_str) {
        None => true,
        Some(expected) => status == Some(expected),
    }
}

#[must_use]
pub fn unexpected_subs(subtests: &[Value]) -> Vec<&Value> {
    subtests
        .iter()
        .filter(|sub| {
            sub.get("status").and_then(Value::as_str) != Some("SKIP") && !is_expected(sub)
        })
        .collect()
}

fn format_status_detail(status: &str, result: &Value) -> String {
    let message = result
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if message.is_empty() {
        status.to_owned()
    } else {
        format!("{status} {message}")
    }
}

fn tally_subtests(row: &mut Counters, subtests: &[Value]) -> usize {
    let sub_failed = subtests
        .iter()
        .filter(|sub| {
            !matches!(
                sub.get("status").and_then(Value::as_str),
                Some("PASS" | "SKIP")
            )
        })
        .count();
    row.subtests += u64::try_from(subtests.len()).unwrap_or(u64::MAX);
    row.subfail += u64::try_from(sub_failed).unwrap_or(u64::MAX);
    for sub in subtests {
        let status_name = sub
            .get("status")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map_or_else(
                || String::from("unknown"),
                |value| value.to_ascii_lowercase().replace('-', "_"),
            );
        let key = format!("subtest_{status_name}");
        if key == "subtest_unreported" {
            row.subtest_unreported += 1;
        } else {
            *row.subtest_statuses.entry(key).or_insert(0) += 1;
        }
    }
    sub_failed
}

#[must_use]
pub fn classify_results(results: &[Value]) -> (BTreeMap<String, Counters>, Vec<Attention>) {
    classify_results_with(results, &unhealthy_chunks(results))
}

fn classify_results_with(
    results: &[Value],
    unhealthy: &BTreeSet<String>,
) -> (BTreeMap<String, Counters>, Vec<Attention>) {
    let mut rows: BTreeMap<String, Counters> = BTreeMap::new();
    let mut attention: Vec<Attention> = Vec::new();
    for result in results {
        let test = result.get("test").and_then(Value::as_str).unwrap_or("?");
        let row = rows.entry(group_of(test)).or_default();
        row.tests += 1;
        row.time_ms += result
            .get("duration")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let subtests = result
            .get("subtests")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let mismatched = unexpected_subs(subtests);
        let sub_failed = tally_subtests(row, subtests);
        let status = effective_status(result, unhealthy);
        let chunk = result
            .get("chunk")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let message = result
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if status == "SKIP" {
            row.skip += 1;
        } else if is_infra_status(status) {
            row.infra += 1;
            attention.push(entry(
                test,
                String::new(),
                format_status_detail(status, result),
                status,
                &chunk,
                message,
            ));
        } else if is_flaky_status(status) {
            row.flaky += 1;
            attention.push(entry(
                test,
                String::new(),
                format_status_detail(status, result),
                status,
                &chunk,
                message,
            ));
        } else if is_hard_status(status) {
            match status {
                "TIMEOUT" => row.timeout += 1,
                "CRASH" => row.crash += 1,
                "ERROR" => row.error += 1,
                _ => {}
            }
            attention.push(entry(
                test,
                String::new(),
                format_status_detail(status, result),
                status,
                &chunk,
                message,
            ));
        } else if !is_expected(result) || !mismatched.is_empty() {
            row.unexpected += 1;
            if !is_expected(result) {
                attention.push(entry(
                    test,
                    String::new(),
                    format_status_detail(status, result),
                    status,
                    &chunk,
                    message,
                ));
            }
            for sub in mismatched {
                let sub_status = sub.get("status").and_then(Value::as_str).unwrap_or("ERROR");
                attention.push(entry(
                    test,
                    sub.get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_owned(),
                    sub_status.to_owned(),
                    sub_status,
                    &chunk,
                    sub.get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                ));
            }
        } else if sub_failed > 0 || !matches!(status, "PASS" | "OK") {
            row.expected_fail += 1;
        } else {
            row.pass += 1;
        }
    }
    (rows, attention)
}

fn entry(
    test: &str,
    subtest: String,
    detail: String,
    status: &str,
    chunk: &str,
    message: String,
) -> Attention {
    Attention {
        test: test.to_owned(),
        subtest,
        detail,
        status: status.to_owned(),
        chunk: chunk.to_owned(),
        message,
    }
}

#[must_use]
pub fn format_results_table(results: &[Value]) -> Option<String> {
    if results.is_empty() {
        return None;
    }
    let (rows, attention) = classify_results(results);
    let width = rows.keys().map(String::len).max().unwrap_or(0);
    let mut out = String::new();
    let header = format!(
        "{:<width$}  tests  pass  expfail  unexp  timeout  crash  error  skip  infra  flaky  subtests  subfail  test time",
        "directory"
    );
    let divider = "-".repeat(header.len());
    out.push_str(&header);
    out.push('\n');
    out.push_str(&divider);
    out.push('\n');

    let format_line = |name: &str, row: &Counters| -> String {
        format!(
            "{:<width$}  {:5}  {:4}  {:7}  {:5}  {:7}  {:5}  {:5}  {:4}  {:5}  {:5}  {:8}  {:7}  {:8.1}s",
            name,
            row.tests,
            row.pass,
            row.expected_fail,
            row.unexpected,
            row.timeout,
            row.crash,
            row.error,
            row.skip,
            row.infra,
            row.flaky,
            row.subtests,
            row.subfail,
            row.time_ms / 1000.0
        )
    };

    let mut totals = Counters::default();
    for (directory, row) in &rows {
        totals.add_assign(row);
        out.push_str(&format_line(directory, row));
        out.push('\n');
    }
    out.push_str(&divider);
    out.push('\n');
    out.push_str(&format_line("TOTAL", &totals));
    out.push_str("\n\n");
    let _ = writeln!(out, "needs attention ({} entries):", attention.len());
    for entry in attention.iter().take(MAX_LISTED) {
        let sub = if entry.subtest.is_empty() {
            "(test)"
        } else {
            entry.subtest.as_str()
        };
        let _ = writeln!(out, "  {:10} {} :: {sub}", entry.detail, entry.test);
    }
    if attention.len() > MAX_LISTED {
        let _ = writeln!(out, "  ... and {} more", attention.len() - MAX_LISTED);
    }
    Some(out)
}

pub fn load_report(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let data: Value = serde_json::from_str(&text)
        .map_err(|error| format!("{} is not valid JSON ({error})", path.display()))?;
    if !data.is_object() {
        return Err(format!("{} is not a wptreport object", path.display()));
    }
    Ok(data)
}

fn fold_metadata(
    report: &Path,
    data: &Value,
    run_info: &mut Option<Value>,
    subsuites: &mut Map<String, Value>,
    warnings: &mut Vec<String>,
) {
    match data.get("run_info") {
        Some(info) if info.is_object() => {
            if let Some(existing) = run_info.as_ref() {
                if existing != info {
                    warnings.push(format!(
                        "{}: run_info differs from the first report",
                        report.display()
                    ));
                }
            } else {
                *run_info = Some(info.clone());
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => {
            warnings.push(format!(
                "{}: run_info is not an object; ignored",
                report.display()
            ));
        }
    }
    if let Some(obj) = data.get("subsuites").and_then(Value::as_object) {
        for (key, value) in obj {
            if let Some(existing) = subsuites.get(key) {
                if existing != value {
                    warnings.push(format!(
                        "{}: subsuite '{key}' differs; first wins",
                        report.display()
                    ));
                }
            } else {
                subsuites.insert(key.clone(), value.clone());
            }
        }
    }
}

pub fn fold_reports(loaded: &[(PathBuf, Value)]) -> Result<FoldOutput, String> {
    let mut results: Vec<Value> = Vec::new();
    let mut where_seen: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut run_info: Option<Value> = None;
    let mut subsuites: Map<String, Value> = Map::new();
    let mut starts: Vec<f64> = Vec::new();
    let mut ends: Vec<f64> = Vec::new();
    let mut empty: Vec<String> = Vec::new();

    for (index, (report, data)) in loaded.iter().enumerate() {
        let chunk = match data.get("results") {
            None | Some(Value::Null) => &[][..],
            Some(Value::Array(items)) => items.as_slice(),
            Some(_) => {
                warnings.push(format!(
                    "{}: results is not a list; skipped",
                    report.display()
                ));
                continue;
            }
        };
        if chunk.is_empty() {
            empty.push(report.display().to_string());
        }
        for result in chunk {
            let Some(test) = result
                .as_object()
                .and_then(|obj| obj.get("test"))
                .and_then(Value::as_str)
                .filter(|test| !test.is_empty())
            else {
                return Err(format!("a result in {} has no test id", report.display()));
            };
            let subsuite = result
                .get("subsuite")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let key = (subsuite, test.to_owned());
            if let Some(&first) = where_seen.get(&key) {
                if first == index {
                    return Err(format!("{test} appears twice in {}", report.display()));
                }
                return Err(format!(
                    "{test} appears in {} and {}",
                    loaded[first].0.display(),
                    report.display()
                ));
            }
            where_seen.insert(key, index);
            let mut result = result.clone();
            let chunk = report
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("")
                .trim_start_matches("wpt-report-")
                .to_owned();
            if let Some(object) = result.as_object_mut() {
                object.insert(String::from("chunk"), Value::String(chunk));
            }
            results.push(result);
        }
        fold_metadata(report, data, &mut run_info, &mut subsuites, &mut warnings);
        if let Some(start) = data.get("time_start").and_then(Value::as_f64) {
            starts.push(start);
        }
        if let Some(end) = data.get("time_end").and_then(Value::as_f64) {
            ends.push(end);
        }
    }

    if !empty.is_empty() {
        warnings.push(format!("no results in {}", empty.join(", ")));
    }

    results.sort_by(|left, right| {
        let l_sub = left.get("subsuite").and_then(Value::as_str).unwrap_or("");
        let r_sub = right.get("subsuite").and_then(Value::as_str).unwrap_or("");
        let l_test = left.get("test").and_then(Value::as_str).unwrap_or("");
        let r_test = right.get("test").and_then(Value::as_str).unwrap_or("");
        (l_sub, l_test).cmp(&(r_sub, r_test))
    });

    let mut merged = Map::new();
    merged.insert(String::from("results"), Value::Array(results));
    if let Some(info) = run_info {
        merged.insert(String::from("run_info"), info);
    }
    if !subsuites.is_empty() {
        merged.insert(String::from("subsuites"), Value::Object(subsuites));
    }
    if let Some(min_start) = starts.into_iter().reduce(f64::min) {
        merged.insert(String::from("time_start"), json!(min_start));
    }
    if let Some(max_end) = ends.into_iter().reduce(f64::max) {
        merged.insert(String::from("time_end"), json!(max_end));
    }
    Ok(FoldOutput {
        merged: Value::Object(merged),
        warnings,
    })
}

#[must_use]
pub fn epoch_seconds(value: Option<&Value>) -> Option<f64> {
    let number = value?.as_f64()?;
    if number <= 0.0 {
        return None;
    }
    if number > 1e11 {
        Some(number / 1000.0)
    } else {
        Some(number)
    }
}

pub fn read_corpus(path: &Path) -> Result<BTreeMap<String, u64>, String> {
    let raw = std::fs::read(path)
        .map_err(|error| format!("corpus: cannot read {}: {error}", path.display()))?;
    let bytes = if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut decoder = GzDecoder::new(&raw[..]);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|error| format!("corpus: cannot read {}: {error}", path.display()))?;
        out
    } else {
        raw
    };
    let data: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("corpus: cannot read {}: {error}", path.display()))?;
    let Some(obj) = data.as_object() else {
        return Err(format!("corpus: {} is not a JSON object", path.display()));
    };
    let mut counts = BTreeMap::new();
    for (test, total) in obj {
        if let Some(count) = total.as_u64()
            && count > 0
        {
            counts.insert(test.clone(), count);
        }
    }
    if counts.is_empty() {
        return Err(format!("corpus: {} has no subtest counts", path.display()));
    }
    Ok(counts)
}

pub fn enroll_subtests(
    rows: &mut BTreeMap<String, Counters>,
    reported: &BTreeMap<String, u64>,
    corpus: &BTreeMap<String, u64>,
) -> u64 {
    let mut missing = 0;
    for (test, &expected) in corpus {
        let seen = reported.get(test).copied().unwrap_or(0);
        if expected <= seen {
            continue;
        }
        let gap = expected - seen;
        let row = rows.entry(group_of(test)).or_default();
        row.subtests += gap;
        row.subtest_unreported += gap;
        missing += gap;
    }
    missing
}

#[must_use]
pub fn build_record(
    merged: &Value,
    product_revision: Option<String>,
    corpus: Option<&BTreeMap<String, u64>>,
) -> RunRecord {
    let results = merged
        .get("results")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let unhealthy = unhealthy_chunks(results);
    let (mut rows, attention) = classify_results_with(results, &unhealthy);
    if let Some(corpus) = corpus {
        let mut reported = BTreeMap::new();
        for result in results {
            if let Some(test) = result.get("test").and_then(Value::as_str)
                && !test.is_empty()
            {
                let count = result
                    .get("subtests")
                    .and_then(Value::as_array)
                    .map_or(0, |subs| u64::try_from(subs.len()).unwrap_or(u64::MAX));
                reported.insert(test.to_owned(), count);
            }
        }
        enroll_subtests(&mut rows, &reported, corpus);
    }
    let mut totals = Counters::default();
    for row in rows.values() {
        totals.add_assign(row);
    }
    let run_info = merged.get("run_info").and_then(Value::as_object);
    let suite = run_info
        .and_then(|info| info.get("suite"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let run_revision = run_info
        .and_then(|info| info.get("revision"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let wpt_revision = if suite.is_some() {
        run_info
            .and_then(|info| info.get("wpt_revision"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    } else {
        run_revision.clone()
    };
    let product_revision =
        product_revision.or_else(|| if suite.is_some() { run_revision } else { None });
    let mut failures = Vec::new();
    let mut infra = Vec::new();
    let mut flaky = Vec::new();
    for entry in attention {
        let failure = Failure {
            test: entry.test,
            subtest: entry.subtest,
            status: entry.status,
            chunk: entry.chunk,
            message: entry.message,
        };
        if is_infra_status(&failure.status) {
            infra.push(failure);
        } else if is_flaky_status(&failure.status) {
            flaky.push(failure);
        } else {
            failures.push(failure);
        }
    }
    let mut measured: Vec<String> = results
        .iter()
        .filter(|result| !is_infra_status(effective_status(result, &unhealthy)))
        .filter_map(|result| result.get("test").and_then(Value::as_str))
        .filter(|test| !test.is_empty())
        .map(str::to_owned)
        .collect();
    measured.sort();
    measured.dedup();
    RunRecord {
        schema: RECORD_SCHEMA,
        product_revision,
        wpt_revision,
        suite,
        time_start: epoch_seconds(merged.get("time_start")),
        time_end: epoch_seconds(merged.get("time_end")),
        totals,
        areas: rows,
        failures: Some(failures),
        infra: Some(infra),
        flaky: Some(flaky),
        measured: Some(measured),
    }
}

fn expected_timelines(history: &[HistoryRun]) -> BTreeMap<(String, String), Vec<String>> {
    let mut keys_by_test: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for run in history {
        for failure in &run.failures {
            keys_by_test
                .entry(failure.test.as_str())
                .or_default()
                .insert(failure.subtest.as_str());
        }
    }
    let mut timelines: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for run in history {
        let failing: BTreeMap<(&str, &str), &str> = run
            .failures
            .iter()
            .map(|failure| {
                (
                    (failure.test.as_str(), failure.subtest.as_str()),
                    failure.status.as_str(),
                )
            })
            .collect();
        let measured: BTreeSet<&str> = run.measured.iter().map(String::as_str).collect();
        for test in measured {
            let file_status = failing.get(&(test, "")).copied();
            let file_unmeasured = file_status
                .is_some_and(|status| is_unmeasured_status(status) || is_flaky_status(status));
            if !file_unmeasured {
                let keys = keys_by_test.get(test).cloned().unwrap_or_default();
                for subtest in keys {
                    if subtest.is_empty() {
                        continue;
                    }
                    let entry = (test.to_owned(), subtest.to_owned());
                    let status = failing
                        .get(&(test, subtest))
                        .map_or_else(|| String::from("PASS"), |status| (*status).to_owned());
                    timelines.entry(entry).or_default().push(status);
                }
            }
            let entry = (test.to_owned(), String::new());
            let status = file_status.map_or_else(|| String::from("PASS"), str::to_owned);
            timelines.entry(entry).or_default().push(status);
        }
    }
    timelines
}

#[must_use]
pub fn expected_statuses(history: &[HistoryRun]) -> BTreeMap<(String, String), BTreeSet<String>> {
    let mut expected: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for (entry, seq) in expected_timelines(history) {
        let statuses = expected.entry(entry).or_default();
        for status in seq {
            if status == "FLAKY" {
                statuses.extend([String::from("PASS"), String::from("FAIL")]);
            } else {
                statuses.insert(status);
            }
        }
    }
    expected
}

fn clean_pass_tests(history: &[HistoryRun]) -> BTreeSet<&str> {
    let mut clean = BTreeSet::new();
    for run in history {
        let failing: BTreeSet<&str> = run
            .failures
            .iter()
            .map(|failure| failure.test.as_str())
            .collect();
        for test in &run.measured {
            if !failing.contains(test.as_str()) {
                clean.insert(test.as_str());
            }
        }
    }
    clean
}

fn collect_fixes(
    history: &[HistoryRun],
    after: &BTreeMap<(&str, &str), &Failure>,
    measured_tests: &BTreeSet<&str>,
) -> Vec<Failure> {
    let latest: BTreeMap<(&str, &str), &Failure> =
        history.last().map_or_else(BTreeMap::default, |run| {
            run.failures
                .iter()
                .map(|failure| ((failure.test.as_str(), failure.subtest.as_str()), failure))
                .collect()
        });
    let mut fixes = Vec::new();
    for (&key, &entry) in &latest {
        if is_flaky_status(&entry.status) || is_infra_status(&entry.status) {
            continue;
        }
        if after.contains_key(&key) || !measured_tests.contains(key.0) {
            continue;
        }
        if key.1.is_empty() && after.keys().any(|(test, _)| *test == key.0) {
            continue;
        }
        if !key.1.is_empty()
            && let Some(file) = after.get(&(key.0, ""))
            && is_unmeasured_status(&file.status)
        {
            continue;
        }
        fixes.push((*entry).clone());
    }
    fixes
}

fn comparable_diff(
    relevant: &[HistoryRun],
    current: &[Failure],
    measured: &[String],
) -> Option<DiffResult> {
    if relevant.is_empty() {
        None
    } else {
        Some(diff_history(relevant, current, measured))
    }
}

#[must_use]
pub fn diff_history(
    history: &[HistoryRun],
    current: &[Failure],
    measured: &[String],
) -> DiffResult {
    let after: BTreeMap<(&str, &str), &Failure> = current
        .iter()
        .map(|entry| ((entry.test.as_str(), entry.subtest.as_str()), entry))
        .collect();
    let timelines = expected_timelines(history);
    let clean_pass_tests = clean_pass_tests(history);
    let measured_tests: BTreeSet<&str> = measured
        .iter()
        .map(String::as_str)
        .chain(after.keys().map(|(test, _)| *test))
        .collect();
    let mut regressions = Vec::new();
    let mut new_timeouts = Vec::new();
    let mut newly_measured = Vec::new();
    let mut flaky = Vec::new();
    for (key, entry) in &after {
        if is_flaky_status(&entry.status) {
            flaky.push((*entry).clone());
            continue;
        }
        if is_infra_status(&entry.status) {
            continue;
        }
        let expected_key = (key.0.to_owned(), key.1.to_owned());
        match timelines.get(&expected_key) {
            None => newly_measured.push((*entry).clone()),
            Some(seq) if seq.last().is_some_and(|last| last == &entry.status) => {}
            Some(seq)
                if seq.last().is_some_and(|last| is_timeout_status(last))
                    && !is_timeout_status(&entry.status)
                    && entry.status != "CRASH"
                    && !seq.iter().any(|status| status == "PASS") =>
            {
                let last_measured = seq.iter().rev().find(|status| !is_timeout_status(status));
                if last_measured.is_none_or(|status| status != &entry.status) {
                    newly_measured.push((*entry).clone());
                }
            }
            Some(seq)
                if seq
                    .iter()
                    .any(|status| is_flaky_status(status) || status == &entry.status) =>
            {
                flaky.push((*entry).clone());
            }
            Some(seq) => {
                if is_timeout_status(&entry.status) {
                    let had_pass = if entry.subtest.is_empty() {
                        clean_pass_tests.contains(entry.test.as_str())
                    } else {
                        seq.iter().any(|status| status == "PASS")
                    };
                    if had_pass {
                        new_timeouts.push((*entry).clone());
                    } else {
                        newly_measured.push((*entry).clone());
                    }
                } else {
                    regressions.push((*entry).clone());
                }
            }
        }
    }
    let fixes = collect_fixes(history, &after, &measured_tests);
    DiffResult {
        regressions,
        new_timeouts,
        newly_measured,
        fixes,
        flaky,
    }
}

fn sort_dedup_failures(failures: &mut Vec<Failure>) {
    failures.sort_by(|left, right| {
        (left.test.as_str(), left.subtest.as_str())
            .cmp(&(right.test.as_str(), right.subtest.as_str()))
    });
    failures.dedup_by(|left, right| left.test == right.test && left.subtest == right.subtest);
}

fn sort_history(history: &mut [HistoryRun]) {
    history.sort_by(|left, right| left.date.cmp(&right.date));
}

fn relevant_history(history: &mut [HistoryRun], record: &RunRecord) -> Vec<HistoryRun> {
    sort_history(history);
    history
        .iter()
        .filter(|run| run.sha != record.product_revision)
        .filter(|run| run.wpt_revision == record.wpt_revision)
        .filter(|run| run.suite == record.suite)
        .cloned()
        .collect()
}

pub fn retry_selection(
    report_path: &Path,
    history_path: &Path,
    sha: Option<&str>,
    wpt_revision: Option<&str>,
) -> Result<RetrySelection, String> {
    let report = load_report(report_path)?;
    let mut record = build_record(&report, sha.map(str::to_owned), None);
    if let Some(revision) = wpt_revision {
        record.wpt_revision = Some(revision.to_owned());
    }
    let revision = record.wpt_revision.clone();
    let empty = |state: RetryHistoryState, history_runs: usize| RetrySelection {
        state,
        wpt_revision: revision.clone(),
        history_runs,
        comparable_runs: 0,
        new_results: Vec::new(),
        files: Vec::new(),
    };
    if !history_path.is_file() {
        return Ok(empty(RetryHistoryState::NoHistory, 0));
    }
    let mut history = read_history(history_path)?;
    if history.is_empty() {
        return Ok(empty(RetryHistoryState::NoHistory, 0));
    }
    let history_runs = history.len();
    let relevant = relevant_history(&mut history, &record);
    if relevant.is_empty() {
        return Ok(empty(RetryHistoryState::RevisionMismatch, history_runs));
    }
    let failures = record.failures.take().unwrap_or_default();
    let measured = record.measured.take().unwrap_or_default();
    let diff = diff_history(&relevant, &failures, &measured);
    let mut priority_files = BTreeSet::new();
    for entry in diff.regressions.iter().chain(diff.new_timeouts.iter()) {
        priority_files.insert(entry.test.clone());
    }
    let mut extra_files = BTreeSet::new();
    for entry in &diff.newly_measured {
        if !priority_files.contains(&entry.test) {
            extra_files.insert(entry.test.clone());
        }
    }
    let mut files: Vec<String> = priority_files.into_iter().collect();
    files.extend(extra_files);
    let mut new_results = diff.regressions;
    new_results.extend(diff.new_timeouts);
    new_results.extend(diff.newly_measured);
    sort_dedup_failures(&mut new_results);
    Ok(RetrySelection {
        state: RetryHistoryState::Ok,
        wpt_revision: revision,
        history_runs,
        comparable_runs: relevant.len(),
        new_results,
        files,
    })
}

#[must_use]
pub fn history_run(record: &RunRecord, date: String) -> HistoryRun {
    let mut failures = record.failures.clone().unwrap_or_default();
    failures.extend(record.flaky.clone().unwrap_or_default());
    sort_dedup_failures(&mut failures);
    HistoryRun {
        sha: record.product_revision.clone(),
        wpt_revision: record.wpt_revision.clone(),
        suite: record.suite.clone(),
        date,
        measured: record.measured.clone().unwrap_or_default(),
        failures,
    }
}

pub fn read_history(path: &Path) -> Result<Vec<HistoryRun>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    let reader = BufReader::new(GzDecoder::new(file));
    let mut out = Vec::new();
    for (index, line) in reader.lines().enumerate() {
        let line = line.map_err(|error| format!("{}: {error}", path.display()))?;
        if line.trim().is_empty() {
            continue;
        }
        let entry = serde_json::from_str::<HistoryRun>(&line)
            .map_err(|error| format!("{} line {}: {error}", path.display(), index + 1))?;
        out.push(entry);
    }
    Ok(out)
}

pub fn write_history(path: &Path, history: &[HistoryRun]) -> io::Result<()> {
    let temporary = path.with_extension("jsonl.gz.tmp");
    {
        let file = File::create(&temporary)?;
        let mut encoder = GzEncoder::new(BufWriter::new(file), Compression::default());
        for entry in history {
            serde_json::to_writer(&mut encoder, entry)?;
            encoder.write_all(b"\n")?;
        }
        encoder.finish()?.flush()?;
    }
    std::fs::rename(&temporary, path)
}

pub fn write_failures(path: &Path, failures: &[Failure]) -> io::Result<()> {
    let file = File::create(path)?;
    let mut encoder = GzEncoder::new(BufWriter::new(file), Compression::default());
    for entry in failures {
        serde_json::to_writer(&mut encoder, entry)?;
        encoder.write_all(b"\n")?;
    }
    encoder.finish()?.flush()
}

#[must_use]
pub fn format_utc_timestamp(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let rem = seconds % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = u64::try_from(z.rem_euclid(146_097)).unwrap_or(0);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[must_use]
pub fn record_date(record: &RunRecord) -> String {
    let seconds = record
        .time_end
        .filter(|value| *value > 0.0)
        .and_then(|value| Duration::try_from_secs_f64(value).ok())
        .map_or_else(
            || {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |duration| duration.as_secs())
            },
            |elapsed| elapsed.as_secs(),
        );
    format_utc_timestamp(seconds)
}

#[must_use]
pub fn index_entry(record: &RunRecord) -> IndexEntry {
    IndexEntry {
        sha: record.product_revision.clone(),
        date: record_date(record),
        wpt_revision: record.wpt_revision.clone(),
        suite: record.suite.clone(),
        totals: record.totals.clone(),
    }
}

fn write_index(path: &Path, record: &RunRecord) -> Result<String, String> {
    let mut index: Vec<IndexEntry> = if path.is_file() {
        if let Some(items) = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
        {
            items
        } else {
            eprintln!("publish: ignoring unreadable {}", path.display());
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let entry = index_entry(record);
    let date = entry.date.clone();
    index.retain(|item| item.sha != entry.sha);
    index.insert(0, entry);
    let json = serde_json::to_string(&index).map_err(|error| error.to_string())?;
    std::fs::write(path, json)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(date)
}

pub fn publish(
    record_path: &Path,
    data_dir: &Path,
    sha: Option<&str>,
    suite: Option<&str>,
) -> Result<PublishSummary, String> {
    let text = std::fs::read_to_string(record_path)
        .map_err(|error| format!("cannot read {}: {error}", record_path.display()))?;
    let mut record: RunRecord = serde_json::from_str(&text)
        .map_err(|error| format!("{} is not valid JSON ({error})", record_path.display()))?;
    if let Some(sha) = sha
        && !sha.is_empty()
    {
        record.product_revision = Some(sha.to_owned());
    }
    let suite_arg = suite.filter(|value| !value.is_empty());
    if let Some(suite) = suite_arg {
        record.suite = Some(suite.to_owned());
    }
    let Some(product_revision) = record
        .product_revision
        .clone()
        .filter(|value| !value.is_empty())
    else {
        return Err(String::from(
            "the record has no product revision; pass --sha",
        ));
    };

    let routed_dir;
    let data_dir: &Path = match suite_arg {
        Some(name) => {
            let already_suite = data_dir
                .file_name()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value == name);
            let already_under_suites = data_dir
                .parent()
                .and_then(|parent| parent.file_name())
                .and_then(|value| value.to_str())
                .is_some_and(|value| value == "suites");
            if already_suite || already_under_suites {
                data_dir
            } else {
                routed_dir = data_dir.join("suites").join(name);
                &routed_dir
            }
        }
        None => data_dir,
    };

    std::fs::create_dir_all(data_dir)
        .map_err(|error| format!("cannot create {}: {error}", data_dir.display()))?;
    let latest_path = data_dir.join("latest.json");
    let failures_path = data_dir.join(FAILURES_FILE);
    let history_path = data_dir.join(HISTORY_FILE);

    let current_failures = record.failures.clone().unwrap_or_default();
    let measured = record.measured.clone().unwrap_or_default();
    let mut history = read_history(&history_path)?;
    let relevant = relevant_history(&mut history, &record);
    let diff_parts = comparable_diff(&relevant, &current_failures, &measured);
    let comparable = diff_parts.is_some();
    let previous_sha = relevant.last().and_then(|run| run.sha.clone());
    let diff_parts = diff_parts.unwrap_or_default();
    let mut flaky = record.flaky.clone().unwrap_or_default();
    flaky.extend(diff_parts.flaky);
    sort_dedup_failures(&mut flaky);
    let diff = Regression {
        sha: record.product_revision.clone(),
        previous_sha,
        wpt_revision: record.wpt_revision.clone(),
        suite: record.suite.clone(),
        comparable,
        regressions: diff_parts.regressions,
        new_timeouts: diff_parts.new_timeouts,
        newly_measured: diff_parts.newly_measured,
        fixes: diff_parts.fixes,
        infra: record.infra.take().unwrap_or_default(),
        flaky,
    };

    let date = record_date(&record);
    history.retain(|run| run.sha != record.product_revision);
    history.push(history_run(&record, date));
    sort_history(&mut history);
    if history.len() > HISTORY_RUNS {
        history.drain(0..history.len() - HISTORY_RUNS);
    }
    write_history(&history_path, &history)
        .map_err(|error| format!("cannot write {}: {error}", history_path.display()))?;

    record.measured = None;
    record.failures = None;
    record.flaky = None;
    let latest_json = serde_json::to_string(&record).map_err(|error| error.to_string())?;
    std::fs::write(&latest_path, latest_json)
        .map_err(|error| format!("cannot write {}: {error}", latest_path.display()))?;
    write_failures(&failures_path, &current_failures)
        .map_err(|error| format!("cannot write {}: {error}", failures_path.display()))?;
    let diff_path = data_dir.join("regressions.json");
    let diff_json = serde_json::to_string(&diff).map_err(|error| error.to_string())?;
    std::fs::write(&diff_path, diff_json)
        .map_err(|error| format!("cannot write {}: {error}", diff_path.display()))?;

    let index_path = data_dir.join("index.json");
    let date = write_index(&index_path, &record)?;

    Ok(PublishSummary {
        sha: product_revision,
        date,
        diff,
    })
}

#[must_use]
pub fn format_regression_summary(diff: &Regression) -> String {
    if !diff.comparable {
        return String::from(
            "### WPT regressions\n\nNot comparable: the first publish, or the WPT pin changed.\n",
        );
    }
    let previous = diff
        .previous_sha
        .as_deref()
        .map_or("", |sha| &sha[..sha.len().min(8)]);
    let files: Vec<&Failure> = diff
        .regressions
        .iter()
        .filter(|entry| entry.subtest.is_empty())
        .collect();
    let tests: Vec<&Failure> = diff
        .regressions
        .iter()
        .filter(|entry| !entry.subtest.is_empty())
        .collect();

    let mut out = format!("### WPT regressions vs `{previous}`\n");
    if diff.regressions.is_empty() {
        out.push_str("No new failures.\n");
    }
    for entry in files.iter().take(SUMMARY_FILES) {
        let _ = writeln!(out, "- `{}` ({})", entry.test, entry.status);
    }
    if files.len() > SUMMARY_FILES {
        let _ = writeln!(out, "- ... and {} more files", files.len() - SUMMARY_FILES);
    }
    if !tests.is_empty() {
        let _ = writeln!(out, "\n{} new subtest failures, e.g.", tests.len());
        for entry in tests.iter().take(SUMMARY_SUBTESTS) {
            let _ = writeln!(
                out,
                "- `{}` :: `{}` ({})",
                entry.test, entry.subtest, entry.status
            );
        }
        if tests.len() > SUMMARY_SUBTESTS {
            let _ = writeln!(
                out,
                "- ... and {} more subtests",
                tests.len() - SUMMARY_SUBTESTS
            );
        }
    }
    if !diff.infra.is_empty() {
        let _ = writeln!(
            out,
            "\n{} INFRA results (not test failures).",
            diff.infra.len()
        );
    }
    if !diff.flaky.is_empty() {
        let _ = writeln!(
            out,
            "{} flaky results (seen in the history set).",
            diff.flaky.len()
        );
    }
    let _ = writeln!(
        out,
        "\nNew timeouts: {}; newly measured: {}; fixes: {}.",
        diff.new_timeouts.len(),
        diff.newly_measured.len(),
        diff.fixes.len()
    );
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct GateReport {
    pub suite: String,
    pub data_dir: PathBuf,
    pub comparable: bool,
    pub bootstrap: bool,
    pub regressions: Vec<Failure>,
    pub flakes: Vec<Failure>,
    pub infras: Vec<Failure>,
    pub history_runs: usize,
}

impl GateReport {
    #[must_use]
    pub fn failed(
        &self,
        fail_on_regression: bool,
        fail_on_flake: bool,
        fail_on_infra: bool,
    ) -> bool {
        (fail_on_regression && !self.regressions.is_empty())
            || (fail_on_flake && !self.flakes.is_empty())
            || (fail_on_infra && !self.infras.is_empty())
    }
}

#[must_use]
pub fn resolve_gate_dir(data_dir: &Path, suite: &str) -> PathBuf {
    if suite == "wpt" {
        return data_dir.to_path_buf();
    }
    let nested = data_dir.join("suites").join(suite);
    if nested.is_dir() || data_dir.join("suites").is_dir() {
        nested
    } else {
        data_dir.to_path_buf()
    }
}

fn read_regressions(path: &Path) -> Result<Option<Regression>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|error| format!("{} is not valid JSON ({error})", path.display()))
}

fn read_latest(path: &Path) -> Result<Option<RunRecord>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|error| format!("{} is not valid JSON ({error})", path.display()))
}

fn synthetic_failure(test: String, status: &str, message: String) -> Failure {
    Failure {
        test,
        subtest: String::new(),
        status: status.to_owned(),
        chunk: String::new(),
        message,
    }
}

fn gate_history(history: &mut Vec<HistoryRun>, suite: &str) {
    sort_history(history);
    if history.iter().any(|run| run.suite.is_some()) {
        history.retain(|run| match run.suite.as_deref() {
            Some(run_suite) => run_suite == suite,
            None => suite == "wpt",
        });
    }
    if let Some(last) = history.last() {
        let revision = last.wpt_revision.clone();
        history.retain(|run| run.wpt_revision == revision);
    }
}

pub fn check_gate(data_dir: &Path, suite: &str) -> Result<GateReport, String> {
    let resolved = resolve_gate_dir(data_dir, suite);
    let regressions = read_regressions(&resolved.join("regressions.json"))?;
    let latest = read_latest(&resolved.join("latest.json"))?;
    let mut history = read_history(&resolved.join(HISTORY_FILE))?;
    gate_history(&mut history, suite);
    let history_runs = history.len();
    let comparable = regressions
        .as_ref()
        .map_or(history_runs > 1, |diff| diff.comparable);

    let mut regression_offenders: Vec<Failure> = Vec::new();
    let mut flakes: Vec<Failure> = regressions.as_ref().map_or_else(Vec::new, |diff| {
        diff.flaky
            .iter()
            .filter(|failure| is_flaky_status(&failure.status))
            .cloned()
            .collect()
    });
    let mut infras: Vec<Failure> = regressions
        .as_ref()
        .map_or_else(Vec::new, |diff| diff.infra.clone());
    if comparable {
        match &regressions {
            Some(diff) => {
                regression_offenders.extend(diff.regressions.iter().cloned());
                regression_offenders.extend(diff.new_timeouts.iter().cloned());
            }
            None if history_runs > 1 => {
                let prior = &history[..history_runs - 1];
                let last = &history[history_runs - 1];
                let diff = diff_history(prior, &last.failures, &last.measured);
                regression_offenders.extend(diff.regressions);
                regression_offenders.extend(diff.new_timeouts);
                flakes.extend(
                    diff.flaky
                        .into_iter()
                        .filter(|failure| is_flaky_status(&failure.status)),
                );
            }
            None => {}
        }
    }

    if let Some(last) = history.last() {
        for failure in &last.failures {
            if is_flaky_status(&failure.status) {
                flakes.push(failure.clone());
            } else if is_infra_status(&failure.status) {
                infras.push(failure.clone());
            }
        }
    }
    if flakes.is_empty()
        && let Some(record) = &latest
        && record.totals.flaky > 0
    {
        flakes.push(synthetic_failure(
            String::from("(latest totals)"),
            "FLAKY",
            format!(
                "{} flaky results in latest.json totals",
                record.totals.flaky
            ),
        ));
    }
    if infras.is_empty()
        && let Some(record) = &latest
        && record.totals.infra > 0
    {
        infras.push(synthetic_failure(
            String::from("(latest totals)"),
            "INFRA",
            format!(
                "{} infra results in latest.json totals",
                record.totals.infra
            ),
        ));
    }

    sort_dedup_failures(&mut regression_offenders);
    sort_dedup_failures(&mut flakes);
    sort_dedup_failures(&mut infras);
    Ok(GateReport {
        suite: suite.to_owned(),
        data_dir: resolved,
        comparable,
        bootstrap: !comparable,
        regressions: regression_offenders,
        flakes,
        infras,
        history_runs,
    })
}

fn format_gate_failure(label: &str, suite: &str, failure: &Failure) -> String {
    let subtest = if failure.subtest.is_empty() {
        String::new()
    } else {
        format!(" :: {}", failure.subtest)
    };
    let chunk = if failure.chunk.is_empty() || failure.chunk == suite || failure.chunk == "merged" {
        String::new()
    } else {
        format!(" [{}]", failure.chunk)
    };
    let message = failure.message.lines().next().unwrap_or("").trim();
    let detail = if message.is_empty() {
        String::new()
    } else {
        format!(" {message}")
    };
    format!(
        "{label} {}{subtest} ({}){chunk}{detail}",
        failure.test, failure.status
    )
}

#[must_use]
pub fn format_gate_report(
    report: &GateReport,
    fail_on_regression: bool,
    fail_on_flake: bool,
    fail_on_infra: bool,
) -> String {
    let mut out = format!(
        "check-gate: suite={} data={} comparable={} history_runs={}\n",
        report.suite,
        report.data_dir.display(),
        report.comparable,
        report.history_runs
    );
    if report.bootstrap {
        out.push_str(
            "check-gate: bootstrap (no comparable prior history); regressions are not counted\n",
        );
    }
    if fail_on_regression {
        let _ = writeln!(out, "regressions ({}):", report.regressions.len());
        for failure in &report.regressions {
            out.push_str(&format_gate_failure("REGRESSION", &report.suite, failure));
            out.push('\n');
        }
    }
    if fail_on_flake {
        let _ = writeln!(out, "flakes ({}):", report.flakes.len());
        for failure in &report.flakes {
            out.push_str(&format_gate_failure("FLAKE", &report.suite, failure));
            out.push('\n');
        }
    }
    if fail_on_infra {
        let _ = writeln!(out, "infra ({}):", report.infras.len());
        for failure in &report.infras {
            out.push_str(&format_gate_failure("INFRA", &report.suite, failure));
            out.push('\n');
        }
    }
    let verdict = if report.failed(fail_on_regression, fail_on_flake, fail_on_infra) {
        "FAIL"
    } else {
        "PASS"
    };
    let _ = writeln!(
        out,
        "check-gate: {verdict} suite={} regressions={} flakes={} infra={}",
        report.suite,
        report.regressions.len(),
        report.flakes.len(),
        report.infras.len()
    );
    out
}

#[must_use]
pub fn emit_typescript() -> String {
    format!(
        r"/**
 * Generated by `cargo run -p wpt-report -- emit-ts`. Do not edit by hand.
 * Single owner: `tools/wpt-report/src/record.rs`.
 */

export const RECORD_SCHEMA = {RECORD_SCHEMA} as const

export type Counters = {{
  tests: number
  pass: number
  expected_fail: number
  unexpected: number
  timeout: number
  crash: number
  error: number
  skip: number
  infra: number
  flaky: number
  subtests: number
  subfail: number
  subtest_unreported: number
  time_ms: number
  [key: `subtest_${{string}}`]: number
}}

export type Failure = {{
  test: string
  subtest: string
  status: string
  chunk: string
  message: string
}}

export type RunRecord = {{
  schema: typeof RECORD_SCHEMA
  product_revision: string | null
  wpt_revision: string | null
  suite?: string
  time_start: number | null
  time_end: number | null
  totals: Counters
  areas: Record<string, Counters>
  failures?: Array<Failure>
  infra?: Array<Failure>
  flaky?: Array<Failure>
  measured?: Array<string>
}}

export type IndexEntry = {{
  sha: string | null
  date: string
  wpt_revision: string | null
  suite?: string
  totals: Counters
}}

export type Regression = {{
  sha: string | null
  previous_sha: string | null
  wpt_revision: string | null
  suite?: string
  comparable: boolean
  regressions: Array<Failure>
  new_timeouts: Array<Failure>
  newly_measured: Array<Failure>
  fixes: Array<Failure>
  infra: Array<Failure>
  flaky: Array<Failure>
}}

export type Snapshot = {{
  latest: RunRecord | null
  index: Array<IndexEntry>
  regressions: Regression | null
}}
"
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Counters, Failure, GateReport, HistoryRun, Regression, RunRecord, build_record, check_gate,
        diff_history, expected_statuses, format_gate_report, publish, resolve_gate_dir,
    };
    use serde_json::json;
    use std::path::{Path, PathBuf};

    fn scratch(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("wpt-report-record-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("scratch dir");
        path
    }

    fn failure(test: &str, status: &str) -> Failure {
        Failure {
            test: test.to_owned(),
            subtest: String::new(),
            status: status.to_owned(),
            chunk: String::new(),
            message: String::new(),
        }
    }

    fn sub_failure(test: &str, subtest: &str, status: &str) -> Failure {
        Failure {
            test: test.to_owned(),
            subtest: subtest.to_owned(),
            status: status.to_owned(),
            chunk: String::new(),
            message: String::new(),
        }
    }

    fn history_run(sha: &str, date: &str, measured: &[&str], failures: Vec<Failure>) -> HistoryRun {
        HistoryRun {
            sha: Some(sha.to_owned()),
            wpt_revision: Some("rev".to_owned()),
            suite: None,
            date: date.to_owned(),
            measured: measured.iter().map(|test| (*test).to_owned()).collect(),
            failures,
        }
    }

    fn write_regressions(dir: &Path, diff: &Regression) {
        std::fs::write(
            dir.join("regressions.json"),
            serde_json::to_string(diff).expect("regressions json"),
        )
        .expect("regressions written");
    }

    fn diff(comparable: bool) -> Regression {
        Regression {
            sha: Some("bbb".into()),
            previous_sha: Some("aaa".into()),
            wpt_revision: None,
            suite: Some("cdp".into()),
            comparable,
            regressions: Vec::new(),
            new_timeouts: Vec::new(),
            newly_measured: Vec::new(),
            fixes: Vec::new(),
            infra: Vec::new(),
            flaky: Vec::new(),
        }
    }

    fn record(sha: &str, failures: Vec<Failure>) -> RunRecord {
        let measured: Vec<String> = failures.iter().map(|entry| entry.test.clone()).collect();
        RunRecord {
            schema: super::RECORD_SCHEMA,
            product_revision: Some(sha.to_owned()),
            wpt_revision: None,
            suite: Some("cdp".to_owned()),
            time_start: None,
            time_end: Some(1_800_000_000.0),
            totals: Counters::default(),
            areas: std::collections::BTreeMap::new(),
            failures: Some(failures),
            infra: Some(Vec::new()),
            flaky: Some(Vec::new()),
            measured: Some(measured),
        }
    }

    #[test]
    fn a_suite_record_carries_suite_not_a_wpt_revision() {
        let merged = json!({
            "run_info": {"product": "tinybrowser", "revision": "sha123", "suite": "cargo-test"},
            "results": [
                {"test": "a::one", "status": "PASS", "expected": "PASS", "subtests": []},
                {"test": "a::two", "status": "FAIL", "expected": "PASS", "message": "boom", "subtests": []},
                {"test": "a::three", "status": "FLAKY", "expected": "PASS", "subtests": []},
                {"test": "a::four", "status": "INFRA", "expected": "PASS", "subtests": []}
            ]
        });
        let record = build_record(&merged, None, None);
        assert_eq!(record.suite.as_deref(), Some("cargo-test"));
        assert_eq!(record.wpt_revision, None);
        assert_eq!(record.product_revision.as_deref(), Some("sha123"));
        assert_eq!(record.totals.tests, 4);
        assert_eq!(record.totals.pass, 1);
        assert_eq!(record.totals.flaky, 1);
        assert_eq!(record.totals.infra, 1);
        let failures = record.failures.expect("failures");
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].test, "a::two");
        assert_eq!(record.flaky.expect("flaky")[0].test, "a::three");
        assert_eq!(record.infra.expect("infra")[0].test, "a::four");
    }

    #[test]
    fn a_clean_comparable_gate_passes() {
        let dir = scratch("gate-clean");
        write_regressions(&dir, &diff(true));
        let report = check_gate(&dir, "cdp").expect("gate");
        assert!(report.comparable);
        assert!(!report.bootstrap);
        assert!(!report.failed(true, true, true));
        let text = format_gate_report(&report, true, true, true);
        assert!(text.contains("check-gate: PASS"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_comparable_regression_fails_only_the_regression_gate() {
        let dir = scratch("gate-regression");
        let mut value = diff(true);
        value.regressions = vec![failure("plain/a.js", "FAIL")];
        value.new_timeouts = vec![failure("plain/b.js", "TIMEOUT")];
        write_regressions(&dir, &value);
        let report = check_gate(&dir, "cdp").expect("gate");
        assert_eq!(report.regressions.len(), 2);
        assert!(report.failed(true, false, false));
        assert!(!report.failed(false, true, true));
        let text = format_gate_report(&report, true, false, false);
        assert!(text.contains("REGRESSION plain/a.js (FAIL)"), "{text}");
        assert!(text.contains("check-gate: FAIL"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flake_and_infra_lists_fail_their_own_gates() {
        let dir = scratch("gate-flake-infra");
        let mut value = diff(true);
        value.flaky = vec![failure("plain/flaky.js", "FLAKY")];
        value.infra = vec![failure("plain/infra.js", "INFRA")];
        write_regressions(&dir, &value);
        let report = check_gate(&dir, "cdp").expect("gate");
        assert!(report.failed(false, true, false));
        assert!(report.failed(false, false, true));
        assert!(!report.failed(true, false, false));
        let text = format_gate_report(&report, false, true, true);
        assert!(text.contains("FLAKE plain/flaky.js (FLAKY)"), "{text}");
        assert!(text.contains("INFRA plain/infra.js (INFRA)"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_selection_prioritizes_regressions_and_timeouts_over_newly_measured() {
        let dir = scratch("retry-selection-priority");
        let history_path = dir.join("history.jsonl.gz");
        let prior = HistoryRun {
            sha: Some(String::from("aaa")),
            wpt_revision: Some(String::from("rev1")),
            suite: None,
            date: String::from("2026-12-01T00:00:00Z"),
            measured: vec![
                String::from("/z-regression.html"),
                String::from("/y-timeout.html"),
            ],
            failures: Vec::new(),
        };
        super::write_history(&history_path, &[prior]).expect("history written");
        let report_path = dir.join("report.json");
        let report = serde_json::json!({
            "run_info": {"revision": "rev1"},
            "results": [
                {"test": "/a-newly-measured.html", "status": "FAIL", "expected": "PASS", "subtests": []},
                {"test": "/y-timeout.html", "status": "TIMEOUT", "expected": "PASS", "subtests": []},
                {"test": "/z-regression.html", "status": "FAIL", "expected": "PASS", "subtests": []}
            ]
        });
        std::fs::write(&report_path, report.to_string()).expect("report written");
        let selection =
            super::retry_selection(&report_path, &history_path, Some("bbb"), Some("rev1"))
                .expect("retry selection");
        assert_eq!(
            selection.files,
            vec![
                String::from("/y-timeout.html"),
                String::from("/z-regression.html"),
                String::from("/a-newly-measured.html"),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gate_report_includes_chunk_and_first_line_message() {
        let dir = scratch("gate-chunk-detail");
        let mut value = diff(true);
        value.flaky = vec![Failure {
            test: String::from("/fetch/http-cache/status.any.html"),
            subtest: String::new(),
            status: String::from("FLAKY"),
            chunk: String::from("harness-6"),
            message: String::from("FAIL -> PASS: 200 OK (FAIL)\nsecond line"),
        }];
        write_regressions(&dir, &value);
        let report = check_gate(&dir, "wpt").expect("gate");
        let text = format_gate_report(&report, false, true, false);
        assert!(
            text.contains(
                "FLAKE /fetch/http-cache/status.any.html (FLAKY) [harness-6] FAIL -> PASS: 200 OK (FAIL)"
            ),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bootstrap_gate_ignores_regressions_but_not_flakes_or_infra() {
        let dir = scratch("gate-bootstrap");
        let run = record(
            "aaa",
            vec![failure("plain/a.js", "FAIL"), failure("plain/b.js", "FAIL")],
        );
        let mut run = run;
        run.flaky = Some(vec![failure("plain/flaky.js", "FLAKY")]);
        run.infra = Some(vec![failure("plain/infra.js", "INFRA")]);
        run.measured = Some(vec![
            "plain/a.js".to_owned(),
            "plain/b.js".to_owned(),
            "plain/flaky.js".to_owned(),
            "plain/infra.js".to_owned(),
        ]);
        let record_path = dir.join("record.json");
        std::fs::write(
            &record_path,
            serde_json::to_string(&run).expect("record json"),
        )
        .expect("record written");
        let data = dir.join("data");
        publish(&record_path, &data, None, None).expect("published");
        let report: GateReport = check_gate(&data, "cdp").expect("gate");
        assert!(report.bootstrap);
        assert!(!report.comparable);
        assert_eq!(report.regressions, Vec::<Failure>::new());
        assert!(!report.failed(true, false, false));
        assert!(report.failed(false, true, false));
        assert!(report.failed(false, false, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_history_flip_is_flaky_not_a_regression_at_the_gate() {
        let dir = scratch("gate-history-flip");
        let data = dir.join("suites").join("cdp");
        for (sha, failures, offset) in [
            ("aaa", vec![failure("plain/a.js", "FAIL")], 0.0),
            ("bbb", Vec::new(), 100.0),
            ("ccc", vec![failure("plain/a.js", "FAIL")], 200.0),
        ] {
            let mut run = record(sha, failures);
            run.measured = Some(vec!["plain/a.js".to_owned()]);
            run.time_end = Some(1_800_000_000.0 + offset);
            let record_path = dir.join(format!("{sha}.json"));
            std::fs::write(
                &record_path,
                serde_json::to_string(&run).expect("record json"),
            )
            .expect("record written");
            publish(&record_path, &data, None, None).expect("published");
        }
        assert_eq!(resolve_gate_dir(&dir, "cdp"), data);
        let root_report = check_gate(&dir, "cdp").expect("gate via root");
        assert_eq!(root_report.data_dir, data);
        let report = check_gate(&data, "cdp").expect("gate");
        assert!(report.comparable);
        assert!(report.regressions.is_empty(), "{report:?}");
        assert!(report.flakes.is_empty(), "{report:?}");
        assert!(!report.failed(false, true, false));
        assert!(!report.failed(true, false, false));
        let diff = super::read_regressions(&data.join("regressions.json"))
            .expect("regressions")
            .expect("present");
        assert_eq!(diff.flaky.len(), 1);
        assert_eq!(diff.flaky[0].test, "plain/a.js");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_steady_failure_after_a_past_transition_is_not_flaky() {
        let dir = scratch("gate-monotonic");
        let data = dir.join("suites").join("cdp");
        for (sha, failures, offset) in [
            ("aaa", Vec::new(), 0.0),
            ("bbb", vec![failure("plain/a.js", "FAIL")], 100.0),
            ("ccc", vec![failure("plain/a.js", "FAIL")], 200.0),
        ] {
            let mut run = record(sha, failures);
            run.measured = Some(vec!["plain/a.js".to_owned()]);
            run.time_end = Some(1_800_000_000.0 + offset);
            let record_path = dir.join(format!("{sha}.json"));
            std::fs::write(
                &record_path,
                serde_json::to_string(&run).expect("record json"),
            )
            .expect("record written");
            publish(&record_path, &data, None, None).expect("published");
        }
        let report = check_gate(&data, "cdp").expect("gate");
        assert!(report.comparable);
        assert!(report.regressions.is_empty(), "{report:?}");
        assert!(report.flakes.is_empty(), "{report:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unmeasured_file_timeout_does_not_mark_subtests_flaky() {
        let sub_fail = Failure {
            test: String::from("/a.html"),
            subtest: String::from("sub"),
            status: String::from("FAIL"),
            chunk: String::new(),
            message: String::new(),
        };
        let file_timeout = Failure {
            test: String::from("/a.html"),
            subtest: String::new(),
            status: String::from("TIMEOUT"),
            chunk: String::new(),
            message: String::new(),
        };
        let measured = vec![String::from("/a.html")];
        let history = vec![
            HistoryRun {
                sha: Some("one".into()),
                wpt_revision: Some("rev".into()),
                suite: None,
                date: String::from("2026-12-01T00:00:00Z"),
                measured: measured.clone(),
                failures: vec![sub_fail.clone()],
            },
            HistoryRun {
                sha: Some("two".into()),
                wpt_revision: Some("rev".into()),
                suite: None,
                date: String::from("2026-12-02T00:00:00Z"),
                measured: measured.clone(),
                failures: vec![file_timeout],
            },
        ];
        let diff = diff_history(&history, &[sub_fail], &measured);
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert!(diff.flaky.is_empty(), "{diff:?}");
    }

    #[test]
    fn an_explicit_suite_routes_a_results_root_to_its_suite_dir() {
        let dir = scratch("gate-publish-routing");
        let run = record("aaa", Vec::new());
        let record_path = dir.join("record.json");
        std::fs::write(
            &record_path,
            serde_json::to_string(&run).expect("record json"),
        )
        .expect("record written");
        let root = dir.join("results");
        publish(&record_path, &root, None, Some("cdp")).expect("published");
        assert!(
            root.join("suites")
                .join("cdp")
                .join("latest.json")
                .is_file()
        );
        assert!(!root.join("latest.json").is_file());
        publish(
            &record_path,
            &root.join("suites").join("cdp"),
            None,
            Some("cdp"),
        )
        .expect("published again");
        assert!(
            root.join("suites")
                .join("cdp")
                .join("latest.json")
                .is_file()
        );
        assert!(!root.join("suites").join("suites").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_dir_is_a_bootstrap_with_no_offenders() {
        let dir = scratch("gate-empty");
        let report = check_gate(&dir, "extension").expect("gate");
        assert!(report.bootstrap);
        assert!(!report.failed(true, true, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_steady_subtest_failure_is_not_flaky_or_a_regression() {
        let history = vec![
            history_run("one", "2026-12-01T00:00:00Z", &["/a.html"], Vec::new()),
            history_run(
                "two",
                "2026-12-02T00:00:00Z",
                &["/a.html"],
                vec![sub_failure("/a.html", "sub", "FAIL")],
            ),
            history_run(
                "three",
                "2026-12-03T00:00:00Z",
                &["/a.html"],
                vec![sub_failure("/a.html", "sub", "FAIL")],
            ),
        ];
        let diff = diff_history(
            &history,
            &[sub_failure("/a.html", "sub", "FAIL")],
            &["/a.html".to_owned()],
        );
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert!(diff.flaky.is_empty(), "{diff:?}");
        assert!(diff.new_timeouts.is_empty(), "{diff:?}");
        assert!(diff.newly_measured.is_empty(), "{diff:?}");
    }

    #[test]
    fn a_repeated_flip_is_flaky_not_a_regression() {
        let history = vec![
            history_run(
                "one",
                "2026-12-01T00:00:00Z",
                &["/a.html"],
                vec![sub_failure("/a.html", "sub", "FAIL")],
            ),
            history_run("two", "2026-12-02T00:00:00Z", &["/a.html"], Vec::new()),
        ];
        let diff = diff_history(
            &history,
            &[sub_failure("/a.html", "sub", "FAIL")],
            &["/a.html".to_owned()],
        );
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert_eq!(diff.flaky.len(), 1);
        assert_eq!(diff.flaky[0].subtest, "sub");
    }

    #[test]
    fn a_first_file_failure_after_steady_passes_is_a_regression() {
        let history = vec![
            history_run("one", "2026-12-01T00:00:00Z", &["/a.html"], Vec::new()),
            history_run("two", "2026-12-02T00:00:00Z", &["/a.html"], Vec::new()),
        ];
        let diff = diff_history(
            &history,
            &[failure("/a.html", "FAIL")],
            &["/a.html".to_owned()],
        );
        assert_eq!(diff.regressions.len(), 1, "{diff:?}");
        assert!(diff.flaky.is_empty(), "{diff:?}");
        let diff = diff_history(
            &history,
            &[failure("/a.html", "TIMEOUT")],
            &["/a.html".to_owned()],
        );
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert_eq!(diff.new_timeouts.len(), 1, "{diff:?}");
        let diff = diff_history(
            &history,
            &[sub_failure("/a.html", "sub", "FAIL")],
            &["/a.html".to_owned()],
        );
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert_eq!(diff.newly_measured.len(), 1, "{diff:?}");
    }

    #[test]
    fn a_timeout_without_prior_pass_is_newly_measured() {
        let history = vec![history_run(
            "one",
            "2026-12-01T00:00:00Z",
            &["/a.html"],
            vec![failure("/a.html", "FAIL")],
        )];
        let diff = diff_history(
            &history,
            &[failure("/a.html", "TIMEOUT")],
            &["/a.html".to_owned()],
        );
        assert!(diff.new_timeouts.is_empty(), "{diff:?}");
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert_eq!(diff.newly_measured.len(), 1, "{diff:?}");
        assert_eq!(diff.newly_measured[0].test, "/a.html");
    }

    #[test]
    fn a_file_timeout_after_subtest_failures_is_newly_measured() {
        let history = vec![history_run(
            "one",
            "2026-12-01T00:00:00Z",
            &["/a.html"],
            vec![sub_failure("/a.html", "sub", "FAIL")],
        )];
        let diff = diff_history(
            &history,
            &[failure("/a.html", "TIMEOUT")],
            &["/a.html".to_owned()],
        );
        assert!(diff.new_timeouts.is_empty(), "{diff:?}");
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert_eq!(diff.newly_measured.len(), 1, "{diff:?}");
        assert_eq!(diff.newly_measured[0].test, "/a.html");
    }

    #[test]
    fn a_first_seen_failure_is_newly_measured_not_a_regression() {
        let diff = diff_history(
            &[],
            &[failure("/new.html", "FAIL")],
            &["/new.html".to_owned()],
        );
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert_eq!(diff.newly_measured.len(), 1, "{diff:?}");
        assert!(diff.fixes.is_empty(), "{diff:?}");
    }

    #[test]
    fn current_flaky_and_infra_statuses_are_not_regressions() {
        let history = vec![history_run(
            "one",
            "2026-12-01T00:00:00Z",
            &["/a.html"],
            Vec::new(),
        )];
        let diff = diff_history(
            &history,
            &[failure("/a.html", "FLAKY")],
            &["/a.html".to_owned()],
        );
        assert_eq!(diff.flaky.len(), 1, "{diff:?}");
        assert!(diff.regressions.is_empty(), "{diff:?}");
        let diff = diff_history(
            &history,
            &[failure("/a.html", "INFRA")],
            &["/a.html".to_owned()],
        );
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert!(diff.flaky.is_empty(), "{diff:?}");
        assert!(diff.newly_measured.is_empty(), "{diff:?}");
    }

    #[test]
    fn a_fix_is_not_counted_when_the_file_is_unmeasured_now() {
        let history = vec![history_run(
            "one",
            "2026-12-01T00:00:00Z",
            &["/a.html"],
            vec![sub_failure("/a.html", "sub", "FAIL")],
        )];
        let measured = ["/a.html".to_owned()];
        let diff = diff_history(&history, &[], &measured);
        assert_eq!(diff.fixes.len(), 1, "{diff:?}");
        let diff = diff_history(&history, &[failure("/a.html", "TIMEOUT")], &measured);
        assert!(diff.fixes.is_empty(), "{diff:?}");
    }

    #[test]
    fn a_flaky_latest_result_disappearing_is_not_a_fix() {
        let history = vec![history_run(
            "one",
            "2026-12-01T00:00:00Z",
            &["/a.html"],
            vec![failure("/a.html", "FLAKY")],
        )];
        let diff = diff_history(&history, &[], &["/a.html".to_owned()]);
        assert!(diff.fixes.is_empty(), "{diff:?}");
    }

    #[test]
    fn expected_statuses_expands_flaky_and_skips_unmeasured_subtests() {
        let history = vec![
            history_run(
                "one",
                "2026-12-01T00:00:00Z",
                &["/a.html"],
                vec![sub_failure("/a.html", "sub", "FAIL")],
            ),
            history_run(
                "two",
                "2026-12-02T00:00:00Z",
                &["/a.html"],
                vec![failure("/a.html", "TIMEOUT")],
            ),
            history_run(
                "three",
                "2026-12-03T00:00:00Z",
                &["/a.html"],
                vec![failure("/a.html", "FLAKY")],
            ),
        ];
        let expected = expected_statuses(&history);
        let sub = expected
            .get(&("/a.html".to_owned(), "sub".to_owned()))
            .expect("subtest timeline");
        assert_eq!(sub.len(), 1);
        assert!(sub.contains("FAIL"), "{sub:?}");
        let file = expected
            .get(&("/a.html".to_owned(), String::new()))
            .expect("file timeline");
        assert!(file.contains("PASS"), "{file:?}");
        assert!(file.contains("FAIL"), "{file:?}");
        assert!(file.contains("TIMEOUT"), "{file:?}");
    }

    #[test]
    fn check_gate_recomputes_from_history_when_regressions_file_is_missing() {
        let dir = scratch("gate-history-fallback");
        let data = dir.join("suites").join("cdp");
        for (sha, failures, offset) in [
            ("aaa", vec![failure("plain/a.js", "FAIL")], 0.0),
            ("bbb", Vec::new(), 100.0),
            (
                "ccc",
                vec![
                    failure("plain/a.js", "FAIL"),
                    failure("plain/b.js", "FAIL"),
                    failure("plain/c.js", "FLAKY"),
                ],
                200.0,
            ),
        ] {
            let mut run = record(sha, failures);
            run.measured = Some(vec![
                "plain/a.js".to_owned(),
                "plain/b.js".to_owned(),
                "plain/c.js".to_owned(),
            ]);
            run.time_end = Some(1_800_000_000.0 + offset);
            let record_path = dir.join(format!("{sha}.json"));
            std::fs::write(
                &record_path,
                serde_json::to_string(&run).expect("record json"),
            )
            .expect("record written");
            publish(&record_path, &data, None, None).expect("published");
        }
        std::fs::remove_file(data.join("regressions.json")).expect("regressions removed");
        let report = check_gate(&data, "cdp").expect("gate");
        assert!(report.comparable);
        assert_eq!(report.regressions.len(), 1, "{report:?}");
        assert_eq!(report.regressions[0].test, "plain/b.js");
        assert_eq!(report.flakes.len(), 1, "{report:?}");
        assert_eq!(report.flakes[0].test, "plain/c.js");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_noncomparable_regressions_file_is_bootstrap_not_a_regression() {
        let dir = scratch("gate-noncomparable");
        let mut value = diff(false);
        value.regressions = vec![failure("plain/a.js", "FAIL")];
        write_regressions(&dir, &value);
        let report = check_gate(&dir, "cdp").expect("gate");
        assert!(report.bootstrap);
        assert!(report.regressions.is_empty(), "{report:?}");
        assert!(!report.failed(true, false, false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timeout_to_error_without_prior_pass_is_newly_measured_not_a_regression() {
        let history = vec![
            history_run(
                "one",
                "2026-12-01T00:00:00Z",
                &["/a.html"],
                vec![failure("/a.html", "TIMEOUT")],
            ),
            history_run(
                "two",
                "2026-12-02T00:00:00Z",
                &["/a.html"],
                vec![failure("/a.html", "TIMEOUT")],
            ),
        ];
        let diff = diff_history(
            &history,
            &[failure("/a.html", "ERROR")],
            &["/a.html".to_owned()],
        );
        assert!(diff.regressions.is_empty(), "{diff:?}");
        assert!(diff.flaky.is_empty(), "{diff:?}");
        assert_eq!(diff.newly_measured.len(), 1, "{diff:?}");

        let crash_diff = diff_history(
            &history,
            &[failure("/a.html", "CRASH")],
            &["/a.html".to_owned()],
        );
        assert_eq!(crash_diff.regressions.len(), 1, "{crash_diff:?}");

        let recovered_history = vec![
            history_run(
                "one",
                "2026-12-01T00:00:00Z",
                &["/a.html"],
                vec![failure("/a.html", "ERROR")],
            ),
            history_run(
                "two",
                "2026-12-02T00:00:00Z",
                &["/a.html"],
                vec![failure("/a.html", "TIMEOUT")],
            ),
        ];
        let recovered = diff_history(
            &recovered_history,
            &[failure("/a.html", "ERROR")],
            &["/a.html".to_owned()],
        );
        assert!(recovered.regressions.is_empty(), "{recovered:?}");
        assert!(recovered.flaky.is_empty(), "{recovered:?}");
        assert!(recovered.newly_measured.is_empty(), "{recovered:?}");
    }
}
