"""Classify infrastructure failures and maintain the two WPT issues.

The runner renders both issue bodies from published data. The regression body
reads the open records carried in `regressions-issue.json`; the flaky body
derives every row from the history window, so no issue body is a database. Both
bodies are capped by their rendered size, and the overflow links to the full
list in the results repo. The module also owns the exact infrastructure-cause
table and the retry-status fold, so the runner and the issue renderer cannot
disagree.
"""

from __future__ import annotations

import argparse
import gzip
import json
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

from results import unexpected_subs

MESSAGE_CHARS = 160
GROUP_EXAMPLES = 3
HISTORY_RUNS = 10
BODY_LIMIT = 50_000
PASSING = ("PASS", "OK")
RESULTS_FILE = "regressions.json"
REGRESSION_STATE_FILE = "regressions-issue.json"

INFRA_CAUSES = (
    ("the harness process died while this file ran", "harness process died"),
)
INFRA_RENDERER_PREFIX = "renderer unavailable: "
INFRA_REASON = "renderer unavailable"
NAVIGATION_FAILURE = ("navigation failed: Failed", "navigation failed")
INFRA_STATUSES = ("INFRA",)
RETRY_ATTEMPTS = 3
RETRY_CAP = 100


def first_line(text: str) -> str:
    line = text.strip().splitlines()[0] if text.strip() else ""
    return line if len(line) <= MESSAGE_CHARS else line[: MESSAGE_CHARS - 1] + "…"


def infra_cause(message: str) -> str | None:
    line = first_line(message)
    if not line:
        return None
    if line == "renderer unavailable: renderer process budget exhausted":
        return "renderer process budget exhausted"
    if line.startswith(INFRA_RENDERER_PREFIX):
        return INFRA_REASON
    for prefix, reason in INFRA_CAUSES:
        if line == prefix:
            return reason
    return None


def navigation_cause(message: str) -> str | None:
    line = first_line(message)
    return NAVIGATION_FAILURE[1] if line == NAVIGATION_FAILURE[0] else None


def retry_outcome(statuses: list[str]) -> str:
    if not statuses:
        return "ERROR"
    first = statuses[0]
    if all(status == first for status in statuses):
        return first
    return "FLAKY"


def result_verdict(result: dict) -> str:
    status = result.get("status", "")
    if status in ("INFRA", "FLAKY", "SKIP"):
        return status
    if status == "ERROR" and "http.client.ResponseNotReady" in (
        result.get("message") or ""
    ):
        return "INFRA"
    expected = result.get("expected")
    if status in ("TIMEOUT", "ERROR", "CRASH"):
        return "PASS" if expected == status else status
    if status == "FAIL" and expected != "FAIL":
        return "FAIL"
    if unexpected_subs(result.get("subtests") or []):
        return "FAIL"
    if status in PASSING or any(
        subtest.get("status") in PASSING for subtest in result.get("subtests") or []
    ):
        return "PASS"
    return "SKIP"


def merged_retry_status(attempts: list[dict]) -> str:
    verdicts = [result_verdict(attempt) for attempt in attempts]
    filtered = [status for status in verdicts if status != "INFRA"]
    outcome = retry_outcome(filtered or verdicts)
    if outcome in ("FAIL", "TIMEOUT", "ERROR", "CRASH", "INFRA", "FLAKY"):
        return outcome
    return attempts[-1].get("status", outcome)


def needs_retry(result: dict, include_timeout: bool = True) -> bool:
    status = result.get("status", "ERROR")
    if status in ("SKIP", "INFRA", "FLAKY"):
        return False
    if infra_cause(result.get("message") or "") is not None:
        return False
    if any(
        infra_cause(subtest.get("message") or "") is not None
        for subtest in result.get("subtests") or []
    ):
        return False
    if status in ("TIMEOUT", "EXTERNAL-TIMEOUT"):
        return include_timeout
    if status in ("ERROR", "CRASH"):
        return True
    expected = result.get("expected")
    if expected is not None and status != expected:
        return True
    for subtest in result.get("subtests") or []:
        sub_status = subtest.get("status")
        if sub_status in ("SKIP", "PRECONDITION_FAILED", "PASS"):
            continue
        sub_expected = subtest.get("expected")
        if sub_expected is not None and sub_status != sub_expected:
            return True
    return False


def normalize_status(result: dict, *, browser_unavailable: bool = False) -> str:
    status = result.get("status", "")
    if status in INFRA_STATUSES:
        return "INFRA"
    cause = infra_cause(result.get("message") or "")
    if cause is None and browser_unavailable:
        cause = navigation_cause(result.get("message") or "")
    if cause is not None:
        result["infra_cause"] = cause
        result["status"] = "INFRA"
        return "INFRA"
    for subtest in result.get("subtests") or []:
        cause = infra_cause(subtest.get("message") or "")
        if cause is not None:
            result["infra_cause"] = cause
            result["status"] = "INFRA"
            return "INFRA"
    return status


def browser_unavailable(results: list[dict]) -> bool:
    return any(infra_cause(result.get("message") or "") for result in results)


def normalize_report(path: Path, chunk: str) -> list[dict]:
    data = json.loads(path.read_text(encoding="utf-8"))
    results = data.get("results") or []
    unavailable = browser_unavailable(results)
    for result in results:
        result["chunk"] = chunk
        normalize_status(result, browser_unavailable=unavailable)
    path.write_text(
        json.dumps(data, separators=(",", ":"), sort_keys=True) + "\n",
        encoding="utf-8",
    )
    return results


