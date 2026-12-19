"""Runs a program under cdb, so that dying of an access violation, a stack overflow or an illegal
instruction (in a test binary) prints the faulting thread's stack and every thread's, instead of
leaving only an exit code. Returns the program's exit code, the exception's for a crash.

On Windows only: elsewhere, and without cdb, the program runs alone. Windows Error Reporting writes
no dump on the GitHub runners, whose job object ends a process on an unhandled exception before
WER sees it; a debugger gets the exception first, and attaching one to a running process kept it
from exiting, so cdb launches it. cdb comes with the Windows SDK's Debugging Tools on the runner
image (locally, WinDbg's `cdbX64.exe` alias does too). The program's PDBs are found through the
path it records.

Usage, as cargo's runner (with an absolute path: cargo runs each test binary from its package's
folder) or directly:
  CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER="python <absolute path of this script>" cargo test ...
  python run_with_crash_stacks.py ./target/debug/tests --verbose
"""

import os
import shutil
import subprocess
import sys

SDK_CDB = r"C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe"

# `sxd` breaks only on the second chance, when nothing handled the exception, and `gn` hands it
# back so the program dies of it with its own exit code; `sxi out` ignores the program's
# OutputDebugString, which the GPU drivers flood.
ON_CRASH = ".echo ===== crashed, the faulting thread then every thread =====; kn 100; ~*kn 100; gn"
CRASHES = ("av", "sov", "ii")
INITIAL_COMMANDS = "; ".join(
    ["sxi out", *(f'sxd -c2 "{ON_CRASH}" {crash}' for crash in CRASHES), "g"]
)
NOISE_PREFIXES = ("ModLoad:", "NatVis script")
STARTED = "Reading initial command"


def main() -> int:
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    program = sys.argv[1:]
    if sys.platform != "win32":
        return subprocess.run(program).returncode
    cdb = SDK_CDB if os.path.isfile(SDK_CDB) else shutil.which("cdbX64.exe")
    if cdb is None:
        annotation = "::warning::" if os.environ.get("GITHUB_ACTIONS") else ""
        print(f"{annotation}no cdb: {program[0]} runs without crash stacks.", flush=True)
        return subprocess.run(program).returncode
    # -G: no break when the program exits; -lines: file and line in the stacks. The program
    # writes to the same pipe, its output passed on; of cdb's, only what follows the initial
    # command, without its module loads - all of it if the program never started.
    # A program launched under a debugger gets the debug heap, which slows allocating code many
    # times over (WARP compiling a shader), unless told not to.
    debugger = subprocess.Popen(
        [cdb, "-G", "-lines", "-c", INITIAL_COMMANDS, *program],
        env=dict(os.environ, _NO_DEBUG_HEAP="1"),
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        encoding="utf-8",
        errors="replace",
    )
    assert debugger.stdout is not None
    sys.stdout.reconfigure(errors="replace")
    before_start: list[str] | None = []
    for line in debugger.stdout:
        if before_start is not None:
            before_start.append(line)
            if STARTED in line:
                before_start = None
        elif not line.startswith(NOISE_PREFIXES):
            sys.stdout.write(line)
            sys.stdout.flush()
    if before_start is not None:
        sys.stdout.writelines(before_start)
    return debugger.wait()


if __name__ == "__main__":
    sys.exit(main())
