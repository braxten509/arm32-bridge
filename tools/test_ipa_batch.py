"""Run silent headless smoke tests over a folder of iOS .ipa archives via ADB.

Pushes `ios-run` once to a connected Android device, loops over each `.ipa` archive (copying one
archive at a time and cleaning its extracted directory afterward to keep phone storage low),
records exit code, OpenGL frame count, UIKit picture count, missing symbols/selectors, and pulls
the final frame image into a report directory.

Uses only the Python standard library and delegates device work to `adb`.
"""

from __future__ import annotations

import argparse
import json
import re
import shlex
import subprocess
import sys
from pathlib import Path

REMOTE_ROOT = "/data/local/tmp/ios_batch"
DEFAULT_RUN_SECONDS = 35
DEFAULT_OUTPUT_FOLDER = "build/ipa-batch-report"

FRAME_PATTERN = re.compile(r"graphics:\s+frame\s+(\d+)\s+shown")
PICTURE_PATTERN = re.compile(r"\bpictures:\b")
MISSING_FUNCTION_PATTERN = re.compile(r"missing function[:\s]+(\S+)")
MISSING_DATA_PATTERN = re.compile(r"missing (?:data|symbol)[:\s]+(\S+)")
MISSING_SELECTOR_PATTERN = re.compile(r"unrecognized selector[:\s]+(.+)")
FALLBACK_PATTERN = re.compile(r"translator fallback|unhandled instruction", re.IGNORECASE)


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
    timeout: int | None = None,
) -> subprocess.CompletedProcess[str]:
    """Executes an `adb` subprocess with stdin closed so it never stalls waiting for input."""
    return subprocess.run(
        adb_command(serial, *arguments),
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        check=check,
        timeout=timeout,
    )


def summarize_log(text: str) -> dict[str, object]:
    """Extracts frame counts, picture counts, and unique missing-symbol metrics from one run log."""
    frames = [int(match.group(1)) for match in FRAME_PATTERN.finditer(text)]
    missing_functions = sorted({match.group(1) for match in MISSING_FUNCTION_PATTERN.finditer(text)})
    missing_data = sorted({match.group(1) for match in MISSING_DATA_PATTERN.finditer(text)})
    missing_selectors = sorted({match.group(1).strip() for match in MISSING_SELECTOR_PATTERN.finditer(text)})
    fallback_count = len(FALLBACK_PATTERN.findall(text))
    picture_count = len(PICTURE_PATTERN.findall(text))
    return {
        "frames_shown": max(frames, default=0),
        "picture_events": picture_count,
        "missing_functions": missing_functions,
        "missing_data": missing_data,
        "missing_selectors": missing_selectors,
        "translator_fallbacks": fallback_count,
    }


def sanitize_slug(path: Path) -> str:
    """Converts an `.ipa` filename stem into a filesystem-safe lowercase report folder name."""
    cleaned = re.sub(r"[^A-Za-z0-9._-]+", "_", path.stem).strip("._")
    return cleaned or "archive"