def health_findings(results: list[dict]) -> list[dict]:
    findings: dict[tuple[str, str], list[str]] = {}
    for result in results:
        if result.get("status") != "INFRA":
            continue
        chunk = result.get("chunk") or ""
        cause = result.get("infra_cause") or infra_cause(result.get("message") or "")
        cause = cause or "infrastructure failure"
        findings.setdefault((chunk, cause), []).append(result.get("test") or "?")
    return [
        {"chunk": chunk, "message": message, "tests": sorted(tests)}
        for (chunk, message), tests in sorted(
            findings.items(), key=lambda item: (-len(item[1]), item[0])
        )
    ]


def health_line(findings: list[dict]) -> str:
    parts = []
    for finding in findings[:5]:
        examples = ", ".join(finding["tests"][:GROUP_EXAMPLES])
        parts.append(f"{finding['message']} ×{len(finding['tests'])} (e.g. {examples})")
    return "; ".join(parts)


def health_limit(findings: list[dict]) -> int:
    return sum(len(finding["tests"]) for finding in findings)


@dataclass(frozen=True)
class IssueRecord:
    status: str
    chunk: str
    message: str
    subtests: tuple[str, ...]


def issue_record_dict(record: IssueRecord) -> dict:
    return {
        "status": record.status,
        "chunk": record.chunk,
        "message": record.message,
        "subtests": list(record.subtests),
    }


def records_from_state(raw: dict) -> dict[str, IssueRecord]:
    records: dict[str, IssueRecord] = {}
    for test, record in (raw.get("entries") or {}).items():
        records[test] = IssueRecord(
            status=record.get("status", ""),
            chunk=record.get("chunk", ""),
            message=record.get("message", ""),
            subtests=tuple(record.get("subtests") or ()),
        )
    return records


def read_state(path: Path) -> dict[str, IssueRecord]:
    if not path.is_file():
        return {}
    return records_from_state(json.loads(path.read_text(encoding="utf-8")))


def write_state(path: Path, records: dict[str, IssueRecord]) -> None:
    data = {
        "entries": {
            test: issue_record_dict(record) for test, record in sorted(records.items())
        }
    }
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_text(
        json.dumps(data, separators=(",", ":"), sort_keys=True) + "\n",
        encoding="utf-8",
    )
    temporary.replace(path)


def records_from_diff(diff: dict) -> dict[str, IssueRecord]:
    grouped: dict[str, list[str]] = {}
    file_status: dict[str, str] = {}
    for failure in diff.get("regressions") or []:
        test = failure["test"]
        if failure.get("subtest"):
            grouped.setdefault(test, []).append(failure["subtest"])
        else:
            file_status[test] = failure.get("status", "")
    records: dict[str, IssueRecord] = {}
    for failure in diff.get("regressions") or []:
        test = failure["test"]
        if test in records:
            continue
        records[test] = IssueRecord(
            status=file_status.get(test, failure.get("status", "")),
            chunk=failure.get("chunk", ""),
            message=first_line(failure.get("message", "")),
            subtests=tuple(sorted(grouped.get(test, ()))),
        )
    return records


def merge_issue_records(
    previous: dict[str, IssueRecord],
    current: dict[str, IssueRecord],
    fixes: set[str],
) -> dict[str, IssueRecord]:
    merged = {
        test: record
        for test, record in previous.items()
        if test not in fixes or test in current
    }
    merged.update(current)
    return merged


@dataclass(frozen=True)
class BodySection:
    title: str
    header: tuple[str, ...]
    rows: tuple[str, ...]
    overflow: str


def render_body(
    header: list[str],
    sections: list[BodySection],
    footer: list[str],
    limit: int = BODY_LIMIT,
) -> str:
    """Render a body whose full length stays under `limit` characters."""
    lines = list(header)
    used = sum(len(line) + 1 for line in lines)
    footer_used = 1 + sum(len(line) + 1 for line in footer)
    later = [0] * (len(sections) + 1)
    for index in range(len(sections) - 1, -1, -1):
        section = sections[index]
        fixed = ["", section.title, *section.header]
        fixed.append(section.overflow.format(remaining=len(section.rows)))
        later[index] = later[index + 1] + sum(len(line) + 1 for line in fixed)
    for index, section in enumerate(sections):
        fixed = ["", section.title, *section.header]
        lines.extend(fixed)
        used += sum(len(line) + 1 for line in fixed)
        overflow = section.overflow.format(remaining=len(section.rows))
        reserve = len(overflow) + 1 + later[index + 1] + footer_used
        shown = 0
        for row in section.rows:
            if used + len(row) + 1 + reserve > limit:
                break
            lines.append(row)
            used += len(row) + 1
            shown += 1
        remaining = len(section.rows) - shown
        if remaining:
            text = section.overflow.format(remaining=remaining)
            lines.append(text)
            used += len(text) + 1
    lines.append("")
    lines.extend(footer)
    body = "\n".join(lines) + "\n"
    if len(body) > limit:
        raise ValueError(
            f"rendered body is {len(body)} characters, over the {limit} budget"
        )
    return body


