use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::Value;
use wpt_report::record::{
    Regression, build_record, check_gate, emit_typescript, fold_reports, format_gate_report,
    format_regression_summary, format_results_table, load_report, publish, read_corpus,
    retry_selection,
};

fn usage() -> &'static str {
    "usage: wpt-report <summarize|merge|publish|summary|retry-selection|check-gate|emit-ts> [args...]"
}

fn die(scope: &str, message: &str, code: u8) -> ExitCode {
    eprintln!("wpt-report: {scope}: {message}");
    ExitCode::from(code)
}

fn take_value(args: &[String], index: &mut usize, arg: &str) -> Result<String, String> {
    if let Some((_, value)) = arg.split_once('=') {
        return Ok(value.to_owned());
    }
    let next = *index + 1;
    if let Some(value) = args.get(next)
        && !value.starts_with('-')
    {
        *index = next;
        return Ok(value.clone());
    }
    Err(format!("{arg} needs a value"))
}

fn option_value(
    args: &[String],
    index: &mut usize,
    arg: &str,
    flag: &str,
) -> Result<String, String> {
    match take_value(args, index, arg) {
        Ok(value) if !value.is_empty() => Ok(value),
        _ => Err(format!("{flag} needs a value")),
    }
}

fn optional_value(args: &[String], index: &mut usize, arg: &str) -> Result<Option<String>, String> {
    Ok(Some(take_value(args, index, arg)?).filter(|value| !value.is_empty()))
}

fn parse_options(
    args: &[String],
    mut visit: impl FnMut(&str, &str, &mut usize) -> Result<(), String>,
) -> Result<(), String> {
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let name = arg.split('=').next().unwrap_or(arg);
        visit(arg, name, &mut index)?;
        index += 1;
    }
    Ok(())
}

macro_rules! parse_or_die {
    ($scope:expr, $args:expr, $visit:expr) => {
        if let Err(message) = parse_options($args, $visit) {
            return die($scope, &message, 2);
        }
    };
}

fn cmd_summarize(args: &[String]) -> ExitCode {
    let Some(path) = args.first().map(PathBuf::from) else {
        return die("summarize", "need a report path", 2);
    };
    let data = match load_report(&path) {
        Ok(data) => data,
        Err(error) => return die("summarize", &error, 1),
    };
    let results = data
        .get("results")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let table = match format_results_table(results) {
        Ok(Some(table)) => table,
        Ok(None) => {
            return die(
                "summarize",
                &format!("no results in report {}", path.display()),
                1,
            );
        }
        Err(error) => return die("summarize", &error, 1),
    };
    print!("{table}");
    ExitCode::SUCCESS
}

struct MergeOptions {
    reports: Vec<PathBuf>,
    out: Option<PathBuf>,
    summary_out: Option<PathBuf>,
    product_revision: Option<String>,
    corpus_path: Option<PathBuf>,
    corpus_dir: Option<PathBuf>,
    suite: Option<String>,
    strict: bool,
}

fn parse_merge_args(args: &[String]) -> Result<MergeOptions, String> {
    let mut opts = MergeOptions {
        reports: Vec::new(),
        out: None,
        summary_out: None,
        product_revision: None,
        corpus_path: None,
        corpus_dir: None,
        suite: None,
        strict: false,
    };
    parse_options(args, |arg, name, i| match name {
        "--out" => {
            option_value(args, i, arg, "--out").map(|value| opts.out = Some(PathBuf::from(value)))
        }
        "--summary-out" => option_value(args, i, arg, "--summary-out")
            .map(|value| opts.summary_out = Some(PathBuf::from(value))),
        "--product-revision" => option_value(args, i, arg, "--product-revision")
            .map(|value| opts.product_revision = Some(value)),
        "--corpus" => option_value(args, i, arg, "--corpus")
            .map(|value| opts.corpus_path = Some(PathBuf::from(value))),
        "--corpus-dir" => option_value(args, i, arg, "--corpus-dir")
            .map(|value| opts.corpus_dir = Some(PathBuf::from(value))),
        "--suite" => option_value(args, i, arg, "--suite").map(|value| opts.suite = Some(value)),
        "--strict-skips" => {
            opts.strict = true;
            Ok(())
        }
        _ if arg.starts_with('-') => Err(format!(
            "merge takes report files, not {arg} (chunk flags belong to `run`)"
        )),
        _ => {
            opts.reports.push(PathBuf::from(arg));
            Ok(())
        }
    })?;
    if opts.reports.is_empty() {
        return Err(String::from("merge needs at least one report file"));
    }
    Ok(opts)
}

