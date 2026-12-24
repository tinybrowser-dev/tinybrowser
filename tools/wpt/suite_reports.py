"""Standardized suite reports: convert every test suite to one wptreport shape."""

from __future__ import annotations

import argparse
import io
import json
import re
import subprocess
import sys
import tempfile
import time
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from typing import Any, NoReturn

from results import die, eprint, wpt_report_binary

ROOT = Path(__file__).resolve().parents[2]

FORMATS = ("cdp", "extension", "playwright", "cargo-test", "js-packages", "tear")

STANDARD_STATUSES = frozenset(
    {"PASS", "FAIL", "TIMEOUT", "ERROR", "CRASH", "SKIP", "FLAKY", "INFRA"}
)

GENERIC_STATUS_MAP = {
    "PASS": "PASS",
    "PASSED": "PASS",
    "OK": "PASS",
    "TRUE": "PASS",
    "FAIL": "FAIL",
    "FAILED": "FAIL",
    "FALSE": "FAIL",
    "TIMEOUT": "TIMEOUT",
    "TIMEDOUT": "TIMEOUT",
    "TIMED_OUT": "TIMEOUT",
    "EXTERNAL-TIMEOUT": "TIMEOUT",
    "ERROR": "ERROR",
    "ERRORED": "ERROR",
    "CRASH": "CRASH",
    "CRASHED": "CRASH",
    "SKIP": "SKIP",
    "SKIPPED": "SKIP",
    "IGNORED": "SKIP",
    "PENDING": "SKIP",
    "NOTRUN": "SKIP",
    "FLAKY": "FLAKY",
    "INFRA": "INFRA",
    "INTERRUPTED": "ERROR",
}

CDP_STATUS_MAP = {
    "PASS": "PASS",
    "MISSING_FIXTURE": "SKIP",
    "HARNESS_UNSUPPORTED": "SKIP",
    "TIMEOUT": "TIMEOUT",
    "CRASH": "CRASH",
    "HARNESS_FAILURE": "ERROR",
    "UNSUPPORTED_METHOD": "FAIL",
    "PROTOCOL_FAILURE": "FAIL",
    "FAIL": "FAIL",
    "SKIP": "SKIP",
    "ERROR": "ERROR",
    "FLAKY": "FLAKY",
    "INFRA": "INFRA",
}

EXTENSION_STATUS_MAP = {
    "PASS": "PASS",
    "MANIFEST_V2": "SKIP",
    "HARNESS_UNSUPPORTED": "SKIP",
    "TIMEOUT": "TIMEOUT",
    "CRASH": "CRASH",
    "HARNESS_FAILURE": "ERROR",
    "FAIL": "FAIL",
    "MISSING_API": "FAIL",
    "SKIP": "SKIP",
    "ERROR": "ERROR",
    "FLAKY": "FLAKY",
    "INFRA": "INFRA",
}

PLAYWRIGHT_STATUS_MAP = {
    **GENERIC_STATUS_MAP,
    "TIMEDOUT": "TIMEOUT",
    "EXPECTED": "PASS",
    "UNEXPECTED": "FAIL",
}

TEAR_STATUS_MAP = {
    **GENERIC_STATUS_MAP,
    "INCONCLUSIVE": "ERROR",
}

CONVERT_SUITE_USAGE = """convert-suite --suite NAME --format FORMAT --input PATH [--input PATH ...] --out FILE [--sha SHA]

Read one suite's native output and write a standard wptreport: run_info
{product: tinybrowser, revision: SHA, suite: NAME} plus results with status
PASS|FAIL|TIMEOUT|ERROR|CRASH|SKIP|FLAKY|INFRA and expected PASS. --input may
repeat or name a directory of shard logs. Formats: cdp, extension, playwright,
cargo-test, js-packages, tear."""

SUITE_RECORD_USAGE = """suite-record --suite NAME --report FILE [--report FILE ...] --out FILE [--sha SHA] [--corpus FILE]

Merge standardized reports (one per shard) into the compact run record that
`publish --record FILE --data DIR` consumes. No WPT corpus is required for a
non-WPT suite; pass --corpus only for a WPT-shaped report."""


class _ArgParser(argparse.ArgumentParser):
    def error(self, message: str) -> NoReturn:
        raise ValueError(message)


def git_head() -> str:
    try:
        out = subprocess.run(
            ["git", "rev-parse", "HEAD"],
            cwd=str(ROOT),
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            check=False,
        )
    except OSError:
        return ""
    return out.stdout.decode(errors="replace").strip()


def normalize_status(raw: Any, mapping: dict[str, str]) -> str:
    if isinstance(raw, bool):
        return "PASS" if raw else "FAIL"
    if raw is None:
        return "ERROR"
    key = str(raw).strip().upper()
    if key in mapping:
        return mapping[key]
    if key in GENERIC_STATUS_MAP:
        return GENERIC_STATUS_MAP[key]
    return "ERROR"


def attempt_statuses(entry: dict[str, Any], mapping: dict[str, str]) -> list[str]:
    attempts: list[str] = []
    for field in ("retries", "attempts", "results"):
        raw = entry.get(field)
        if not isinstance(raw, list):
            continue
        for attempt in raw:
            if isinstance(attempt, dict):
                attempts.append(
                    normalize_status(
                        attempt.get("status", attempt.get("result")), mapping
                    )
                )
            else:
                attempts.append(normalize_status(attempt, mapping))
        if attempts:
            break
    return attempts