def render_issue(
    records: dict[str, IssueRecord],
    infra: list[dict],
    diff: dict,
    repo_url: str,
    run_url: str,
    results_url: str,
    extra_sections: tuple[BodySection, ...] = (),
) -> str:
    sha = diff["sha"]
    previous = diff.get("previous_sha")
    header = ["## WPT regressions on `main`", "", f"- Commit: `{sha}`"]
    if previous:
        header.append(f"- Previous scored commit: `{previous}`")
        header.append(f"- Commit range: {repo_url}/compare/{previous}...{sha}")
    header.append(f"- Run: {run_url}")
    header.append(
        f"- Open: {len(records)} verified regressions; "
        f"{health_limit(infra)} infrastructure results."
    )
    sections: list[BodySection] = []
    if records:
        rows = []
        for test in sorted(records):
            record = records[test]
            parts = []
            if record.status:
                parts.append(record.status)
            if record.subtests:
                parts.append(f"{len(record.subtests)} regressed subtests")
            if record.chunk:
                parts.append(record.chunk)
            if record.message:
                parts.append(f"`{record.message.replace('`', chr(39))}`")
            rows.append(f"- `{test}`: {' · '.join(parts)}")
        sections.append(
            BodySection(
                title=f"### Regressions verified by retry ({len(records)})",
                header=(),
                rows=tuple(rows),
                overflow=(
                    "- and {remaining} more regressions; the full open list is in "
                    f"[`{REGRESSION_STATE_FILE}`]({results_url}/blob/main/"
                    f"{REGRESSION_STATE_FILE}) in the results repo and the "
                    f"[`wpt-regressions` artifact]({run_url}) of this run."
                ),
            )
        )
    else:
        header.extend(["", "### Regressions verified by retry (0)", "", "None."])
    if infra:
        rows = []
        for finding in infra:
            examples = ", ".join(
                f"`{test}`" for test in finding["tests"][:GROUP_EXAMPLES]
            )
            message = finding["message"].replace("|", "\\|").replace("`", "'")
            rows.append(
                f"| {len(finding['tests'])} | {finding['chunk'] or 'unknown'} | "
                f"`{message}` | {examples} |"
            )
        sections.append(
            BodySection(
                title=f"### Harness health ({health_limit(infra)} infrastructure results)",
                header=(
                    "| Results | CI chunk | Cause | Example files |",
                    "| ---: | --- | --- | --- |",
                ),
                rows=tuple(rows),
                overflow=(
                    "- and {remaining} more groups; the full list is in "
                    f"[`{RESULTS_FILE}`]({results_url}/blob/main/{RESULTS_FILE}) "
                    "in the results repo and the "
                    f"[`wpt-regressions` artifact]({run_url}) of this run."
                ),
            )
        )
    else:
        header.extend(
            [
                "",
                f"### Harness health ({health_limit(infra)} infrastructure results)",
                "",
                "No infrastructure failures at this commit.",
            ]
        )
    sections.extend(extra_sections)
    if extra_sections:
        header.append(
            f"- Other suites: {sum(len(section.rows) for section in extra_sections)} "
            "tracked regressions."
        )
    footer = [
        "",
        "CI re-renders this body in place after every scored `main` run and closes the issue "
        "when no verified regression and no infrastructure failure remains.",
    ]
    return render_body(header, sections, footer)


def issue_state(records: dict[str, IssueRecord], infra: list[dict]) -> str:
    return "open" if records or infra else "close"


@dataclass(frozen=True)
class HistoryFailure:
    test: str
    subtest: str
    status: str
    message: str


@dataclass(frozen=True)
class HistoryRun:
    sha: str
    wpt_revision: str | None
    date: str
    measured: frozenset[str]
    failures: tuple[HistoryFailure, ...]


@dataclass(frozen=True)
class FlakyRecord:
    seen: int
    results: int
    first_sha: str
    first_date: str
    last_sha: str
    last_date: str
    message: str


def history_run_from_json(raw: dict, tests: set[str]) -> HistoryRun:
    return HistoryRun(
        sha=raw.get("sha") or "",
        wpt_revision=raw.get("wpt_revision"),
        date=raw.get("date") or "",
        measured=frozenset(test for test in raw.get("measured") or [] if test in tests),
        failures=tuple(
            HistoryFailure(
                test=failure.get("test", ""),
                subtest=failure.get("subtest", ""),
                status=failure.get("status", ""),
                message=failure.get("message", ""),
            )
            for failure in raw.get("failures") or []
            if failure.get("test") in tests
        ),
    )