def run_single_archive(
    archive: Path,
    serial: str | None,
    run_seconds: int,
    report_folder: Path,
) -> dict[str, object]:
    """Pushes, extracts, runs headlessly, collects artifacts, and cleans up one `.ipa` archive."""
    slug = sanitize_slug(archive)
    entry_folder = report_folder / slug
    entry_folder.mkdir(parents=True, exist_ok=True)
    remote_zip = f"{REMOTE_ROOT}/current.ipa"
    remote_extract = f"{REMOTE_ROOT}/extracted"
    remote_home = f"{REMOTE_ROOT}/home"
    remote_frames = f"{REMOTE_ROOT}/frames"
    remote_sound = f"{REMOTE_ROOT}/sound.wav"
    quoted_extract = shlex.quote(remote_extract)
    quoted_zip = shlex.quote(remote_zip)
    quoted_home = shlex.quote(remote_home)
    quoted_frames = shlex.quote(remote_frames)
    quoted_sound = shlex.quote(remote_sound)
    quoted_runner = shlex.quote(f"{REMOTE_ROOT}/ios-run")

    run_adb(
        serial,
        "shell",
        f"rm -rf {quoted_zip} {quoted_extract} {quoted_home} {quoted_frames} {quoted_sound}"
        f" && mkdir -p {quoted_extract} {quoted_home} {quoted_frames}",
    )
    try:
        run_adb(serial, "push", str(archive), remote_zip)
        run_adb(serial, "shell", f"/system/bin/unzip -oq {quoted_zip} -d {quoted_extract}")
        locate = run_adb(
            serial,
            "shell",
            f"for candidate in {quoted_extract}/Payload/*.app; do"
            ' if [ -d "$candidate" ]; then printf "%s" "$candidate"; break; fi; done',
        )
        app_bundle = locate.stdout.strip()
        if not app_bundle:
            return {
                "archive": archive.name,
                "exit_code": -1,
                "error": "No Payload/*.app directory inside archive",
            }
        command = (
            f"IOS_HOME={quoted_home}"
            f" IOS_SOUND_FILE={quoted_sound}"
            f" IOS_FRAME_DIR={quoted_frames}"
            f" IOS_RUN_SECONDS={int(run_seconds)}"
            f" {quoted_runner} {shlex.quote(app_bundle)}"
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
            exit_code = 124

        (entry_folder / "run.log").write_text(combined, encoding="utf-8")
        latest = run_adb(
            serial,
            "shell",
            f"ls -1 {quoted_frames}/*.png 2>/dev/null | sort | tail -n 1",
            check=False,
        ).stdout.strip()
        pulled_frame = None
        if latest:
            destination = entry_folder / "last-frame.png"
            pull = run_adb(serial, "pull", latest, str(destination), check=False)
            if pull.returncode == 0:
                pulled_frame = str(destination)
        metrics = summarize_log(combined)
        metrics.update(
            {
                "archive": archive.name,
                "exit_code": exit_code,
                "last_frame": pulled_frame,
            }
        )
        return metrics
    finally:
        run_adb(
            serial,
            "shell",
            f"rm -rf {quoted_zip} {quoted_extract} {quoted_home} {quoted_frames} {quoted_sound}",
            check=False,
        )


def format_markdown_summary(results: list[dict[str, object]]) -> str:
    """Formats batch smoke-test rows as a concise GitHub-flavored Markdown table."""
    lines = [
        "# Batch IPA Smoke Test Report",
        "",
        "| Archive | Exit | GL Frames | Pictures | Missing Fns | Missing Data | Missing Selectors | Fallbacks |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for row in results:
        if "error" in row:
            lines.append(f"| {row['archive']} | {row['exit_code']} | - | - | - | - | - | {row['error']} |")
            continue
        lines.append(
            f"| {row['archive']} | {row['exit_code']} | {row['frames_shown']} | {row['picture_events']}"
            f" | {len(row['missing_functions'])} | {len(row['missing_data'])}"
            f" | {len(row['missing_selectors'])} | {row['translator_fallbacks']} |"
        )
    return "\n".join(lines) + "\n"


def parse_arguments(argv: list[str]) -> argparse.Namespace:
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
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    """Pushes `ios-run`, tests every `.ipa` in `ipa_folder`, writes JSON/Markdown reports, and cleans up."""
    options = parse_arguments(argv if argv is not None else sys.argv[1:])
    archives = sorted(options.ipa_folder.glob("*.ipa"))
    if not archives:
        print(f"No .ipa files found in {options.ipa_folder}", file=sys.stderr)
        return 1
    if not options.runner.is_file():
        print(f"Runner binary not found: {options.runner}", file=sys.stderr)
        return 1
    options.output.mkdir(parents=True, exist_ok=True)
    run_adb(options.serial, "shell", f"mkdir -p {shlex.quote(REMOTE_ROOT)}")
    remote_runner = f"{REMOTE_ROOT}/ios-run"
    try:
        run_adb(options.serial, "push", str(options.runner), remote_runner)
        run_adb(options.serial, "shell", f"chmod 755 {shlex.quote(remote_runner)}")
        results = [run_single_archive(archive, options.serial, options.seconds, options.output) for archive in archives]
    finally:
        run_adb(options.serial, "shell", f"rm -rf {shlex.quote(REMOTE_ROOT)}", check=False)

    (options.output / "summary.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    markdown = format_markdown_summary(results)
    (options.output / "summary.md").write_text(markdown, encoding="utf-8")
    print(markdown, end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