fn write_json_file(path: &Path, body: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, body).map_err(|error| error.to_string())
}

fn resolve_pinned_corpus(
    merged: &Value,
    corpus_dir: Option<&Path>,
) -> Result<Option<std::collections::BTreeMap<String, u64>>, String> {
    let Some(revision) = merged
        .get("run_info")
        .and_then(|info| info.get("revision"))
        .and_then(Value::as_str)
        .filter(|rev| !rev.is_empty())
    else {
        return Ok(None);
    };
    let dir = corpus_dir.unwrap_or_else(|| Path::new("tools/wpt/corpus"));
    let pinned = dir.join(format!("{revision}.json.gz"));
    if !pinned.is_file() {
        return Err(format!(
            "no pinned corpus for WPT revision {revision} at {};              generate it with: uv run python tools/wpt/cli.py corpus --revision {revision}",
            pinned.display()
        ));
    }
    read_corpus(&pinned).map(Some).map_err(|error| {
        eprintln!("{error}");
        format!(
            "cannot read pinned corpus for WPT revision {revision} at {}",
            pinned.display()
        )
    })
}

fn load_reports(reports: &[PathBuf]) -> (Vec<(PathBuf, Value)>, usize) {
    let mut loaded: Vec<(PathBuf, Value)> = Vec::new();
    let mut skipped: usize = 0;
    for report in reports {
        match load_report(report) {
            Ok(data) => loaded.push((report.clone(), data)),
            Err(problem) => {
                eprintln!("wpt: merge: skipping {problem}");
                skipped += 1;
            }
        }
    }
    (loaded, skipped)
}

fn stamp_suite(merged: &mut Value, suite: Option<&str>) -> bool {
    if let Some(suite) = suite {
        if merged.get("run_info").is_none()
            && let Some(object) = merged.as_object_mut()
        {
            object.insert(
                String::from("run_info"),
                Value::Object(serde_json::Map::new()),
            );
        }
        if let Some(info) = merged.get_mut("run_info")
            && let Some(object) = info.as_object_mut()
        {
            object.insert(String::from("suite"), Value::String(suite.to_owned()));
        }
    }
    merged
        .get("run_info")
        .and_then(|info| info.get("suite"))
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
}

fn write_summary_record(
    summary_path: &Path,
    merged: &Value,
    product_revision: Option<String>,
    corpus: Option<&std::collections::BTreeMap<String, u64>>,
) -> Result<(), String> {
    let record = build_record(merged, product_revision, corpus)?;
    let body = serde_json::to_string(&record)
        .map_err(|_| String::from("failed to serialize run record"))?;
    write_json_file(summary_path, &body)?;
    let failure_count = record.failures.as_ref().map_or(0, Vec::len);
    eprintln!(
        "record -> {} ({} tests, {failure_count} failures)",
        summary_path.display(),
        record.totals.tests
    );
    if record.totals.subtest_unreported > 0 && record.totals.subtests > 0 {
        let passing = record.totals.subtest_pass;
        let subtests = record.totals.subtests;
        let permille = (passing * 1000 + subtests / 2) / subtests;
        let (whole, tenth) = (permille / 10, permille % 10);
        eprintln!(
            "corpus: {} subtests not reported by the run, score {passing}/{subtests} = {whole}.{tenth}%",
            record.totals.subtest_unreported
        );
    }
    Ok(())
}