def read_history(path: Path, tests: set[str]) -> list[HistoryRun]:
    """Read the published window, keeping only the tests the issue will render."""
    if not path.is_file():
        return []
    runs: list[HistoryRun] = []
    with gzip.open(path, "rt", encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            raw = json.loads(line)
            runs.append(history_run_from_json(raw, tests))
    runs.sort(key=lambda run: run.date)
    return runs


def prior_runs(history: list[HistoryRun], diff: dict, date: str) -> list[HistoryRun]:
    """The runs the publish diff compared against, oldest first.

    Publish diffs a run against the history before it at the same WPT
    revision. The results repo can have moved on by the time the recheck runs,
    so stop at the current sha instead of taking the newest runs.
    """
    sha = diff.get("sha") or ""
    revision = diff.get("wpt_revision")
    before: list[HistoryRun] = []
    found = False
    for run in history:
        if run.sha == sha:
            found = True
            break
        before.append(run)
    if not found:
        before = [run for run in history if run.date[:10] <= date]
    comparable = [
        run for run in before if revision is None or run.wpt_revision == revision
    ]
    return comparable[-HISTORY_RUNS:]


PASS_OUTCOME = (("", "PASS"),)
FLAKY_OUTCOME = (("", "FLAKY"),)


def file_outcome(run: HistoryRun, test: str) -> tuple[tuple[str, str], ...] | None:
    entries = tuple(
        sorted(
            {
                (failure.subtest, failure.status)
                for failure in run.failures
                if failure.test == test
            }
        )
    )
    if any(status == "FLAKY" for _, status in entries):
        return FLAKY_OUTCOME
    if entries:
        return entries
    if test in run.measured:
        return PASS_OUTCOME
    return None


def last_message(run: HistoryRun, test: str) -> str:
    for failure in run.failures:
        if failure.test == test and failure.message:
            return failure.message
    return ""


def flaky_window(history: list[HistoryRun], diff: dict, date: str) -> list[HistoryRun]:
    """The prior runs plus one run built from the current diff's flaky rows."""
    flaky = [failure for failure in diff.get("flaky") or [] if failure.get("test")]
    current = HistoryRun(
        sha=diff.get("sha") or "",
        wpt_revision=diff.get("wpt_revision"),
        date=date,
        measured=frozenset(failure["test"] for failure in flaky),
        failures=tuple(
            HistoryFailure(
                test=failure["test"],
                subtest=failure.get("subtest", ""),
                status=failure.get("status", ""),
                message=failure.get("message", ""),
            )
            for failure in flaky
        ),
    )
    return prior_runs(history, diff, date) + [current]


def derive_flaky(diff: dict, window: list[HistoryRun]) -> dict[str, FlakyRecord]:
    """Rank one file per test by how many runs in the window saw it change.

    A file's outcome in a run is `FLAKY` when a retry disagreed, `FAIL` when it
    failed, `PASS` when it was measured without failing, and unknown otherwise.
    `seen` counts the measured runs from the first run whose outcome differs
    from the first measured outcome through the latest run, which is the run
    that keeps the row on the issue.
    """
    by_test: dict[str, list[dict]] = {}
    for failure in diff.get("flaky") or []:
        if failure.get("test"):
            by_test.setdefault(failure["test"], []).append(failure)
    records: dict[str, FlakyRecord] = {}
    for test, entries in by_test.items():
        observed = [
            (index, outcome)
            for index in range(len(window))
            if (outcome := file_outcome(window[index], test)) is not None
        ]
        if not observed:
            continue
        first_outcome = observed[0][1]
        if first_outcome == FLAKY_OUTCOME:
            first_change = observed[0][0]
        else:
            first_change = next(
                (index for index, outcome in observed if outcome != first_outcome),
                None,
            )
            if first_change is None:
                flaky_indexes = [
                    index for index, outcome in observed if outcome == FLAKY_OUTCOME
                ]
                first_change = flaky_indexes[0] if flaky_indexes else observed[-1][0]
        last_index = observed[-1][0]
        seen = sum(1 for index, _ in observed if index >= first_change)
        first_run = window[first_change]
        last_run = window[last_index]
        message = ""
        for index in range(last_index, first_change - 1, -1):
            message = last_message(window[index], test)
            if message:
                break
        records[test] = FlakyRecord(
            seen=seen,
            results=len(entries),
            first_sha=first_run.sha,
            first_date=first_run.date[:10],
            last_sha=last_run.sha,
            last_date=last_run.date[:10],
            message=first_line(message),
        )
    return records


def render_flaky(
    records: dict[str, FlakyRecord],
    window: list[HistoryRun],
    diff: dict,
    repo_url: str,
    run_url: str,
    results_url: str,
    extra_sections: tuple[BodySection, ...] = (),
) -> str:
    ranked = sorted(
        records.items(), key=lambda item: (-item[1].seen, -item[1].results, item[0])
    )
    run_count = len(window)
    first_date = window[0].date[:10] if window else ""
    last_date = window[-1].date[:10] if window else ""
    header = [
        "## Flaky WPT tests on `main`",
        "",
        f"- Commit: `{diff['sha']}`",
        f"- Run: {run_url}",
        f"- Window: {run_count} scored run{'' if run_count == 1 else 's'} "
        f"({first_date} → {last_date})",
        f"- Open: {len(records)} flaky files; "
        f"{sum(record.results for record in records.values())} flaky results.",
        "",
        "Each row is a file that produced more than one outcome in the window. Seen is "
        "the number of measured runs since the first change. Fix the most frequent rows "
        "first.",
    ]
    sections: list[BodySection] = []
    if records:
        rows = []
        for test, record in ranked:
            message = record.message.replace("|", "\\|").replace("`", "'")
            commit = (
                f"[`{record.last_sha[:8]}`]({repo_url}/commit/{record.last_sha})"
                if record.last_sha
                else ""
            )
            rows.append(
                f"| {record.seen} | {record.results} | `{test}` | "
                f"{record.last_date} {commit} | {message} |"
            )
        sections.append(
            BodySection(
                title=f"### Flaky files ({len(records)})",
                header=(
                    "| Seen | Results | Test | Last seen | Last failure |",
                    "| ---: | ---: | --- | --- | --- |",
                ),
                rows=tuple(rows),
                overflow=(
                    "- and {remaining} more files; the full list (with every flaky "
                    f"result) is in [`{RESULTS_FILE}`]({results_url}/blob/main/"
                    f"{RESULTS_FILE}) in the results repo and the "
                    f"[`wpt-regressions` artifact]({run_url}) of this run."
                ),
            )
        )
    else:
        header.extend(["", "No flaky test in the window."])
    sections.extend(extra_sections)
    if extra_sections:
        header.append(
            f"- Other suites: {sum(len(section.rows) for section in extra_sections)} "
            "tracked flaky results."
        )
    footer = [
        "",
        "CI re-renders this body from the published history after every scored `main` "
        "run and closes the issue when no flaky file remains in the window.",
    ]
    return render_body(header, sections, footer)


def suite_diffs(suites_dir: Path) -> list[tuple[str, dict]]:
    root = suites_dir
    nested = suites_dir / "suites"
    if suites_dir.name != "suites" and nested.is_dir():
        root = nested
    if not root.is_dir():
        print(
            f"regression-issue: no suites directory at {suites_dir}; skipping suites",
            file=sys.stderr,
            flush=True,
        )
        return []
    suites: list[tuple[str, dict]] = []
    for child in sorted(entry for entry in root.iterdir() if entry.is_dir()):
        path = child / RESULTS_FILE
        if not path.is_file():
            continue
        try:
            diff = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as error:
            print(
                f"regression-issue: skipping unreadable {path}: {error}",
                file=sys.stderr,
                flush=True,
            )
            continue
        if isinstance(diff, dict):
            suites.append((child.name, diff))
    return suites


def suite_failure_rows(failures: list[dict]) -> tuple[str, ...]:
    rows = []
    for failure in failures:
        test = failure.get("test")
        if not test:
            continue
        label = str(test)
        if failure.get("subtest"):
            label = f"{label} :: {failure['subtest']}"
        rows.append(f"- `{label}` ({failure.get('status', '')})")
    return tuple(rows)


def suite_regression_sections(
    suites: list[tuple[str, dict]],
) -> tuple[BodySection, ...]:
    sections: list[BodySection] = []
    for name, diff in suites:
        rows = suite_failure_rows(
            [
                *list(diff.get("regressions") or []),
                *list(diff.get("new_timeouts") or []),
            ]
        )
        if rows:
            sections.append(
                BodySection(
                    title=f"### {name} regressions ({len(rows)})",
                    header=(),
                    rows=rows,
                    overflow=(
                        "- and {remaining} more tracked regressions; the full list is "
                        f"in suites/{name}/regressions.json in the results repo."
                    ),
                )
            )
    return tuple(sections)


def suite_flaky_sections(suites: list[tuple[str, dict]]) -> tuple[BodySection, ...]:
    sections: list[BodySection] = []
    for name, diff in suites:
        rows = suite_failure_rows(list(diff.get("flaky") or []))
        if rows:
            sections.append(
                BodySection(
                    title=f"### {name} flaky ({len(rows)})",
                    header=(),
                    rows=rows,
                    overflow=(
                        "- and {remaining} more tracked flaky results; the full list is "
                        f"in suites/{name}/regressions.json in the results repo."
                    ),
                )
            )
    return tuple(sections)


def report_health_main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="wpt report-health")
    parser.add_argument("--report", required=True, type=Path)
    parser.add_argument("--chunk", required=True)
    parser.add_argument("--max-infra", required=True, type=int)
    parser.add_argument("--summary-out", required=True, type=Path)
    ns = parser.parse_args(argv)
    results = normalize_report(ns.report, ns.chunk)
    findings = health_findings(results)
    total = health_limit(findings)
    lines = [f"### {ns.chunk}: {total} infrastructure results"]
    if findings:
        lines.append("")
        lines.append("| Results | Cause | Example files |")
        lines.append("| ---: | --- | --- |")
        for finding in findings:
            examples = ", ".join(
                f"`{test}`" for test in finding["tests"][:GROUP_EXAMPLES]
            )
            message = finding["message"].replace("|", "\\|")
            lines.append(f"| {len(finding['tests'])} | `{message}` | {examples} |")
    ns.summary_out.write_text("\n".join(lines) + "\n", encoding="utf-8")
    if total > ns.max_infra:
        print(
            f"{ns.chunk}: {total} INFRA results ({health_line(findings)}); "
            "the harness is unhealthy",
            flush=True,
        )
        return 1
    return 0


