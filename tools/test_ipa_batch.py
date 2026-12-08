"""Run silent headless smoke tests over a folder of iOS .ipa archives via ADB.

Pushes `ios-run` once to a unique temporary directory on a connected Android device and loops over
each `.ipa` archive. Each archive is pushed one at a time and cleaned up afterward to keep phone
storage low.

Records exit code, OpenGL frames shown, UIKit picture counts, missing functions/data, the missing
functions and methods each game actually called, its stop reason, unrecognized selectors, and
translator fallbacks, and pulls the final frame image into a report directory.

Ends with a "top shared blockers" table ranking stop reasons, called missing functions, and
missing methods by how many games hit them. `--arch armv7` runs universal files' 32-bit part.

Uses only the Python standard library and delegates device work to `adb`.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import subprocess
import sys
import time
from pathlib import Path

DEFAULT_RUN_SECONDS = 35
DEFAULT_FRAME_EVERY = 60
DEFAULT_ADB_TIMEOUT = 60
TRANSFER_TIMEOUT = 900
DEFAULT_OUTPUT_FOLDER = "build/ipa-batch-report"

FRAME_PATTERN = re.compile(
    r"(?:graphics:\s+(?:frame\s+(\d+)\s+shown|(\d+)\s+frames\s+shown)|MILESTONE:\s+the game showed\s+(\d+)\s+frames)"
)
FRAME_FILE_PATTERN = re.compile(r"(\d+)\.png$")
PICTURE_PATTERN = re.compile(r"\bpictures:\s+(\d+)\s+shown\b")
MISSING_FUNCTIONS_LINE = re.compile(r"\bmissing functions:[ \t]*(.*)")
MISSING_DATA_LINE = re.compile(r"\bmissing data:[ \t]*(.*)")
MISSING_COUNTS_PATTERN = re.compile(r"32-bit imports nothing provides yet:\s+(\d+)\s+functions,\s+(\d+)\s+data")
MISSING_SELECTOR_PATTERN = re.compile(r"([+-]\[[^\]]+\]):\s*unrecognized selector\b")
FALLBACK_COUNT_PATTERN = re.compile(r"\btranslator fallbacks?:\s*(\d+)", re.IGNORECASE)
FALLBACK_LINE_PATTERN = re.compile(r"\bunhandled instruction\b", re.IGNORECASE)
CALLED_32_BIT_LINE = re.compile(r"32-bit missing functions reached \(calls\):[ \t]*(.*)")
CALLED_32_BIT_ENTRY = re.compile(r"(\S+)\((\d+) @ (0x[0-9a-fA-F]+)\)")
CALLED_32_BIT_LIVE = re.compile(
    r"\[ios32\] (\S+) is provided by nothing yet[^(\n]*\((?:lr|called from) (0x[0-9a-fA-F]+)\)"
)
CALLED_64_BIT_LINE = re.compile(r"(?<!32-bit )\bmissing functions reached \(calls\):[ \t]*(.*)")
CALLED_64_BIT_ENTRY = re.compile(r"(\S+)\((\d+)\)")
METHODS_LINE = re.compile(r"\bmissing methods reached \(calls\):[ \t]*(.*)")
METHODS_ENTRY = re.compile(r"([+-]\[[^\]]+\])\((\d+)\)")
METHODS_LIVE = re.compile(r"objc_msgSend: missing method ([+-]\[[^\]]+\])")
START_UP_CUT_LINE = re.compile(
    r"missing method ([+-]\[[^\]]+\])[^\n]*\(host sent application:didFinishLaunchingWithOptions:"
)
ABORT_LINE = re.compile(r"game called abort\(\) \(host sent ([^\s)]+)")
LIBRARY_MISSING_LINE = re.compile(r"32-bit C\+\+ library missing imports:[ \t]*(.*)")
START_ERROR_LINE = re.compile(r"can't start [^\n]*?: ([^\n]+)")
CRASH_LINE = re.compile(r"CRASH: (signal \d+)[^\n]*")
STOP_LINE = re.compile(r"\bSTOP: ([^\n]+)")
TIME_UP_LINE = re.compile(r"\brun loop time is up\b")
HEX_NUMBER = re.compile(r"0x[0-9a-fA-F]+")
TIMED_OUT_EXIT = 124
TOP_BLOCKERS_SHOWN = 15


def adb_command(serial: str | None, *arguments: str) -> list[str]:
    """Builds an `adb` argument list targeting `serial` when supplied."""
    command = ["adb"]
    if serial:
        command.extend(["-s", serial])
    command.extend(arguments)
    return command


def run_adb(
    serial: str | None,
    *arguments: str,
    check: bool = True,
    timeout: int = DEFAULT_ADB_TIMEOUT,
) -> subprocess.CompletedProcess[str]:
    """Executes a bounded `adb` subprocess with stdin closed so it never stalls waiting for input."""
    return subprocess.run(
        adb_command(serial, *arguments),
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        check=check,
        timeout=timeout,
    )


def summarize_log(text: str) -> dict[str, object]:
    """Extracts frame, picture, missing-symbol, and translator-fallback metrics from one run log."""
    frames = [int(match.group(1) or match.group(2) or match.group(3)) for match in FRAME_PATTERN.finditer(text)]
    picture_counts = [int(match.group(1)) for match in PICTURE_PATTERN.finditer(text)]
    missing_functions: set[str] = set()
    for match in MISSING_FUNCTIONS_LINE.finditer(text):
        missing_functions.update(token for token in match.group(1).split() if token)
    missing_data: set[str] = set()
    for match in MISSING_DATA_LINE.finditer(text):
        missing_data.update(token for token in match.group(1).split() if token)
    reported_missing_functions = 0
    reported_missing_data = 0
    for match in MISSING_COUNTS_PATTERN.finditer(text):
        reported_missing_functions = max(reported_missing_functions, int(match.group(1)))
        reported_missing_data = max(reported_missing_data, int(match.group(2)))
    missing_selectors = sorted({match.group(1).strip() for match in MISSING_SELECTOR_PATTERN.finditer(text)})
    fallback_counts = [int(match.group(1)) for match in FALLBACK_COUNT_PATTERN.finditer(text)]
    fallback_total = max(fallback_counts, default=0) + len(FALLBACK_LINE_PATTERN.findall(text))
    called_missing: dict[str, dict[str, object]] = {}
    # A live line proves at least one call from its caller; the end summary gives the exact count.
    for match in CALLED_32_BIT_LIVE.finditer(text):
        called_missing.setdefault(match.group(1), {"calls": 1, "caller": match.group(2)})
    for line in CALLED_32_BIT_LINE.finditer(text):
        for entry in CALLED_32_BIT_ENTRY.finditer(line.group(1)):
            called_missing[entry.group(1)] = {"calls": int(entry.group(2)), "caller": entry.group(3)}
    for line in CALLED_64_BIT_LINE.finditer(text):
        for entry in CALLED_64_BIT_ENTRY.finditer(line.group(1)):
            called_missing[entry.group(1)] = {"calls": int(entry.group(2)), "caller": None}
    called_methods: dict[str, int] = {}
    # Each live 32-bit line is one call; a 64-bit end summary (below) gives exact counts instead.
    for match in METHODS_LIVE.finditer(text):
        called_methods[match.group(1)] = called_methods.get(match.group(1), 0) + 1
    for line in METHODS_LINE.finditer(text):
        for entry in METHODS_ENTRY.finditer(line.group(1)):
            called_methods[entry.group(1)] = int(entry.group(2))
    library_missing: set[str] = set()
    for line in LIBRARY_MISSING_LINE.finditer(text):
        library_missing.update(token for token in line.group(1).split() if token)
    return {
        "frames_shown": max(frames, default=0),
        "picture_events": len(picture_counts),
        "max_pictures_shown": max(picture_counts, default=0),
        "missing_functions": sorted(missing_functions),
        "missing_functions_count": max(len(missing_functions), reported_missing_functions),
        "missing_data": sorted(missing_data),
        "missing_data_count": max(len(missing_data), reported_missing_data),
        "missing_selectors": missing_selectors,
        "translator_fallbacks": fallback_total,
        "called_missing_functions": called_missing,
        "called_missing_methods": called_methods,
        "library_missing_imports": sorted(library_missing),
    }


def stop_reason(text: str, exit_code: int) -> str:
    """Names why a run ended, with addresses blanked so the same failure in two games matches."""
    start_error = START_ERROR_LINE.search(text)
    if start_error:
        return HEX_NUMBER.sub("0x…", start_error.group(1).strip())
    crash = CRASH_LINE.search(text)
    if crash:
        return f"crash: {crash.group(1)}"
    stop = STOP_LINE.search(text)
    if stop:
        return HEX_NUMBER.sub("0x…", stop.group(1).strip())
    aborted = ABORT_LINE.search(text)
    if aborted:
        return f"the game called abort() during {aborted.group(1)}"
    start_up_cut = START_UP_CUT_LINE.search(text)
    if start_up_cut:
        return f"start-up stopped at the missing method {start_up_cut.group(1)}"
    if TIME_UP_LINE.search(text):
        return "ran until its time limit"
    if exit_code == TIMED_OUT_EXIT:
        return "still running at the time limit"
    if exit_code == 0:
        return "exited normally"
    return f"exit code {exit_code}"


def rank_blockers(results: list[dict[str, object]]) -> dict[str, list[dict[str, object]]]:
    """Ranks stop reasons, called missing functions, and missing methods by how many games hit each."""
    groups: dict[str, dict[str, list[str]]] = {"stop_reasons": {}, "missing_functions": {}, "missing_methods": {}}
    for row in results:
        game = str(row["archive"])
        reason = row.get("stop_reason") or row.get("error")
        if reason:
            groups["stop_reasons"].setdefault(str(reason), []).append(game)
        for name in row.get("called_missing_functions", {}) or {}:
            groups["missing_functions"].setdefault(name, []).append(game)
        for name in row.get("called_missing_methods", {}) or {}:
            groups["missing_methods"].setdefault(name, []).append(game)
    ranked: dict[str, list[dict[str, object]]] = {}
    for kind, entries in groups.items():
        ordered = sorted(entries.items(), key=lambda item: (-len(item[1]), item[0]))
        ranked[kind] = [{"name": name, "games": len(games), "archives": games} for name, games in ordered]
    return ranked


def format_blockers(ranked: dict[str, list[dict[str, object]]]) -> str:
    """Formats the ranked blocker lists as Markdown, keeping the top entries of each."""
    titles = {
        "stop_reasons": "Stop reasons",
        "missing_functions": "Missing functions called",
        "missing_methods": "Missing methods called",
    }
    lines = ["", "## Top Shared Blockers", ""]
    for kind, title in titles.items():
        lines.extend([f"### {title}", "", "| Games | Name |", "| ---: | --- |"])
        entries = ranked.get(kind, [])
        for entry in entries[:TOP_BLOCKERS_SHOWN]:
            name = str(entry["name"]).replace("|", "\\|")
            lines.append(f"| {entry['games']} | `{name}` |")
        if not entries:
            lines.append("| 0 | none |")
        lines.append("")
    return "\n".join(lines)


def pick_latest_frame(paths: list[str]) -> str | None:
    """Returns the frame PNG with the highest trailing frame number (falling back to filename order)."""
    candidates = [entry.strip() for entry in paths if entry.strip()]
    if not candidates:
        return None

    def sort_key(entry: str) -> tuple[int, int, str]:
        match = FRAME_FILE_PATTERN.search(entry)
        return (1, int(match.group(1)), entry) if match else (0, 0, entry)

    return max(candidates, key=sort_key)


def allocate_slug(path: Path, used_slugs: set[str]) -> str:
    """Returns a unique filesystem-safe report folder name for `path` without overwriting earlier runs."""
    base = re.sub(r"[^A-Za-z0-9._-]+", "_", path.stem).strip("._") or "archive"
    candidate = base
    suffix = 2
    while candidate in used_slugs:
        candidate = f"{base}-{suffix}"
        suffix += 1
    used_slugs.add(candidate)
    return candidate


def run_single_archive(
    archive: Path,
    slug: str,
    remote_root: str,
    serial: str | None,
    run_seconds: int,
    report_folder: Path,
    arch: str | None = None,
) -> dict[str, object]:
    """Pushes, extracts, runs headlessly, collects artifacts, and cleans up one `.ipa` archive."""
    entry_folder = report_folder / slug
    entry_folder.mkdir(parents=True, exist_ok=True)
    remote_zip = f"{remote_root}/current.ipa"
    remote_extract = f"{remote_root}/extracted"
    remote_home = f"{remote_root}/home"
    remote_frames = f"{remote_root}/frames"
    remote_sound = f"{remote_root}/sound.wav"
    quoted_extract = shlex.quote(remote_extract)
    quoted_zip = shlex.quote(remote_zip)
    quoted_home = shlex.quote(remote_home)
    quoted_frames = shlex.quote(remote_frames)
    quoted_sound = shlex.quote(remote_sound)
    quoted_runner = shlex.quote(f"{remote_root}/ios-run")
    cleanup_ok = True
    cleanup_error: str | None = None

    try:
        run_adb(
            serial,
            "shell",
            f"rm -rf {quoted_zip} {quoted_extract} {quoted_home} {quoted_frames} {quoted_sound}"
            f" && mkdir -p {quoted_extract} {quoted_home} {quoted_frames}",
        )
        run_adb(serial, "push", str(archive), remote_zip, timeout=TRANSFER_TIMEOUT)
        run_adb(
            serial,
            "shell",
            f"/system/bin/unzip -oq {quoted_zip} -d {quoted_extract}",
            timeout=TRANSFER_TIMEOUT,
        )
        locate = run_adb(
            serial,
            "shell",
            f"for candidate in {quoted_extract}/Payload/*.app; do"
            ' if [ -d "$candidate" ]; then printf "%s" "$candidate"; break; fi; done',
        )
        app_bundle = locate.stdout.strip()
        if not app_bundle:
            result: dict[str, object] = {
                "archive": archive.name,
                "folder": slug,
                "exit_code": -1,
                "error": "No Payload/*.app directory inside archive",
            }
        else:
            command = (
                f"IOS_HOME={quoted_home}"
                f" IOS_SOUND_FILE={quoted_sound}"
                f" IOS_FRAMES_DIR={quoted_frames}"
                f" IOS_FRAME_EVERY={DEFAULT_FRAME_EVERY}"
                " IOS_LIST_MISSING=1"
                + (f" IOS_ARCH={shlex.quote(arch)}" if arch else "")
                + f" IOS_RUN_SECONDS={int(run_seconds)}"
                f" {quoted_runner} run {shlex.quote(app_bundle)}"
            )
            try:
                outcome = run_adb(serial, "shell", command, check=False, timeout=run_seconds + 45)
                combined = outcome.stdout + ("\n" + outcome.stderr if outcome.stderr else "")
                exit_code = outcome.returncode
            except subprocess.TimeoutExpired as timeout_error:
                stdout_text = timeout_error.stdout or ""
                stderr_text = timeout_error.stderr or ""
                if isinstance(stdout_text, bytes):
                    stdout_text = stdout_text.decode("utf-8", errors="replace")
                if isinstance(stderr_text, bytes):
                    stderr_text = stderr_text.decode("utf-8", errors="replace")
                combined = stdout_text + ("\n" + stderr_text if stderr_text else "")
                exit_code = TIMED_OUT_EXIT

            (entry_folder / "run.log").write_text(combined, encoding="utf-8")
            frame_listing = run_adb(
                serial,
                "shell",
                f"ls -1 {quoted_frames}/*.png 2>/dev/null",
                check=False,
            ).stdout.splitlines()
            latest = pick_latest_frame(frame_listing)
            pulled_frame = None
            if latest:
                destination = entry_folder / "last-frame.png"
                pull = run_adb(serial, "pull", latest, str(destination), check=False, timeout=TRANSFER_TIMEOUT)
                if pull.returncode == 0:
                    pulled_frame = str(destination)
            result = summarize_log(combined)
            result.update(
                {
                    "archive": archive.name,
                    "folder": slug,
                    "exit_code": exit_code,
                    "stop_reason": stop_reason(combined, exit_code),
                    "last_frame": pulled_frame,
                }
            )
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as failure:
        detail = getattr(failure, "stderr", None) or str(failure)
        if isinstance(detail, bytes):
            detail = detail.decode("utf-8", errors="replace")
        result = {
            "archive": archive.name,
            "folder": slug,
            "exit_code": getattr(failure, "returncode", 124),
            "error": detail.strip() or type(failure).__name__,
        }
    finally:
        try:
            cleanup = run_adb(
                serial,
                "shell",
                f"rm -rf {quoted_zip} {quoted_extract} {quoted_home} {quoted_frames} {quoted_sound}",
                check=False,
            )
            if cleanup.returncode != 0:
                cleanup_ok = False
                cleanup_error = (cleanup.stderr or f"exit {cleanup.returncode}").strip()
        except subprocess.TimeoutExpired:
            cleanup_ok = False
            cleanup_error = "cleanup timed out"

    result["cleanup_ok"] = cleanup_ok
    if cleanup_error is not None:
        result["cleanup_error"] = cleanup_error
    return result


def format_markdown_summary(results: list[dict[str, object]]) -> str:
    """Formats batch smoke-test rows as a concise GitHub-flavored Markdown table."""
    lines = [
        "# Batch IPA Smoke Test Report",
        "",
        (
            "| Archive | Exit | Frames Shown | Pictures (events/max)"
            " | Missing Fns | Missing Data | Called Missing | Missing Selectors | Fallbacks | Stop Reason | Cleanup |"
        ),
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |",
    ]
    for row in results:
        cleanup_text = "ok" if row.get("cleanup_ok", True) else f"WARN: {row.get('cleanup_error', 'failed')}"
        if "error" in row:
            lines.append(
                f"| {row['archive']} | {row['exit_code']} | {' | '.join(['-'] * 7)} | {row['error']} | {cleanup_text} |"
            )
            continue
        lines.append(
            f"| {row['archive']} | {row['exit_code']} | {row['frames_shown']}"
            f" | {row['picture_events']}/{row['max_pictures_shown']}"
            f" | {row['missing_functions_count']} | {row['missing_data_count']}"
            f" | {len(row['called_missing_functions'])}"
            f" | {len(row['missing_selectors'])} | {row['translator_fallbacks']}"
            f" | {row.get('stop_reason', '-')} | {cleanup_text} |"
        )
    return "\n".join(lines) + "\n" + format_blockers(rank_blockers(results))


def parse_arguments(arguments: list[str]) -> argparse.Namespace:
    """Parses command-line flags for the headless `.ipa` batch runner."""
    parser = argparse.ArgumentParser(description="Run silent headless smoke tests over .ipa archives via ADB.")
    parser.add_argument("ipa_folder", type=Path, help="Directory containing .ipa files to test.")
    parser.add_argument("--runner", type=Path, required=True, help="Path to compiled ARM64 ios-run binary.")
    parser.add_argument("--serial", default=None, help="Optional ADB device serial.")
    parser.add_argument(
        "--seconds",
        type=int,
        default=DEFAULT_RUN_SECONDS,
        help=f"Seconds to run each app (default: {DEFAULT_RUN_SECONDS}).",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=Path(DEFAULT_OUTPUT_FOLDER),
        help=f"Report output folder (default: {DEFAULT_OUTPUT_FOLDER}).",
    )
    parser.add_argument(
        "--arch",
        choices=["armv7", "armv7s", "armv6"],
        default=None,
        help="Run this 32-bit part of universal files instead of their 64-bit part.",
    )
    return parser.parse_args(arguments)


def main(arguments: list[str] | None = None) -> int:
    """Pushes `ios-run`, tests every `.ipa` in `ipa_folder`, writes JSON/Markdown reports, and cleans up."""
    options = parse_arguments(arguments if arguments is not None else sys.argv[1:])
    archives = sorted(options.ipa_folder.glob("*.ipa"))
    if not archives:
        print(f"No .ipa files found in {options.ipa_folder}", file=sys.stderr)
        return 1
    if not options.runner.is_file():
        print(f"Runner binary not found: {options.runner}", file=sys.stderr)
        return 1
    options.output.mkdir(parents=True, exist_ok=True)
    remote_root = f"/data/local/tmp/ios_batch_{os.getpid()}_{int(time.time())}"
    remote_runner = f"{remote_root}/ios-run"
    results: list[dict[str, object]] = []
    used_slugs: set[str] = set()
    root_cleanup_ok = True
    try:
        run_adb(options.serial, "shell", f"mkdir -p {shlex.quote(remote_root)}")
        run_adb(options.serial, "push", str(options.runner), remote_runner, timeout=TRANSFER_TIMEOUT)
        run_adb(options.serial, "shell", f"chmod 755 {shlex.quote(remote_runner)}")
        for index, archive in enumerate(archives, start=1):
            slug = allocate_slug(archive, used_slugs)
            print(f"[{index}/{len(archives)}] testing {archive.name}...", flush=True)
            row = run_single_archive(
                archive, slug, remote_root, options.serial, options.seconds, options.output, options.arch
            )
            results.append(row)
            print(
                f"[{index}/{len(archives)}] done {archive.name}: exit={row['exit_code']}"
                f" frames={row.get('frames_shown', '-')}"
                f" error={row.get('error', 'none')}",
                flush=True,
            )
    finally:
        try:
            cleanup = run_adb(options.serial, "shell", f"rm -rf {shlex.quote(remote_root)}", check=False)
            if cleanup.returncode != 0:
                root_cleanup_ok = False
                print(
                    f"warning: failed to remove {remote_root}: {(cleanup.stderr or cleanup.returncode)}",
                    file=sys.stderr,
                )
        except subprocess.TimeoutExpired:
            root_cleanup_ok = False
            print(f"warning: timed out removing {remote_root}", file=sys.stderr)

    (options.output / "summary.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    blockers = json.dumps(rank_blockers(results), indent=2, ensure_ascii=False)
    (options.output / "blockers.json").write_text(blockers + "\n", encoding="utf-8")
    markdown = format_markdown_summary(results)
    (options.output / "summary.md").write_text(markdown, encoding="utf-8")
    print(markdown, end="")
    all_passed = root_cleanup_ok and all(row.get("exit_code") == 0 and row.get("cleanup_ok", True) for row in results)
    return 0 if all_passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