fn cmd_merge(args: &[String]) -> ExitCode {
    let opts = match parse_merge_args(args) {
        Ok(opts) => opts,
        Err(message) => return die("merge", &message, 2),
    };
    let MergeOptions {
        reports,
        out,
        summary_out,
        product_revision,
        corpus_path,
        corpus_dir,
        suite,
        strict,
    } = opts;

    let mut corpus = if let Some(path) = &corpus_path {
        match read_corpus(path) {
            Ok(map) => Some(map),
            Err(error) => {
                eprintln!("{error}");
                return die("merge", &format!("cannot use corpus {}", path.display()), 2);
            }
        }
    } else {
        None
    };

    let (loaded, skipped) = load_reports(&reports);
    if loaded.is_empty() {
        return die(
            "merge",
            &format!("no usable report among {}", reports.len()),
            2,
        );
    }

    let mut fold = match fold_reports(&loaded) {
        Ok(fold) => fold,
        Err(error) => return die("merge", &error, 2),
    };
    for warning in &fold.warnings {
        eprintln!("wpt: merge: {warning}");
    }
    let has_suite = stamp_suite(&mut fold.merged, suite.as_deref());

    if summary_out.is_some() && corpus.is_none() && !has_suite {
        match resolve_pinned_corpus(&fold.merged, corpus_dir.as_deref()) {
            Ok(found) => corpus = found,
            Err(error) => return die("merge", &error, 2),
        }
    }

    let results = fold
        .merged
        .get("results")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);

    if let Some(out_path) = &out {
        let Ok(body) = serde_json::to_string(&fold.merged) else {
            return die("merge", "failed to serialize merged report", 2);
        };
        if let Err(error) = write_json_file(out_path, &body) {
            return die("merge", &error, 2);
        }
        eprintln!(
            "merged {} reports -> {} ({} results)",
            loaded.len(),
            out_path.display(),
            results.len()
        );
    }

    if let Some(summary_path) = &summary_out
        && let Err(error) = write_summary_record(
            summary_path,
            &fold.merged,
            product_revision,
            corpus.as_ref(),
        )
    {
        return die("merge", &error, 2);
    }

    let code = match format_results_table(results) {
        Ok(Some(table)) => {
            print!("{table}");
            0
        }
        Ok(None) => {
            eprintln!("no results to summarize");
            1
        }
        Err(error) => return die("merge", &error, 2),
    };

    if strict && skipped > 0 {
        eprintln!(
            "wpt: merge: {skipped} of {} chunk reports were unusable",
            reports.len()
        );
        return ExitCode::from(if code == 0 { 2 } else { code });
    }
    ExitCode::from(code)
}

fn cmd_publish(args: &[String]) -> ExitCode {
    let mut record_path: Option<PathBuf> = None;
    let mut data_dir: Option<PathBuf> = None;
    let mut sha: Option<String> = None;
    let mut suite: Option<String> = None;

    parse_or_die!("publish", args, |arg, name, i| match name {
        "--record" => option_value(args, i, arg, "--record")
            .map(|value| record_path = Some(PathBuf::from(value))),
        "--data" =>
            option_value(args, i, arg, "--data").map(|value| data_dir = Some(PathBuf::from(value))),
        "--sha" => {
            sha = take_value(args, i, arg)
                .ok()
                .filter(|value| !value.is_empty());
            Ok(())
        }
        "--suite" => {
            suite = take_value(args, i, arg)
                .ok()
                .filter(|value| !value.is_empty());
            Ok(())
        }
        _ => Err(format!("unexpected argument {arg}")),
    });

    let (Some(record_path), Some(data_dir)) = (record_path, data_dir) else {
        return die("publish", "need --record and --data", 2);
    };

    match publish(&record_path, &data_dir, sha.as_deref(), suite.as_deref()) {
        Ok(summary) => {
            let short = &summary.sha[..summary.sha.len().min(8)];
            eprintln!(
                "publish: {short} at {} ({} regressions, {} fixes, {} new timeouts, {} newly measured)",
                summary.date,
                summary.diff.regressions.len(),
                summary.diff.fixes.len(),
                summary.diff.new_timeouts.len(),
                summary.diff.newly_measured.len()
            );
            ExitCode::SUCCESS
        }
        Err(error) => die("publish", &error, 2),
    }
}

fn cmd_retry_selection(args: &[String]) -> ExitCode {
    let mut report: Option<PathBuf> = None;
    let mut history: Option<PathBuf> = None;
    let mut sha: Option<String> = None;
    let mut wpt_revision: Option<String> = None;
    let mut out: Option<PathBuf> = None;

    parse_or_die!("retry-selection", args, |arg, name, i| match name {
        "--report" =>
            option_value(args, i, arg, "--report").map(|value| report = Some(PathBuf::from(value))),
        "--history" => option_value(args, i, arg, "--history")
            .map(|value| history = Some(PathBuf::from(value))),
        "--sha" => optional_value(args, i, arg).map(|value| sha = value),
        "--wpt-revision" => optional_value(args, i, arg).map(|value| wpt_revision = value),
        "--out" =>
            option_value(args, i, arg, "--out").map(|value| out = Some(PathBuf::from(value))),
        _ => Err(format!("unexpected argument {arg}")),
    });

    let (Some(report), Some(history), Some(out)) = (report, history, out) else {
        return die("retry-selection", "need --report, --history and --out", 2);
    };

    match retry_selection(&report, &history, sha.as_deref(), wpt_revision.as_deref()) {
        Ok(selection) => {
            let body = match serde_json::to_string(&selection) {
                Ok(body) => body,
                Err(error) => return die("retry-selection", &error.to_string(), 2),
            };
            if let Err(error) = write_json_file(&out, &body) {
                return die("retry-selection", &error, 2);
            }
            eprintln!(
                "retry-selection: {:?} ({} new results, {} files, {} of {} history runs)",
                selection.state,
                selection.new_results.len(),
                selection.files.len(),
                selection.comparable_runs,
                selection.history_runs
            );
            ExitCode::SUCCESS
        }
        Err(error) => die("retry-selection", &error, 2),
    }
}