def state_main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="wpt regression-state")
    parser.add_argument("--diff", required=True, type=Path)
    parser.add_argument("--previous-state", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    ns = parser.parse_args(argv)
    diff = json.loads(ns.diff.read_text(encoding="utf-8"))
    fixes = {failure["test"] for failure in diff.get("fixes") or []}
    if ns.previous_state.is_file():
        previous = read_state(ns.previous_state)
    else:
        print(
            f"regression-state: no carried records at {ns.previous_state}; "
            "starting empty",
            flush=True,
        )
        previous = {}
    records = merge_issue_records(previous, records_from_diff(diff), fixes)
    write_state(ns.out, records)
    print(f"regression-state: {len(records)} open records", flush=True)
    return 0


def issue_main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="wpt regression-issue")
    parser.add_argument("--diff", required=True, type=Path)
    parser.add_argument("--state", required=True, type=Path)
    parser.add_argument("--history", type=Path)
    parser.add_argument("--repo-url", required=True)
    parser.add_argument("--run-url", required=True)
    parser.add_argument("--results-url", required=True)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--state-out", required=True, type=Path)
    parser.add_argument("--flaky-out", required=True, type=Path)
    parser.add_argument("--flaky-state-out", required=True, type=Path)
    parser.add_argument("--date", required=True)
    parser.add_argument("--suites-dir", type=Path)
    ns = parser.parse_args(argv)
    diff = json.loads(ns.diff.read_text(encoding="utf-8"))
    records = read_state(ns.state)
    grouped: dict[tuple[str, str], list[str]] = {}
    for failure in diff.get("infra") or []:
        grouped.setdefault(
            (
                failure.get("chunk", ""),
                first_line(failure.get("message", "")) or "infrastructure failure",
            ),
            [],
        ).append(failure["test"])
    infra = [
        {"chunk": chunk, "message": message, "tests": sorted(tests)}
        for (chunk, message), tests in sorted(
            grouped.items(), key=lambda item: (-len(item[1]), item[0])
        )
    ]
    suites = suite_diffs(ns.suites_dir) if ns.suites_dir is not None else []
    regression_sections = suite_regression_sections(suites)
    flaky_sections = suite_flaky_sections(suites)
    body = render_issue(
        records,
        infra,
        diff,
        ns.repo_url,
        ns.run_url,
        ns.results_url,
        extra_sections=regression_sections,
    )
    ns.out.write_text(body, encoding="utf-8")
    regression_state = "open" if records or infra or regression_sections else "close"
    ns.state_out.write_text(regression_state + "\n", encoding="utf-8")
    flaky_tests = {
        failure["test"] for failure in diff.get("flaky") or [] if failure.get("test")
    }
    history = read_history(ns.history, flaky_tests) if ns.history is not None else []
    window = flaky_window(history, diff, ns.date)
    flaky_records = derive_flaky(diff, window)
    ns.flaky_out.write_text(
        render_flaky(
            flaky_records,
            window,
            diff,
            ns.repo_url,
            ns.run_url,
            ns.results_url,
            extra_sections=flaky_sections,
        ),
        encoding="utf-8",
    )
    flaky_state = "open" if flaky_records or flaky_sections else "close"
    ns.flaky_state_out.write_text(flaky_state + "\n", encoding="utf-8")
    return 0


