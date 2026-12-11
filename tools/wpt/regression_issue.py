"""Classify infrastructure failures and maintain the two WPT issues.

The runner writes one issue body from the published regression diff: verified
regressions, a grouped infrastructure section, and a hidden data line. The
flaky issue is one table with a data line; rows unseen for 7 days are pruned.
The module also owns the exact infrastructure-cause table and the retry-status
fold, so the runner and the issue renderer cannot disagree.
"""

from __future__ import annotations

import argparse
import json
from dataclasses import dataclass
from datetime import date as Date
from datetime import timedelta
from enum import Enum
from pathlib import Path

MESSAGE_CHARS = 160
LISTED_REGRESSIONS = 50
GROUP_EXAMPLES = 3
FLAKY_RETENTION_DAYS = 7
PASSING = ("PASS", "OK")
ISSUE_DATA_PREFIX = "<!-- wpt-regression-data "
ISSUE_DATA_SUFFIX = " -->"
FLAKY_DATA_PREFIX = "<!-- wpt-flaky-data "
FLAKY_DATA_SUFFIX = " -->"

INFRA_CAUSES = (
    ("the harness process died while this file ran", "harness process died"),
)
INFRA_RENDERER_PREFIX = "renderer unavailable: "
INFRA_REASON = "renderer unavailable"
NAVIGATION_FAILURE = ("navigation failed: Failed", "navigation failed")
INFRA_STATUSES = ("INFRA",)
RETRY_ATTEMPTS = 3
RETRY_CAP = 100


class Verdict(Enum):
    REGRESSION = "regression"
    FLAKY = "flaky"


@dataclass(frozen=True)
class Context:
    chunk: str
    file_status: str
    message: str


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


def is_expected(entry: dict) -> bool:
    status = entry.get("status")
    if status in (entry.get("known_intermittent") or []):
        return True
    expected = entry.get("expected")
    if expected is None:
        return True
    return status == expected


def unexpected_subs(subtests: list) -> list[dict]:
    return [s for s in subtests if s.get("status") != "SKIP" and not is_expected(s)]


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
        if sub_status in ("SKIP", "PASS"):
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


def read_issue_data(body: str) -> dict[str, IssueRecord]:
    for line in body.splitlines():
        if not line.startswith(ISSUE_DATA_PREFIX):
            continue
        if not line.endswith(ISSUE_DATA_SUFFIX):
            continue
        raw = json.loads(line[len(ISSUE_DATA_PREFIX) : -len(ISSUE_DATA_SUFFIX)])
        records: dict[str, IssueRecord] = {}
        for test, record in (raw.get("entries") or {}).items():
            records[test] = IssueRecord(
                status=record.get("status", ""),
                chunk=record.get("chunk", ""),
                message=record.get("message", ""),
                subtests=tuple(record.get("subtests") or ()),
            )
        return records
    return {}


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


def render_issue(
    records: dict[str, IssueRecord],
    infra: list[dict],
    diff: dict,
    repo_url: str,
    run_url: str,
) -> str:
    sha = diff["sha"]
    previous = diff.get("previous_sha")
    lines = ["## WPT regressions on `main`", "", f"- Commit: `{sha}`"]
    if previous:
        lines.append(f"- Previous scored commit: `{previous}`")
        lines.append(f"- Commit range: {repo_url}/compare/{previous}...{sha}")
    lines.append(f"- Run: {run_url}")
    lines.append(
        f"- Open: {len(records)} verified regressions; "
        f"{health_limit(infra)} infrastructure results."
    )
    lines.append("")
    lines.append(f"### Regressions verified by retry ({len(records)})")
    if not records:
        lines.append("")
        lines.append("None.")
    for test in sorted(records)[:LISTED_REGRESSIONS]:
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
        lines.append(f"- `{test}`: {' · '.join(parts)}")
    if len(records) > LISTED_REGRESSIONS:
        lines.append(
            f"- and {len(records) - LISTED_REGRESSIONS} more; the data line keeps every file."
        )
    lines.append("")
    lines.append(f"### Harness health ({health_limit(infra)} infrastructure results)")
    if not infra:
        lines.append("")
        lines.append("No infrastructure failures at this commit.")
    else:
        lines.append("")
        lines.append("| Results | CI chunk | Cause | Example files |")
        lines.append("| ---: | --- | --- | --- |")
        for finding in infra:
            examples = ", ".join(
                f"`{test}`" for test in finding["tests"][:GROUP_EXAMPLES]
            )
            message = finding["message"].replace("|", "\\|").replace("`", "'")
            lines.append(
                f"| {len(finding['tests'])} | {finding['chunk'] or 'unknown'} | "
                f"`{message}` | {examples} |"
            )
    lines.append("")
    lines.append(
        "CI edits this body in place after every scored `main` run and closes the issue "
        "when no verified regression and no infrastructure failure remains."
    )
    data = {
        "entries": {
            test: issue_record_dict(record) for test, record in sorted(records.items())
        }
    }
    lines.append("")
    lines.append(
        ISSUE_DATA_PREFIX + json.dumps(data, separators=(",", ":")) + ISSUE_DATA_SUFFIX
    )
    return "\n".join(lines) + "\n"


