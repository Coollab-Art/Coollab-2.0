"""Runs a `cargo test` command, and when a test hangs, prints every thread's stack of the test
binary running it, then fails.

A test is taken as hung once libtest says it "has been running for over 60 seconds" and it still
has not finished `GRACE_SECONDS` later. Its stacks are read with gdb on Linux and lldb on macOS,
under sudo: attaching to a process that is not one's child needs it on both runners.

Usage: python test_with_hang_dump.py cargo test --workspace ...
"""

import re
import subprocess
import sys
import threading
import time

GRACE_SECONDS = 240

RUNNING_LONG = re.compile(r"test (\S+) has been running for over 60 seconds")
FINISHED = re.compile(r"test (\S+) \.\.\. ")


def main() -> int:
    command = sys.argv[1:]
    process = subprocess.Popen(
        command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace"
    )
    running_long: dict[str, float] = {}
    finished: set[str] = set()
    lock = threading.Lock()
    hung = threading.Event()

    def watch() -> None:
        while process.poll() is None:
            time.sleep(10)
            with lock:
                overdue = [
                    name
                    for name, since in running_long.items()
                    if name not in finished and time.monotonic() - since > GRACE_SECONDS
                ]
            if overdue:
                print(f"::error::hung: {', '.join(overdue)}", flush=True)
                dump_test_binaries()
                hung.set()
                # The test binary holds the pipe open too: killing cargo alone would leave the
                # loop below reading.
                subprocess.run(["pkill", "-f", "target/debug/deps/"])
                process.kill()
                return

    threading.Thread(target=watch, daemon=True).start()
    assert process.stdout is not None
    for line in process.stdout:
        sys.stdout.write(line)
        sys.stdout.flush()
        with lock:
            if match := RUNNING_LONG.search(line):
                running_long.setdefault(match.group(1), time.monotonic())
            elif match := FINISHED.search(line):
                finished.add(match.group(1))
    code = process.wait()
    return 1 if hung.is_set() else code


def dump_test_binaries() -> None:
    found = subprocess.run(
        ["pgrep", "-f", "target/debug/deps/"], capture_output=True, text=True
    ).stdout.split()
    for pid in found:
        print(f"===== stacks of process {pid} =====", flush=True)
        if sys.platform == "darwin":
            debugger = ["sudo", "lldb", "--batch", "-p", pid, "-o", "thread backtrace all"]
        else:
            debugger = ["sudo", "gdb", "-batch", "-ex", "thread apply all bt", "-p", pid]
        subprocess.run(debugger, timeout=300)


if __name__ == "__main__":
    sys.exit(main())