def make_result(
    test: str,
    status: str,
    message: str = "",
    expected: str = "PASS",
    retries: list[dict[str, Any]] | None = None,
    duration_ms: float | int | None = None,
    subtests: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    result: dict[str, Any] = {
        "test": test,
        "status": status,
        "expected": expected,
        "message": message,
        "subtests": subtests or [],
    }
    if retries:
        result["retries"] = retries
    if duration_ms is not None:
        result["duration"] = duration_ms
    return result


def merged_retry_result(
    test: str,
    status: str,
    message: str,
    entry: dict[str, Any],
    mapping: dict[str, str],
) -> dict[str, Any]:
    attempts = attempt_statuses(entry, mapping)
    retries: list[dict[str, Any]] | None = None
    if attempts:
        raw_attempts = (
            entry.get("retries") or entry.get("attempts") or entry.get("results")
        )
        if isinstance(raw_attempts, list):
            retries = []
            for attempt in raw_attempts:
                if isinstance(attempt, dict):
                    retries.append(
                        {
                            "status": normalize_status(
                                attempt.get("status", attempt.get("result")), mapping
                            ),
                            "message": message_of(attempt),
                            "subtests": attempt.get("subtests") or [],
                        }
                    )
                else:
                    retries.append(
                        {
                            "status": normalize_status(attempt, mapping),
                            "message": "",
                            "subtests": [],
                        }
                    )
        filtered = [attempt for attempt in attempts if attempt != "INFRA"] or attempts
        if len(set(filtered)) > 1:
            status = "FLAKY"
    return make_result(test, status, message, retries=retries)


def message_of(entry: dict[str, Any]) -> str:
    for field in ("message", "error", "failure", "reason", "detail"):
        value = entry.get(field)
        if isinstance(value, str) and value:
            return value
        if isinstance(value, dict):
            nested = value.get("message")
            if isinstance(nested, str) and nested:
                return nested
        if isinstance(value, list):
            for item in value:
                if isinstance(item, dict) and isinstance(item.get("message"), str):
                    return item["message"]
                if isinstance(item, str) and item:
                    return item
    return ""


def merge_results(results: list[dict[str, Any]]) -> list[dict[str, Any]]:
    grouped: dict[str, list[dict[str, Any]]] = {}
    for result in results:
        test = result.get("test")
        if not isinstance(test, str) or not test:
            continue
        grouped.setdefault(test, []).append(result)
    merged: list[dict[str, Any]] = []
    for test in sorted(grouped):
        group = grouped[test]
        statuses = [
            normalize_status(item.get("status"), PLAYWRIGHT_STATUS_MAP)
            for item in group
        ]
        if len(group) == 1 or len(set(statuses)) == 1:
            first = dict(group[0])
            first["status"] = statuses[0]
            first.setdefault("expected", "PASS")
            first.setdefault("message", "")
            first.setdefault("subtests", [])
            merged.append(first)
            continue
        messages = [
            str(item.get("message") or "") for item in group if item.get("message")
        ]
        retries = [
            {
                "status": status,
                "message": str(item.get("message") or ""),
                "subtests": item.get("subtests") or [],
            }
            for item, status in zip(group, statuses, strict=True)
        ]
        merged.append(
            make_result(
                test,
                "FLAKY",
                "; ".join(messages) or f"shard outcomes differ: {', '.join(statuses)}",
                retries=retries,
            )
        )
    return merged


def make_report(suite: str, sha: str, results: list[dict[str, Any]]) -> dict[str, Any]:
    return {
        "run_info": {"product": "tinybrowser", "revision": sha, "suite": suite},
        "time_end": int(time.time() * 1000),
        "results": results,
    }


def expand_inputs(inputs: list[str], suffixes: tuple[str, ...] | None) -> list[Path]:
    paths: list[Path] = []
    for raw in inputs:
        path = Path(raw)
        if path.is_dir():
            found = sorted(
                candidate
                for candidate in path.rglob("*")
                if candidate.is_file()
                and (suffixes is None or candidate.suffix in suffixes)
            )
            if not found:
                raise ValueError(f"no input files under directory {path}")
            paths.extend(found)
        elif path.is_file():
            paths.append(path)
        else:
            raise ValueError(f"input not found: {path}")
    return paths


def read_json(path: Path) -> Any:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise ValueError(f"cannot read JSON from {path}: {error}") from error


def entry_id(entry: dict[str, Any]) -> str | None:
    for field in ("test", "id", "name", "title"):
        value = entry.get(field)
        if isinstance(value, str) and value:
            return value
    return None


def entries_from_json(data: Any) -> list[dict[str, Any]]:
    if isinstance(data, list):
        return [item for item in data if isinstance(item, dict)]
    if isinstance(data, dict):
        for key in ("results", "tests", "cases", "entries"):
            value = data.get(key)
            if isinstance(value, list):
                return [item for item in value if isinstance(item, dict)]
        mapping: list[dict[str, Any]] = []
        for test, value in data.items():
            if isinstance(value, str):
                mapping.append({"test": test, "status": value})
            elif isinstance(value, dict) and (
                "status" in value or "result" in value or "message" in value
            ):
                mapping.append({"test": test, **value})
        return mapping
    return []


def convert_status_list(
    paths: list[Path], mapping: dict[str, str]
) -> list[dict[str, Any]]:
    results: list[dict[str, Any]] = []
    for path in paths:
        for entry in entries_from_json(read_json(path)):
            test = entry_id(entry)
            if test is None:
                continue
            raw_status = entry.get("status", entry.get("result", entry.get("state")))
            status = normalize_status(raw_status, mapping)
            results.append(
                merged_retry_result(test, status, message_of(entry), entry, mapping)
            )
    return results


def playwright_message(attempt: dict[str, Any]) -> str:
    message = message_of(attempt)
    if message:
        return message.splitlines()[0][:500]
    errors = attempt.get("errors")
    if isinstance(errors, list):
        for error in errors:
            if isinstance(error, dict) and isinstance(error.get("message"), str):
                return error["message"].splitlines()[0][:500]
    return ""


def playwright_walk(
    suite: dict[str, Any], parents: list[str], results: list[dict[str, Any]]
) -> None:
    suite_file = suite.get("file") if isinstance(suite.get("file"), str) else ""
    title = suite.get("title") if isinstance(suite.get("title"), str) else ""
    next_parents = [*parents, title] if title and title != suite_file else parents
    specs = suite.get("specs")
    if isinstance(specs, list):
        for spec in specs:
            if not isinstance(spec, dict):
                continue
            spec_file = spec.get("file") or suite_file or ""
            spec_title = spec.get("title") if isinstance(spec.get("title"), str) else ""
            base = f"{spec_file}::{' › '.join([*next_parents, spec_title])}"
            tests = spec.get("tests")
            if not isinstance(tests, list) or not tests:
                raw = spec.get("status")
                results.append(
                    make_result(base, normalize_status(raw, PLAYWRIGHT_STATUS_MAP))
                )
                continue
            for test_entry in tests:
                if not isinstance(test_entry, dict):
                    continue
                test_id = base
                project = test_entry.get("projectName")
                if isinstance(project, str) and project:
                    test_id = f"{base} [{project}]"
                attempts_raw = test_entry.get("results")
                attempts: list[str] = []
                last: dict[str, Any] = {}
                if isinstance(attempts_raw, list):
                    for attempt in attempts_raw:
                        if isinstance(attempt, dict):
                            last = attempt
                            attempts.append(
                                normalize_status(
                                    attempt.get("status"), PLAYWRIGHT_STATUS_MAP
                                )
                            )
                raw_status = last.get("status", test_entry.get("status"))
                status = normalize_status(raw_status, PLAYWRIGHT_STATUS_MAP)
                duration = last.get("duration")
                result = make_result(
                    test_id,
                    status,
                    playwright_message(last),
                    duration_ms=duration
                    if isinstance(duration, (int, float))
                    else None,
                )
                if (
                    attempts
                    and len({a for a in attempts if a != "INFRA"} or attempts) > 1
                ):
                    result["status"] = "FLAKY"
                    result["retries"] = [
                        {"status": attempt, "message": "", "subtests": []}
                        for attempt in attempts
                    ]
                results.append(result)
    child_suites = suite.get("suites")
    if isinstance(child_suites, list):
        for child in child_suites:
            if isinstance(child, dict):
                playwright_walk(child, next_parents, results)


def convert_playwright(paths: list[Path]) -> list[dict[str, Any]]:
    results: list[dict[str, Any]] = []
    for path in paths:
        data = read_json(path)
        if isinstance(data, dict) and isinstance(data.get("suites"), list):
            for suite in data["suites"]:
                if isinstance(suite, dict):
                    playwright_walk(suite, [], results)
            continue
        entries = entries_from_json(data)
        if not entries:
            raise ValueError(f"no Playwright results in {path}")
        for entry in entries:
            test = entry_id(entry)
            if test is None:
                continue
            raw = entry.get("status", entry.get("result", entry.get("state")))
            status = normalize_status(raw, PLAYWRIGHT_STATUS_MAP)
            duration = entry.get("duration", entry.get("duration_ms"))
            result = merged_retry_result(
                test, status, message_of(entry), entry, PLAYWRIGHT_STATUS_MAP
            )
            if isinstance(duration, (int, float)):
                result["duration"] = duration
            expected = entry.get("expected")
            if isinstance(expected, str) and expected:
                result["expected"] = normalize_status(expected, PLAYWRIGHT_STATUS_MAP)
                if result["expected"] == "OK":
                    result["expected"] = "PASS"
            results.append(result)
    return results


CARGO_RUNNING = re.compile(r"^Running\s+(.+?)\s*(?:\(([^()]+)\))?\s*$")
CARGO_DOC_TESTS = re.compile(r"^Doc-tests\s+\S+")
CARGO_RESULT = re.compile(
    r"^test\s+(.+?)\s+\.\.\.\s+(ok|FAILED|ignored)(?:\s*,.*)?\s*$"
)
CARGO_HANGING = re.compile(r"^test\s+(.+?)\s+has been running for over")
BINARY_HASH = re.compile(r"-[0-9a-f]{16,}$")
ANSI_CODES = re.compile(r"\x1b\[[0-9;]*m")


def cargo_binary_name(line: str) -> str | None:
    doc = CARGO_DOC_TESTS.match(line)
    if doc:
        return "doc-tests"
    match = CARGO_RUNNING.match(line)
    if not match:
        return None
    source, binary_path = match.group(1), match.group(2)
    if not source.startswith(("unittests", "tests/", "benches/")):
        return None
    if binary_path:
        name = Path(binary_path).name
    else:
        name = Path(source.split()[0]).stem if source.split() else "cargo-test"
    name = BINARY_HASH.sub("", name)
    return name or "cargo-test"


def parse_cargo_text(text: str) -> list[dict[str, Any]]:
    text = ANSI_CODES.sub("", text)
    by_id: dict[str, dict[str, Any]] = {}
    current = "cargo-test"
    aborted: set[str] = set()
    panicked: set[str] = set()
    with_results: set[str] = set()
    in_failures = False
    status_words = {"ok": "PASS", "FAILED": "FAIL", "ignored": "SKIP"}
    for raw_line in text.splitlines():
        line = raw_line.strip()
        binary = cargo_binary_name(line)
        if binary is not None:
            current = binary
            in_failures = False
            continue
        if line.startswith("---- ") and "stdout ----" in line:
            in_failures = True
            continue
        if line.startswith("test result:"):
            in_failures = False
            continue
        hanging = CARGO_HANGING.match(line)
        if hanging:
            test = f"{current}::{hanging.group(1)}"
            by_id[test] = make_result(test, "TIMEOUT", line)
            continue
        result = CARGO_RESULT.match(line)
        if result:
            test = f"{current}::{result.group(1)}"
            by_id[test] = make_result(test, status_words[result.group(2)])
            with_results.add(current)
            continue
        if not in_failures:
            if (
                "process didn't exit successfully" in line
                or line.startswith("error: test failed")
                or re.search(r"exit status:.*\bsignal\b", line)
                or "SIGABRT" in line
                or "SIGSEGV" in line
            ):
                aborted.add(current)
            elif "panicked at" in line or ("panicked" in line and "thread" in line):
                panicked.add(current)
    results = list(by_id.values())
    for binary in sorted(aborted):
        test = f"{binary}::process-abort"
        if test not in by_id:
            results.append(make_result(test, "CRASH", f"{binary} process aborted"))
    for binary in sorted(panicked - with_results - aborted):
        test = f"{binary}::panic"
        if test not in by_id:
            results.append(make_result(test, "ERROR", f"{binary} panicked"))
    return results


def convert_cargo_test(paths: list[Path]) -> list[dict[str, Any]]:
    results: list[dict[str, Any]] = []
    for path in paths:
        text = path.read_text(encoding="utf-8", errors="replace")
        stripped = text.strip()
        if stripped.startswith("{") or stripped.startswith("["):
            try:
                data = json.loads(stripped)
            except ValueError:
                data = None
            if data is not None:
                entries = entries_from_json(data)
                if entries:
                    for entry in entries:
                        test = entry_id(entry)
                        if test is None:
                            continue
                        status = normalize_status(
                            entry.get("status", entry.get("result")),
                            {
                                **GENERIC_STATUS_MAP,
                                "ok": "PASS",
                                "FAILED": "FAIL",
                                "ignored": "SKIP",
                            },
                        )
                        results.append(make_result(test, status, message_of(entry)))
                    continue
        results.extend(parse_cargo_text(text))
    return results


def is_js_entry(node: dict[str, Any]) -> bool:
    if entry_id(node) is None:
        return False
    return any(
        key in node for key in ("status", "result", "state", "outcome", "passed", "ok")
    )


def js_entries_from_json(
    data: Any, prefix: str = ""
) -> list[tuple[str, dict[str, Any]]]:
    found: list[tuple[str, dict[str, Any]]] = []
    if isinstance(data, list):
        for item in data:
            found.extend(js_entries_from_json(item, prefix))
        return found
    if not isinstance(data, dict):
        return found
    if is_js_entry(data):
        found.append((prefix, data))
        return found
    packages = data.get("packages")
    if isinstance(packages, list):
        for package in packages:
            if isinstance(package, dict):
                name = package.get("name") or package.get("package") or prefix
                found.extend(
                    js_entries_from_json(package, str(name) if name else prefix)
                )
        return found
    container_prefix = prefix
    for field in ("package", "suite", "name"):
        value = data.get(field)
        if isinstance(value, str) and value and not container_prefix:
            container_prefix = value
            break
    for key in ("results", "tests", "cases", "entries", "suites"):
        value = data.get(key)
        if isinstance(value, list):
            for item in value:
                found.extend(js_entries_from_json(item, container_prefix))
            return found
    for test, value in data.items():
        if isinstance(value, str):
            found.append((prefix, {"test": test, "status": value}))
        elif isinstance(value, dict) and (
            "status" in value or "result" in value or "passed" in value
        ):
            found.append((prefix, {"test": test, **value}))
    return found


TAP_LINE = re.compile(r"^(\s*)(not\s+)?ok\s+(?:\d+\s+-\s+)?(.*)$")
BUN_LINE = re.compile(
    r"^\((pass|fail|skip|todo)\)\s+(.*?)(?:\s+\[\d+(?:\.\d+)?m?s\])?\s*$"
)
SPEC_PASS = re.compile(r"^[✔✓]\s+(.*?)(?:\s+\(\d+(?:\.\d+)?m?s\))?\s*$")
SPEC_FAIL = re.compile(r"^[✖✗×]\s+(.*?)(?:\s+\(\d+(?:\.\d+)?m?s\))?\s*$")


def parse_tap(text: str) -> list[dict[str, Any]]:
    results: list[dict[str, Any]] = []
    stack: list[tuple[int, str]] = []
    for raw_line in text.splitlines():
        line = raw_line.rstrip()
        if line.startswith("Bail out!"):
            results.append(make_result("bail-out", "ERROR", line))
            continue
        match = TAP_LINE.match(line)
        if not match:
            continue
        indent = len(match.group(1))
        rest = match.group(3).strip()
        directive = ""
        name = rest
        if " # " in rest:
            name, directive = rest.split(" # ", 1)
            name = name.strip()
            directive = directive.strip()
        while stack and stack[-1][0] >= indent:
            stack.pop()
        full = " > ".join([*(name_ for _, name_ in stack), name])
        stack.append((indent, name))
        if directive.upper().startswith(("SKIP", "TODO")):
            status = "SKIP"
        elif match.group(2):
            status = "FAIL"
        else:
            status = "PASS"
        results.append(make_result(full, status, directive))
    return results


def parse_js_text(text: str) -> list[dict[str, Any]]:
    text = ANSI_CODES.sub("", text)
    if "TAP version" in text or any(TAP_LINE.match(line) for line in text.splitlines()):
        return parse_tap(text)
    results: list[dict[str, Any]] = []
    for raw_line in text.splitlines():
        line = raw_line.strip()
        bun = BUN_LINE.match(line)
        if bun:
            status = {"pass": "PASS", "fail": "FAIL"}.get(bun.group(1).lower(), "SKIP")
            results.append(make_result(bun.group(2), status))
            continue
        passed = SPEC_PASS.match(line)
        if passed:
            results.append(make_result(passed.group(1), "PASS"))
            continue
        failed = SPEC_FAIL.match(line)
        if failed:
            results.append(make_result(failed.group(1), "FAIL"))
            continue
        if line.startswith("- ") and not line.startswith("--"):
            results.append(make_result(line[2:].strip(), "SKIP"))
    return results


def convert_js_packages(paths: list[Path]) -> list[dict[str, Any]]:
    results: list[dict[str, Any]] = []
    for path in paths:
        text = path.read_text(encoding="utf-8", errors="replace")
        stripped = text.strip()
        parsed: Any = None
        if stripped.startswith("{") or stripped.startswith("["):
            try:
                parsed = json.loads(stripped)
            except ValueError:
                parsed = None
        if parsed is not None:
            for prefix, entry in js_entries_from_json(parsed):
                test = entry_id(entry)
                if test is None:
                    continue
                if not prefix:
                    for field in ("package", "suite"):
                        value = entry.get(field)
                        if isinstance(value, str) and value:
                            prefix = value
                            break
                if prefix and not test.startswith(f"{prefix}::"):
                    test = f"{prefix}::{test}"
                if "passed" in entry or "ok" in entry and "status" not in entry:
                    raw: Any = entry.get("passed", entry.get("ok"))
                    status = "PASS" if raw is True else "FAIL"
                else:
                    raw = entry.get("status", entry.get("result", entry.get("state")))
                    status = normalize_status(raw, GENERIC_STATUS_MAP)
                result = merged_retry_result(
                    test, status, message_of(entry), entry, GENERIC_STATUS_MAP
                )
                duration = entry.get("duration", entry.get("duration_ms"))
                if isinstance(duration, (int, float)):
                    result["duration"] = duration
                results.append(result)
            continue
        results.extend(parse_js_text(text))
    if not results:
        joined = ", ".join(str(path) for path in paths)
        raise ValueError(f"no JS test results found in {joined}")
    return results


def convert_tear(paths: list[Path]) -> list[dict[str, Any]]:
    results: list[dict[str, Any]] = []
    for path in paths:
        data = read_json(path)
        if not isinstance(data, dict):
            raise ValueError(f"{path} must be a JSON object")
        entries = data.get("tests")
        if not isinstance(entries, list):
            raise ValueError(f"{path} has no tests array")
        for entry in entries:
            if not isinstance(entry, dict):
                continue
            report = entry.get("report")
            report_dict = report if isinstance(report, dict) else {}
            test = entry.get("test") or report_dict.get("testId")
            if not isinstance(test, str) or not test:
                continue
            raw_status = entry.get("status", report_dict.get("status"))
            status = normalize_status(raw_status, TEAR_STATUS_MAP)
            message = message_of(entry) or message_of(report_dict)
            replay = report_dict.get("lastReplayToken")
            if status != "PASS" and isinstance(replay, str) and replay:
                message = (
                    f"{message} (replay: {replay})" if message else f"replay: {replay}"
                )
            results.append(make_result(test, status, message))
    if not results:
        joined = ", ".join(str(path) for path in paths)
        raise ValueError(f"no tear test results found in {joined}")
    return results


def convert_suite_results(fmt: str, paths: list[Path]) -> list[dict[str, Any]]:
    if fmt == "cdp":
        return convert_status_list(paths, CDP_STATUS_MAP)
    if fmt == "extension":
        return convert_status_list(paths, EXTENSION_STATUS_MAP)
    if fmt == "playwright":
        return convert_playwright(paths)
    if fmt == "cargo-test":
        return convert_cargo_test(paths)
    if fmt == "js-packages":
        return convert_js_packages(paths)
    if fmt == "tear":
        return convert_tear(paths)
    raise ValueError(f"unknown format {fmt}")


def convert_inputs(fmt: str, inputs: list[str]) -> list[dict[str, Any]]:
    suffixes: tuple[str, ...] | None = None
    if fmt == "cargo-test":
        suffixes = None
    elif fmt in ("cdp", "extension", "playwright", "tear"):
        suffixes = (".json",)
    paths = expand_inputs(inputs, suffixes)
    for path in paths:
        if not path.is_file():
            raise ValueError(f"input not found: {path}")
    return merge_results(convert_suite_results(fmt, paths))


def convert_suite_main(argv: list[str]) -> int:
    if any(arg in ("-h", "--help") for arg in argv):
        print(CONVERT_SUITE_USAGE)
        return 0
    parser = _ArgParser(prog="wpt convert-suite", add_help=False)
    parser.add_argument("--suite", required=True)
    parser.add_argument("--format", required=True, choices=list(FORMATS))
    parser.add_argument(
        "--input", action="append", nargs="+", required=True, dest="inputs"
    )
    parser.add_argument("--out", required=True)
    parser.add_argument("--sha", default=None)
    try:
        ns = parser.parse_args(argv)
    except ValueError as error:
        return die("convert-suite", f"{error}\n{CONVERT_SUITE_USAGE}", 2)
    try:
        flat_inputs = [path for group in ns.inputs for path in group]
        results = convert_inputs(ns.format, flat_inputs)
    except (OSError, ValueError) as error:
        return die("convert-suite", str(error), 2)
    sha = ns.sha or git_head()
    out = Path(ns.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(
        json.dumps(make_report(ns.suite, sha, results), indent=2, sort_keys=True)
        + "\n",
        encoding="utf-8",
    )
    eprint(f"convert-suite: {ns.format} -> {out} ({len(results)} results)")
    return 0


def suite_record_main(argv: list[str]) -> int:
    if any(arg in ("-h", "--help") for arg in argv):
        print(SUITE_RECORD_USAGE)
        return 0
    parser = _ArgParser(prog="wpt suite-record", add_help=False)
    parser.add_argument("--suite", required=True)
    parser.add_argument(
        "--report", action="append", nargs="+", default=[], dest="reports"
    )
    parser.add_argument(
        "--input", action="append", nargs="+", default=[], dest="inputs"
    )
    parser.add_argument("--out", required=True)
    parser.add_argument("--sha", default=None)
    parser.add_argument("--corpus", default=None)
    try:
        ns = parser.parse_args(argv)
    except ValueError as error:
        return die("suite-record", f"{error}\n{SUITE_RECORD_USAGE}", 2)
    report_paths = [
        *[path for group in ns.reports for path in group],
        *[path for group in ns.inputs for path in group],
    ]
    if not report_paths:
        return die(
            "suite-record", f"need at least one --report\n{SUITE_RECORD_USAGE}", 2
        )
    merged: list[dict[str, Any]] = []
    report_sha = ""
    for raw in report_paths:
        path = Path(raw)
        try:
            data = read_json(path)
        except ValueError as error:
            return die("suite-record", str(error), 2)
        if not isinstance(data, dict) or not isinstance(data.get("results"), list):
            return die("suite-record", f"{path} has no results array", 2)
        info = data.get("run_info")
        if isinstance(info, dict):
            suite = info.get("suite")
            if isinstance(suite, str) and suite and suite != ns.suite:
                return die(
                    "suite-record",
                    f"{path} is suite {suite}, not {ns.suite}",
                    2,
                )
            if not report_sha and isinstance(info.get("revision"), str):
                report_sha = info["revision"]
        for item in data["results"]:
            if not isinstance(item, dict) or entry_id(item) is None:
                return die("suite-record", f"{path} has a result with no test id", 2)
            merged.append(item)
    sha = ns.sha or report_sha or git_head()
    results = merge_results(merged)
    out = Path(ns.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="suite-record-") as scratch:
        merged_path = Path(scratch) / "merged.json"
        merged_path.write_text(
            json.dumps(make_report(ns.suite, sha, results), separators=(",", ":"))
            + "\n",
            encoding="utf-8",
        )
        command = [
            str(wpt_report_binary()),
            "merge",
            str(merged_path),
            "--summary-out",
            str(out),
            "--product-revision",
            sha,
            "--suite",
            ns.suite,
        ]
        if ns.corpus:
            command.extend(["--corpus", ns.corpus])
        proc = subprocess.run(
            command, cwd=str(ROOT), capture_output=True, text=True, check=False
        )
        if proc.stderr:
            sys.stderr.write(proc.stderr)
        if proc.returncode != 0:
            if proc.stdout and not out.is_file():
                sys.stdout.write(proc.stdout)
            return proc.returncode if proc.returncode in (1, 2) else 2
    if not out.is_file():
        return die("suite-record", f"wpt-report merge wrote no record to {out}", 2)
    eprint(f"suite-record: {len(results)} results -> {out}")
    return 0


def selftest() -> None:
    cdp = convert_status_list(
        [],
        CDP_STATUS_MAP,
    )
    assert cdp == []
    merged = merge_results(
        [
            make_result("a", "PASS"),
            make_result("a", "FAIL", "boom"),
            make_result("b", "SKIP"),
        ]
    )
    assert [item["status"] for item in merged] == ["FLAKY", "SKIP"]

    cargo = parse_cargo_text(
        "\n".join(
            [
                "     Running unittests src/lib.rs (target/debug/deps/tinybrowser-0123456789abcdef)",
                "test one::ok ... ok",
                "test one::bad ... FAILED",
                "test one::later ... ignored, reason",
                "test result: FAILED. 1 passed; 1 failed; 1 ignored",
            ]
        )
    )
    by_test = {item["test"]: item["status"] for item in cargo}
    assert by_test == {
        "tinybrowser::one::ok": "PASS",
        "tinybrowser::one::bad": "FAIL",
        "tinybrowser::one::later": "SKIP",
    }, by_test

    abort = parse_cargo_text(
        "\n".join(
            [
                "Running tests/browser.rs (target/debug/deps/browser-0123456789abcdef)",
                "test crashes ... ",
                "error: test failed, to rerun pass `--test browser`",
                "process didn't exit successfully: signal: 6 (SIGABRT)",
            ]
        )
    )
    assert {item["test"]: item["status"] for item in abort}[
        "browser::process-abort"
    ] == "CRASH"

    tap = parse_js_text(
        "TAP version 13\nok 1 - plain pass\nnot ok 2 - plain fail\nok 3 - skipped # SKIP reason\n"
    )
    assert [(item["test"], item["status"]) for item in tap] == [
        ("plain pass", "PASS"),
        ("plain fail", "FAIL"),
        ("skipped", "SKIP"),
    ]

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        cdp_in = root / "cdp.json"
        cdp_in.write_text(
            json.dumps(
                [
                    {"id": "plain/a.js", "status": "PASS"},
                    {
                        "id": "plain/b.js",
                        "status": "MISSING_FIXTURE",
                        "message": "no fixture",
                    },
                    {
                        "id": "plain/c.js",
                        "status": "HARNESS_FAILURE",
                        "message": "boom",
                    },
                    {
                        "id": "plain/d.js",
                        "status": "PROTOCOL_FAILURE",
                        "message": "bad reply",
                    },
                ]
            )
        )
        cdp_out = root / "cdp-report.json"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                convert_suite_main(
                    [
                        "--suite",
                        "cdp",
                        "--format",
                        "cdp",
                        "--input",
                        str(cdp_in),
                        "--out",
                        str(cdp_out),
                        "--sha",
                        "abc123",
                    ]
                )
                == 0
            )
        report = json.loads(cdp_out.read_text())
        assert report["run_info"] == {
            "product": "tinybrowser",
            "revision": "abc123",
            "suite": "cdp",
        }
        assert {item["test"]: item["status"] for item in report["results"]} == {
            "plain/a.js": "PASS",
            "plain/b.js": "SKIP",
            "plain/c.js": "ERROR",
            "plain/d.js": "FAIL",
        }

        ext_in = root / "ext.json"
        ext_in.write_text(
            json.dumps(
                [
                    {"id": "Api::One", "status": "PASS"},
                    {"id": "Api::Two", "status": "MANIFEST_V2"},
                    {
                        "id": "Api::Three",
                        "status": "MISSING_API",
                        "message": "chrome.x",
                    },
                    {"id": "Api::Four", "status": "HARNESS_FAILURE"},
                ]
            )
        )
        ext_out = root / "ext-report.json"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                convert_suite_main(
                    [
                        "--suite",
                        "extension",
                        "--format",
                        "extension",
                        "--input",
                        str(ext_in),
                        "--out",
                        str(ext_out),
                        "--sha",
                        "abc123",
                    ]
                )
                == 0
            )
        assert {
            item["test"]: item["status"]
            for item in json.loads(ext_out.read_text())["results"]
        } == {
            "Api::One": "PASS",
            "Api::Two": "SKIP",
            "Api::Three": "FAIL",
            "Api::Four": "ERROR",
        }

        pw = {
            "suites": [
                {
                    "title": "bridge.spec.js",
                    "file": "bridge.spec.js",
                    "specs": [
                        {
                            "title": "works",
                            "file": "bridge.spec.js",
                            "tests": [
                                {
                                    "status": "expected",
                                    "results": [{"status": "passed", "duration": 3}],
                                }
                            ],
                        },
                        {
                            "title": "flaky one",
                            "file": "bridge.spec.js",
                            "tests": [
                                {
                                    "status": "flaky",
                                    "results": [
                                        {
                                            "status": "failed",
                                            "errors": [{"message": "no"}],
                                        },
                                        {"status": "passed"},
                                    ],
                                }
                            ],
                        },
                    ],
                }
            ]
        }
        pw_in = root / "pw.json"
        pw_in.write_text(json.dumps(pw))
        pw_out = root / "pw-report.json"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                convert_suite_main(
                    [
                        "--suite",
                        "playwright",
                        "--format",
                        "playwright",
                        "--input",
                        str(pw_in),
                        "--out",
                        str(pw_out),
                        "--sha",
                        "abc123",
                    ]
                )
                == 0
            )
        assert {
            item["test"]: item["status"]
            for item in json.loads(pw_out.read_text())["results"]
        } == {
            "bridge.spec.js::works": "PASS",
            "bridge.spec.js::flaky one": "FLAKY",
        }

        upstream_in = root / "upstream.json"
        upstream_in.write_text(
            json.dumps(
                {
                    "results": [
                        {"test": "spec.ts::a", "status": "PASS", "expected": "FAIL"},
                        {"test": "spec.ts::b", "status": "TIMEOUT", "message": "slow"},
                    ]
                }
            )
        )
        upstream_out = root / "upstream-report.json"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                convert_suite_main(
                    [
                        "--suite",
                        "playwright",
                        "--format",
                        "playwright",
                        "--input",
                        str(upstream_in),
                        "--out",
                        str(upstream_out),
                        "--sha",
                        "abc123",
                    ]
                )
                == 0
            )
        upstream = json.loads(upstream_out.read_text())["results"]
        assert {item["test"]: item["status"] for item in upstream} == {
            "spec.ts::a": "PASS",
            "spec.ts::b": "TIMEOUT",
        }
        assert upstream[0]["expected"] == "FAIL"

        shard_dir = root / "cargo-shards"
        shard_dir.mkdir()
        (shard_dir / "units.log").write_text(
            "Running unittests src/lib.rs (target/debug/deps/foo-0123456789abcdef)\n"
            "test alpha ... ok\n"
            "test beta ... FAILED\n"
        )
        (shard_dir / "browser.log").write_text(
            "Running tests/browser.rs (target/debug/deps/browser-0123456789abcdef)\n"
            "test gamma ... ok\n"
            "test delta ... ignored\n"
        )
        cargo_out = root / "cargo-report.json"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                convert_suite_main(
                    [
                        "--suite",
                        "cargo-test",
                        "--format",
                        "cargo-test",
                        "--input",
                        str(shard_dir),
                        "--out",
                        str(cargo_out),
                        "--sha",
                        "abc123",
                    ]
                )
                == 0
            )
        assert {
            item["test"]: item["status"]
            for item in json.loads(cargo_out.read_text())["results"]
        } == {
            "foo::alpha": "PASS",
            "foo::beta": "FAIL",
            "browser::gamma": "PASS",
            "browser::delta": "SKIP",
        }

        js_in = root / "js.json"
        js_in.write_text(
            json.dumps(
                {
                    "packages": [
                        {
                            "name": "packages/cli",
                            "tests": [
                                {"name": "lint", "status": "PASS"},
                                {
                                    "name": "build",
                                    "passed": False,
                                    "message": "tsc failed",
                                },
                            ],
                        }
                    ]
                }
            )
        )
        js_out = root / "js-report.json"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                convert_suite_main(
                    [
                        "--suite",
                        "js-packages",
                        "--format",
                        "js-packages",
                        "--input",
                        str(js_in),
                        "--out",
                        str(js_out),
                        "--sha",
                        "abc123",
                    ]
                )
                == 0
            )
        assert {
            item["test"]: item["status"]
            for item in json.loads(js_out.read_text())["results"]
        } == {
            "packages/cli::lint": "PASS",
            "packages/cli::build": "FAIL",
        }

        bun_in = root / "bun.log"
        bun_in.write_text(
            "(pass) widget renders [0.42ms]\n(fail) widget breaks\n(skip) later\n"
        )
        bun_out = root / "bun-report.json"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                convert_suite_main(
                    [
                        "--suite",
                        "js-packages",
                        "--format",
                        "js-packages",
                        "--input",
                        str(bun_in),
                        "--out",
                        str(bun_out),
                        "--sha",
                        "abc123",
                    ]
                )
                == 0
            )
        assert {
            item["test"]: item["status"]
            for item in json.loads(bun_out.read_text())["results"]
        } == {
            "widget renders": "PASS",
            "widget breaks": "FAIL",
            "later": "SKIP",
        }

        tear_in = root / "tear.json"
        tear_in.write_text(
            json.dumps(
                {
                    "status": "fail",
                    "masked": False,
                    "tests": [
                        {
                            "test": "wasm-fetch-bridge",
                            "status": "pass",
                            "report": {
                                "testId": "wasm-fetch-bridge",
                                "runs": 300,
                                "passed": 300,
                                "failedRuns": 0,
                                "failure": None,
                                "lastReplayToken": "tpbt1_ok",
                                "status": "pass",
                            },
                        },
                        {
                            "test": "wasm-socket-bridge",
                            "status": "fail",
                            "report": {
                                "testId": "wasm-socket-bridge",
                                "runs": 300,
                                "passed": 299,
                                "failedRuns": 1,
                                "failure": {"message": "close event lost"},
                                "lastReplayToken": "tpbt1_bad",
                                "status": "fail",
                            },
                        },
                    ],
                }
            )
        )
        tear_out = root / "tear-report.json"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                convert_suite_main(
                    [
                        "--suite",
                        "tear",
                        "--format",
                        "tear",
                        "--input",
                        str(tear_in),
                        "--out",
                        str(tear_out),
                        "--sha",
                        "abc123",
                    ]
                )
                == 0
            )
        tear_results = {
            item["test"]: (item["status"], item["message"])
            for item in json.loads(tear_out.read_text())["results"]
        }
        assert tear_results == {
            "wasm-fetch-bridge": ("PASS", ""),
            "wasm-socket-bridge": ("FAIL", "close event lost (replay: tpbt1_bad)"),
        }

        record_out = root / "record.json"
        second = root / "cdp-report-2.json"
        second.write_text(
            json.dumps(
                make_report(
                    "cdp",
                    "abc123",
                    [make_result("plain/e.js", "TIMEOUT", "slow")],
                )
            )
        )
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            assert (
                suite_record_main(
                    [
                        "--suite",
                        "cdp",
                        "--report",
                        str(cdp_out),
                        "--report",
                        str(second),
                        "--out",
                        str(record_out),
                        "--sha",
                        "def456",
                    ]
                )
                == 0
            )
        record = json.loads(record_out.read_text())
        assert record["suite"] == "cdp"
        assert record["product_revision"] == "def456"
        assert record["wpt_revision"] is None
        assert record["totals"]["tests"] == 5