def issue_state(records: dict[str, IssueRecord], infra: list[dict]) -> str:
    return "open" if records or infra else "close"


@dataclass(frozen=True)
class FlakyRecord:
    seen: int
    first_sha: str
    last_sha: str
    last_date: str
    message: str


def flaky_record_from_dict(record: dict) -> FlakyRecord:
    return FlakyRecord(
        seen=int(record["seen"]),
        first_sha=record["first_sha"],
        last_sha=record["last_sha"],
        last_date=record["last_date"],
        message=record.get("message", ""),
    )


def flaky_record_dict(record: FlakyRecord) -> dict:
    return {
        "seen": record.seen,
        "first_sha": record.first_sha,
        "last_sha": record.last_sha,
        "last_date": record.last_date,
        "message": record.message,
    }


def read_flaky_data(body: str) -> dict[str, FlakyRecord]:
    for line in body.splitlines():
        if not line.startswith(FLAKY_DATA_PREFIX):
            continue
        if not line.endswith(FLAKY_DATA_SUFFIX):
            continue
        raw = json.loads(line[len(FLAKY_DATA_PREFIX) : -len(FLAKY_DATA_SUFFIX)])
        return {test: flaky_record_from_dict(record) for test, record in raw.items()}
    return {}


def prune_flaky(
    records: dict[str, FlakyRecord], today: str, days: int = FLAKY_RETENTION_DAYS
) -> dict[str, FlakyRecord]:
    cutoff = (Date.fromisoformat(today) - timedelta(days=days)).isoformat()
    return {
        test: record for test, record in records.items() if record.last_date >= cutoff
    }


def update_flaky(
    records: dict[str, FlakyRecord],
    flaky: list[dict],
    sha: str,
    date: str,
) -> dict[str, FlakyRecord]:
    updated = dict(records)
    for failure in flaky:
        test = failure["test"]
        previous = updated.get(test)
        updated[test] = FlakyRecord(
            seen=(previous.seen if previous else 0) + 1,
            first_sha=previous.first_sha if previous else sha,
            last_sha=sha,
            last_date=date,
            message=first_line(failure.get("message", "")),
        )
    return updated


def render_flaky(records: dict[str, FlakyRecord], repo_url: str) -> str:
    ranked = sorted(
        records.items(), key=lambda item: (-item[1].seen, item[1].last_date, item[0])
    )
    lines = [
        "## Flaky WPT tests on `main`",
        "",
        "Each row is a test that produced more than one outcome, either across the retries "
        "inside a run or across the last ten scored runs. Every flake is a timing or race "
        "bug in the engine or in the harness. Fix the most frequent rows first, then delete "
        "the row from the data line at the bottom. A row not seen for 7 days is dropped "
        "automatically.",
        "",
        "| Seen | Test | Last seen | Last failure |",
        "| ---: | --- | --- | --- |",
    ]
    for test, record in ranked:
        message = record.message.replace("|", "\\|").replace("`", "'")
        commit = f"[`{record.last_sha[:8]}`]({repo_url}/commit/{record.last_sha})"
        lines.append(
            f"| {record.seen} | `{test}` | {record.last_date} {commit} | {message} |"
        )
    data = {test: flaky_record_dict(record) for test, record in sorted(records.items())}
    lines.append("")
    lines.append(
        FLAKY_DATA_PREFIX + json.dumps(data, separators=(",", ":")) + FLAKY_DATA_SUFFIX
    )
    return "\n".join(lines) + "\n"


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