def selftest() -> None:
    assert infra_cause("renderer unavailable: renderer process budget exhausted") == (
        "renderer process budget exhausted"
    )
    assert (
        infra_cause("renderer unavailable: renderer vanished") == "renderer unavailable"
    )
    assert infra_cause("navigation failed: Failed") is None
    assert navigation_cause("navigation failed: Failed") == "navigation failed"
    assert navigation_cause("renderer unavailable: renderer vanished") is None
    assert infra_cause("the harness process died while this file ran") == (
        "harness process died"
    )
    assert infra_cause("harness budget elapsed") is None
    assert infra_cause("the harness attempt timed out while this file ran") is None
    assert infra_cause("assert_equals: expected 1 got 2") is None
    assert infra_cause("") is None
    assert retry_outcome(["FAIL", "FAIL", "FAIL"]) == "FAIL"
    assert retry_outcome(["FAIL", "PASS"]) == "FLAKY"
    assert retry_outcome(["FAIL", "ERROR"]) == "FLAKY"
    assert retry_outcome(["TIMEOUT", "TIMEOUT"]) == "TIMEOUT"
    assert retry_outcome([]) == "ERROR"
    wpt_failing = {
        "status": "OK",
        "subtests": [{"status": "FAIL", "expected": "PASS"}],
    }
    wpt_expected_fail = {
        "status": "OK",
        "subtests": [{"status": "FAIL", "expected": "FAIL"}],
    }
    assert result_verdict(wpt_failing) == "FAIL"
    assert result_verdict(wpt_expected_fail) == "PASS"
    assert merged_retry_status([wpt_failing, wpt_failing]) == "FAIL"
    assert merged_retry_status([wpt_failing, wpt_expected_fail]) == "FLAKY"
    assert merged_retry_status([{"status": "FAIL"}, {"status": "FAIL"}]) == "FAIL"
    assert merged_retry_status([{"status": "FAIL"}, {"status": "PASS"}]) == "FLAKY"
    assert merged_retry_status([{"status": "INFRA"}, {"status": "INFRA"}]) == "INFRA"
    transport_error = {
        "status": "ERROR",
        "message": "Traceback...\nhttp.client.ResponseNotReady: Idle\n",
    }
    assert (
        merged_retry_status(
            [transport_error, {"status": "TIMEOUT"}, {"status": "TIMEOUT"}]
        )
        == "TIMEOUT"
    )
    assert merged_retry_status([transport_error, transport_error]) == "INFRA"
    assert merged_retry_status([{"status": "PASS"}, {"status": "SKIP"}]) == "FLAKY"
    assert not needs_retry({"status": "FAIL"})
    assert needs_retry({"status": "FAIL", "expected": "PASS"})
    assert not needs_retry({"status": "FAIL", "expected": "FAIL"})
    assert needs_retry({"status": "ERROR"})
    assert needs_retry({"status": "TIMEOUT"})
    assert not needs_retry({"status": "TIMEOUT"}, include_timeout=False)
    assert not needs_retry(
        {"status": "ERROR", "message": "renderer unavailable: renderer vanished"}
    )
    assert not needs_retry(
        {
            "status": "ERROR",
            "subtests": [
                {
                    "status": "FAIL",
                    "message": "the harness process died while this file ran",
                }
            ],
        }
    )
    assert needs_retry({"status": "ERROR", "message": "navigation failed: Failed"})
    assert needs_retry({"status": "TIMEOUT", "message": "harness budget elapsed"})
    assert not needs_retry({"status": "PASS"})
    assert not needs_retry({"status": "INFRA"})
    assert not needs_retry({"status": "FLAKY"})
    assert needs_retry(
        {
            "status": "OK",
            "subtests": [{"name": "x", "status": "FAIL", "expected": "PASS"}],
        }
    )
    assert not needs_retry(
        {
            "status": "OK",
            "subtests": [{"name": "x", "status": "FAIL", "expected": "FAIL"}],
        }
    )

    result = {
        "test": "/a.html",
        "status": "ERROR",
        "message": "renderer unavailable: renderer process budget exhausted",
        "subtests": [],
    }
    assert normalize_status(result) == "INFRA"
    assert result["infra_cause"] == "renderer process budget exhausted"
    navigation = {
        "test": "/nav.html",
        "status": "ERROR",
        "message": "navigation failed: Failed",
        "subtests": [],
    }
    healthy = dict(navigation)
    assert normalize_status(healthy) == "ERROR"
    assert "infra_cause" not in healthy
    unavailable = dict(navigation)
    assert normalize_status(unavailable, browser_unavailable=True) == "INFRA"
    assert unavailable["infra_cause"] == "navigation failed"
    timeout = {
        "test": "/slow.html",
        "status": "TIMEOUT",
        "message": "harness budget elapsed",
        "subtests": [],
    }
    assert normalize_status(timeout, browser_unavailable=True) == "TIMEOUT"
    assert "infra_cause" not in timeout
    assert not browser_unavailable([navigation, timeout])
    assert browser_unavailable([timeout, result])
    findings = health_findings(
        [
            {**result, "chunk": "harness-5"},
            {**result, "test": "/b.html", "chunk": "harness-5"},
            {
                "test": "/c.html",
                "status": "ERROR",
                "message": "assert_equals",
                "chunk": "harness-2",
                "subtests": [],
            },
        ]
    )
    assert findings == [
        {
            "chunk": "harness-5",
            "message": "renderer process budget exhausted",
            "tests": ["/a.html", "/b.html"],
        }
    ]
    assert health_limit(findings) == 2
    assert "renderer process budget exhausted ×2" in health_line(findings)

    diff = {
        "sha": "new",
        "previous_sha": "old",
        "wpt_revision": "rev",
        "regressions": [
            {
                "test": "/a.html",
                "subtest": "x",
                "status": "FAIL",
                "chunk": "harness-5",
                "message": "assert `x`",
            },
            {
                "test": "/a.html",
                "subtest": "",
                "status": "OK",
                "chunk": "harness-5",
                "message": "assert `x`",
            },
            {
                "test": "/b.html",
                "subtest": "",
                "status": "FAIL",
                "chunk": "harness-2",
                "message": "",
            },
        ],
        "fixes": [{"test": "/b.html", "subtest": "", "status": "FAIL"}],
        "infra": [],
        "flaky": [],
    }
    records = records_from_diff(diff)
    assert set(records) == {"/a.html", "/b.html"}
    assert records["/a.html"].subtests == ("x",)
    merged = merge_issue_records(
        {"/old.html": IssueRecord("FAIL", "", "", ()), "/b.html": records["/b.html"]},
        records,
        {"/b.html"},
    )
    assert set(merged) == {"/a.html", "/b.html", "/old.html"}
    body = render_issue(merged, [], diff, "R", "U", "S")
    assert "R/compare/old...new" in body
    assert "- `/a.html`: OK · 1 regressed subtests · harness-5 · `assert 'x'`" in body
    assert "wpt-regression-data" not in body
    assert issue_state(merged, []) == "open"
    assert issue_state({}, []) == "close"
    assert issue_state({}, findings) == "open"
    assert (
        "| 2 | harness-5 | `renderer process budget exhausted` | `/a.html`, `/b.html` |"
        in (render_issue({}, findings, diff, "R", "U", "S"))
    )

    with tempfile.TemporaryDirectory() as directory:
        state_path = Path(directory) / "state.json"
        write_state(state_path, merged)
        assert read_state(state_path) == merged
        diff_path = Path(directory) / "diff.json"
        diff_path.write_text(json.dumps(diff), encoding="utf-8")
        out_path = Path(directory) / "out.json"
        assert (
            state_main(
                [
                    "--diff",
                    str(diff_path),
                    "--previous-state",
                    str(Path(directory) / "missing.json"),
                    "--out",
                    str(out_path),
                ]
            )
            == 0
        )
        assert read_state(out_path) == records_from_diff(diff)

    assert (
        file_outcome(
            HistoryRun(
                "sha1",
                "rev",
                "2026-12-08",
                frozenset({"/a.html"}),
                (),
            ),
            "/a.html",
        )
        == PASS_OUTCOME
    )
    assert (
        file_outcome(
            HistoryRun(
                "sha1",
                "rev",
                "2026-12-08",
                frozenset(),
                (HistoryFailure("/a.html", "", "FLAKY", "boom"),),
            ),
            "/a.html",
        )
        == FLAKY_OUTCOME
    )
    assert file_outcome(
        HistoryRun(
            "sha1",
            "rev",
            "2026-12-08",
            frozenset(),
            (HistoryFailure("/a.html", "", "FAIL", "boom"),),
        ),
        "/a.html",
    ) == (("", "FAIL"),)
    assert (
        file_outcome(
            HistoryRun("sha1", "rev", "2026-12-08", frozenset(), ()), "/a.html"
        )
        is None
    )

    history = [
        HistoryRun("sha1", "rev", "2026-12-08", frozenset({"/a.html", "/b.html"}), ()),
        HistoryRun(
            "sha2",
            "rev",
            "2026-12-09",
            frozenset({"/a.html", "/b.html"}),
            (HistoryFailure("/b.html", "", "FAIL", "old"),),
        ),
        HistoryRun(
            "sha3",
            "other",
            "2026-12-10",
            frozenset({"/a.html", "/b.html"}),
            (),
        ),
    ]
    flaky_diff = {
        "sha": "sha4",
        "wpt_revision": "rev",
        "previous_sha": "sha2",
        "flaky": [
            {"test": "/a.html", "status": "FAIL", "message": "assert a"},
            {"test": "/a.html", "status": "FAIL", "message": "assert b"},
        ],
    }
    window = flaky_window(history, flaky_diff, "2026-12-10")
    assert [run.sha for run in window] == ["sha1", "sha2", "sha4"]
    derived = derive_flaky(flaky_diff, window)
    assert derived["/a.html"] == FlakyRecord(
        seen=1,
        results=2,
        first_sha="sha4",
        first_date="2026-12-10",
        last_sha="sha4",
        last_date="2026-12-10",
        message="assert a",
    )

    flaky_diff["flaky"] = [
        {"test": "/b.html", "status": "FAIL", "message": "assert b"},
    ]
    window = flaky_window(history, flaky_diff, "2026-12-10")
    derived = derive_flaky(flaky_diff, window)
    assert derived["/b.html"] == FlakyRecord(
        seen=2,
        results=1,
        first_sha="sha2",
        first_date="2026-12-09",
        last_sha="sha4",
        last_date="2026-12-10",
        message="assert b",
    )

    history_flaky = [
        HistoryRun(
            "sha1",
            "rev",
            "2026-12-08",
            frozenset(),
            (HistoryFailure("/f.html", "", "FLAKY", "flaked"),),
        ),
        HistoryRun(
            "sha2",
            "rev",
            "2026-12-09",
            frozenset(),
            (HistoryFailure("/f.html", "", "FAIL", "failed"),),
        ),
    ]
    flaky_diff["flaky"] = [
        {"test": "/f.html", "status": "FAIL", "message": "now"},
    ]
    window = flaky_window(history_flaky, flaky_diff, "2026-12-10")
    derived = derive_flaky(flaky_diff, window)
    assert derived["/f.html"] == FlakyRecord(
        seen=3,
        results=1,
        first_sha="sha1",
        first_date="2026-12-08",
        last_sha="sha4",
        last_date="2026-12-10",
        message="now",
    )

    many = {
        f"/dir/test-{index:05d}.html": FlakyRecord(
            seen=(index % 10) + 1,
            results=1,
            first_sha="a" * 40,
            first_date="2026-12-08",
            last_sha="b" * 40,
            last_date="2026-12-12",
            message="x" * MESSAGE_CHARS,
        )
        for index in range(5_000)
    }
    flaky_body = render_flaky(many, window, flaky_diff, "R", "U", "S")
    assert len(flaky_body) <= BODY_LIMIT
    assert "5000 flaky files" in flaky_body
    assert "more files" in flaky_body
    assert "S/blob/main/regressions.json" in flaky_body
    assert "wpt-flaky-data" not in flaky_body

    huge_records = {
        f"/regression-{index:05d}.html": IssueRecord(
            "FAIL", "harness-1", "y" * MESSAGE_CHARS, ()
        )
        for index in range(5_000)
    }
    huge_infra = [
        {
            "chunk": f"harness-{index}",
            "message": "rendered " + "z" * MESSAGE_CHARS,
            "tests": [f"/infra-{index}-{row}.html" for row in range(100)],
        }
        for index in range(100)
    ]
    issue_body = render_issue(huge_records, huge_infra, diff, "R", "U", "S")
    assert len(issue_body) <= BODY_LIMIT
    assert "more regressions" in issue_body
    assert "more groups" in issue_body
    assert "wpt-regression-data" not in issue_body

    cases = json.loads(
        Path(__file__).with_name("verdict-cases.json").read_text(encoding="utf-8")
    )
    for case in cases.get("regression_cases") or []:
        if "infra" in case and case.get("needs_unhealthy"):
            assert infra_cause(case["infra"]) is None, case["why"]
            assert navigation_cause(case["infra"]) == case["cause"], case["why"]
        elif "infra" in case:
            assert infra_cause(case["infra"]) == case["cause"], case["why"]
        if "retries" in case:
            assert retry_outcome(case["retries"]) == case["outcome"], case["why"]

    assert first_line("one\ntwo") == "one"
    assert len(first_line("x" * 500)) == MESSAGE_CHARS

    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        suites_dir = root / "suites"
        for suite, test in (("cdp", "plain/a.js"), ("cargo-test", "foo::bar")):
            suite_dir = suites_dir / suite
            suite_dir.mkdir(parents=True)
            (suite_dir / "regressions.json").write_text(
                json.dumps(
                    {
                        "sha": "new",
                        "comparable": True,
                        "regressions": [
                            {
                                "test": test,
                                "subtest": "",
                                "status": "FAIL",
                                "message": "boom",
                            }
                        ],
                        "new_timeouts": [],
                        "flaky": [
                            {"test": f"{test}::flake", "subtest": "", "status": "FLAKY"}
                        ],
                        "infra": [],
                    }
                ),
                encoding="utf-8",
            )
        suites = suite_diffs(suites_dir)
        assert [name for name, _ in suites] == ["cargo-test", "cdp"]
        regression_sections = suite_regression_sections(suites)
        assert [section.title for section in regression_sections] == [
            "### cargo-test regressions (1)",
            "### cdp regressions (1)",
        ]
        flaky_sections = suite_flaky_sections(suites)
        assert [section.title for section in flaky_sections] == [
            "### cargo-test flaky (1)",
            "### cdp flaky (1)",
        ]
        empty_diff = {
            "sha": "new",
            "previous_sha": "old",
            "wpt_revision": "rev",
            "comparable": True,
            "regressions": [],
            "new_timeouts": [],
            "newly_measured": [],
            "fixes": [],
            "infra": [],
            "flaky": [],
        }
        diff_path = root / "diff.json"
        diff_path.write_text(json.dumps(empty_diff), encoding="utf-8")
        out_path = root / "issue.md"
        state_out = root / "state.txt"
        flaky_out = root / "flaky.md"
        flaky_state_out = root / "flaky-state.txt"
        assert (
            issue_main(
                [
                    "--diff",
                    str(diff_path),
                    "--state",
                    str(root / "missing-state.json"),
                    "--repo-url",
                    "R",
                    "--run-url",
                    "U",
                    "--results-url",
                    "S",
                    "--out",
                    str(out_path),
                    "--state-out",
                    str(state_out),
                    "--flaky-out",
                    str(flaky_out),
                    "--flaky-state-out",
                    str(flaky_state_out),
                    "--date",
                    "2026-12-15",
                    "--suites-dir",
                    str(suites_dir),
                ]
            )
            == 0
        )
        issue_body = out_path.read_text(encoding="utf-8")
        assert "### cdp regressions (1)" in issue_body
        assert "- `plain/a.js` (FAIL)" in issue_body
        assert "### cargo-test regressions (1)" in issue_body
        assert state_out.read_text(encoding="utf-8") == "open\n"
        flaky_body = flaky_out.read_text(encoding="utf-8")
        assert "### cdp flaky (1)" in flaky_body
        assert "- `plain/a.js::flake` (FLAKY)" in flaky_body
        assert flaky_state_out.read_text(encoding="utf-8") == "open\n"
        assert (
            issue_main(
                [
                    "--diff",
                    str(diff_path),
                    "--state",
                    str(root / "missing-state.json"),
                    "--repo-url",
                    "R",
                    "--run-url",
                    "U",
                    "--results-url",
                    "S",
                    "--out",
                    str(out_path),
                    "--state-out",
                    str(state_out),
                    "--flaky-out",
                    str(flaky_out),
                    "--flaky-state-out",
                    str(flaky_state_out),
                    "--date",
                    "2026-12-15",
                ]
            )
            == 0
        )
        assert "### cdp regressions" not in out_path.read_text(encoding="utf-8")
        assert state_out.read_text(encoding="utf-8") == "close\n"