fn cmd_check_gate(args: &[String]) -> ExitCode {
    let mut data_dir: Option<PathBuf> = None;
    let mut suite: Option<String> = None;
    let mut fail_on_regression = false;
    let mut fail_on_flake = false;
    let mut fail_on_infra = false;

    parse_or_die!("check-gate", args, |arg, name, i| match name {
        "--data" =>
            option_value(args, i, arg, "--data").map(|value| data_dir = Some(PathBuf::from(value))),
        "--suite" => option_value(args, i, arg, "--suite").map(|value| suite = Some(value)),
        "--fail-on-regression" => {
            fail_on_regression = true;
            Ok(())
        }
        "--fail-on-flake" => {
            fail_on_flake = true;
            Ok(())
        }
        "--fail-on-infra" => {
            fail_on_infra = true;
            Ok(())
        }
        _ => Err(format!("unexpected argument {arg}")),
    });

    let (Some(data_dir), Some(suite)) = (data_dir, suite) else {
        return die("check-gate", "need --data and --suite", 2);
    };
    match check_gate(&data_dir, &suite) {
        Ok(report) => {
            print!(
                "{}",
                format_gate_report(&report, fail_on_regression, fail_on_flake, fail_on_infra)
            );
            if report.failed(fail_on_regression, fail_on_flake, fail_on_infra) {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(error) => die("check-gate", &error, 2),
    }
}

fn cmd_summary(args: &[String]) -> ExitCode {
    let mut data_dir: Option<PathBuf> = None;
    parse_or_die!("summary", args, |arg, name, i| match name {
        "--data" =>
            option_value(args, i, arg, "--data").map(|value| data_dir = Some(PathBuf::from(value))),
        _ => Err(format!("unexpected argument {arg}")),
    });

    let Some(data_dir) = data_dir else {
        return die("summary", "need --data", 2);
    };
    let path = data_dir.join("regressions.json");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            return die(
                "summary",
                &format!("cannot read {}: {error}", path.display()),
                2,
            );
        }
    };
    let diff: Regression = match serde_json::from_str(&text) {
        Ok(diff) => diff,
        Err(error) => {
            return die(
                "summary",
                &format!("{} is not valid JSON ({error})", path.display()),
                2,
            );
        }
    };
    print!("{}", format_regression_summary(&diff));
    ExitCode::SUCCESS
}

fn cmd_emit_ts(args: &[String]) -> ExitCode {
    let mut out: Option<PathBuf> = None;
    let mut check: Option<PathBuf> = None;
    parse_or_die!("emit-ts", args, |arg, name, i| match name {
        "--out" =>
            option_value(args, i, arg, "--out").map(|value| out = Some(PathBuf::from(value))),
        "--check" =>
            option_value(args, i, arg, "--check").map(|value| check = Some(PathBuf::from(value))),
        _ => Err(format!("unexpected argument {arg}")),
    });

    let generated = emit_typescript();
    if let Some(path) = check {
        return check_ts_file(&path, &generated);
    }
    if let Some(path) = out {
        if let Err(error) = fs::write(&path, generated) {
            return die("emit-ts", &error.to_string(), 1);
        }
        return ExitCode::SUCCESS;
    }
    print!("{generated}");
    ExitCode::SUCCESS
}

fn check_ts_file(path: &Path, expected: &str) -> ExitCode {
    match fs::read_to_string(path) {
        Ok(actual) if actual == expected => ExitCode::SUCCESS,
        Ok(_) => die(
            "emit-ts",
            &format!(
                "{} is out of date; regenerate with: cargo run -p wpt-report -- emit-ts --out {}",
                path.display(),
                path.display()
            ),
            1,
        ),
        Err(error) => die(
            "emit-ts",
            &format!("cannot read {}: {error}", path.display()),
            1,
        ),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprintln!("{}", usage());
        return ExitCode::from(2);
    };
    match command.as_str() {
        "summarize" => cmd_summarize(rest),
        "merge" => cmd_merge(rest),
        "publish" => cmd_publish(rest),
        "summary" => cmd_summary(rest),
        "retry-selection" => cmd_retry_selection(rest),
        "check-gate" => cmd_check_gate(rest),
        "emit-ts" => cmd_emit_ts(rest),
        "-h" | "--help" => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        other => die(
            "cli",
            &format!("unknown subcommand {other}\n{}", usage()),
            2,
        ),
    }
}