def issue_main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="wpt regression-issue")
    parser.add_argument("--diff", required=True, type=Path)
    parser.add_argument("--repo-url", required=True)
    parser.add_argument("--run-url", required=True)
    parser.add_argument("--previous-body", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--state-out", required=True, type=Path)
    parser.add_argument("--flaky-body", required=True, type=Path)
    parser.add_argument("--flaky-out", required=True, type=Path)
    parser.add_argument("--flaky-state-out", required=True, type=Path)
    parser.add_argument("--date", required=True)
    ns = parser.parse_args(argv)
    diff = json.loads(ns.diff.read_text(encoding="utf-8"))
    previous_body = ""
    if ns.previous_body is not None and ns.previous_body.is_file():
        previous_body = ns.previous_body.read_text(encoding="utf-8")
    fixes = {failure["test"] for failure in diff.get("fixes") or []}
    records = merge_issue_records(
        read_issue_data(previous_body), records_from_diff(diff), fixes
    )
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
    body = render_issue(records, infra, diff, ns.repo_url, ns.run_url)
    ns.out.write_text(body, encoding="utf-8")
    ns.state_out.write_text(issue_state(records, infra) + "\n", encoding="utf-8")
    flaky_previous = ""
    if ns.flaky_body.is_file():
        flaky_previous = ns.flaky_body.read_text(encoding="utf-8")
    if flaky_previous or diff.get("flaky"):
        flaky_records = prune_flaky(read_flaky_data(flaky_previous), ns.date)
        flaky_records = update_flaky(
            flaky_records, diff.get("flaky") or [], diff["sha"], ns.date
        )
        ns.flaky_out.write_text(
            render_flaky(flaky_records, ns.repo_url), encoding="utf-8"
        )
        state = "open" if flaky_records else "close"
        ns.flaky_state_out.write_text(state + "\n", encoding="utf-8")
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
    body = render_issue(merged, [], diff, "R", "U")
    assert read_issue_data(body) == merged
    assert "R/compare/old...new" in body
    assert "- `/a.html`: OK · 1 regressed subtests · harness-5 · `assert 'x'`" in body
    assert issue_state(merged, []) == "open"
    assert issue_state({}, []) == "close"
    assert issue_state({}, findings) == "open"
    assert (
        "| 2 | harness-5 | `renderer process budget exhausted` | `/a.html`, `/b.html` |"
        in (render_issue({}, findings, diff, "R", "U"))
    )

    flaky = [
        {"test": "/a.html", "status": "FLAKY", "message": "assert `x`"},
        {"test": "/c.html", "status": "FLAKY", "message": "boom"},
    ]
    first = update_flaky({}, flaky, "sha1", "2026-12-07")
    flaky_body = render_flaky(first, "R")
    assert read_flaky_data(flaky_body) == first
    assert (
        "| 1 | `/a.html` | 2026-12-07 [`sha1`](R/commit/sha1) | assert 'x' |"
        in flaky_body
    )
    second = update_flaky(
        read_flaky_data(flaky_body),
        [{"test": "/a.html", "status": "FLAKY", "message": "assert `x`"}],
        "sha2",
        "2026-12-08",
    )
    assert second["/a.html"] == FlakyRecord(
        2, "sha1", "sha2", "2026-12-08", "assert `x`"
    )
    stale = FlakyRecord(3, "old", "old", "2026-12-01", "old failure")
    fresh = FlakyRecord(1, "new", "new", "2026-12-08", "new failure")
    pruned = prune_flaky({"/stale.html": stale, "/fresh.html": fresh}, "2026-12-11")
    assert set(pruned) == {"/fresh.html"}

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
