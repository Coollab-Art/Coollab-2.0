"""Runs a program under cdb, so that dying of an unhandled exception (an access violation in a test
binary) prints the faulting thread's stack and every thread's, instead of leaving only an exit
code. Returns the program's exit code, the exception's for a crash.

Windows only. Windows Error Reporting writes no dump on the GitHub runners, whose job object ends
a process on an unhandled exception before WER sees it; a debugger gets the exception first, and
attaching one to a running process kept it from exiting, so cdb launches it. cdb comes with the
Windows SDK's Debugging Tools on the runner image (locally, WinDbg's `cdbX64.exe` alias does too);
without it, the program runs alone. The program's PDBs are found through the path it records.

Usage, as cargo's runner or directly:
  CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER="python <this script>" cargo test ...
  python run_with_crash_stacks.py ./target/debug/tests --verbose
"""

import os
import shutil
import subprocess
import sys

SDK_CDB = r"C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe"

# `sxd` breaks only on the second chance, when nothing handled the exception, and `gn` hands it
# back so the program dies of it with its own exit code; `out` is the program's
# OutputDebugString, which the GPU drivers fill.
ON_CRASH = ".echo ===== crashed, the faulting thread then every thread =====; kn 100; ~*kn 100; gn"
COMMANDS = f'sxi out; sxd -c2 "{ON_CRASH}" av; sxd -c2 "{ON_CRASH}" sov; sxd -c2 "{ON_CRASH}" ii; g'
NOISE = ("ModLoad:", "NatVis script")


def main() -> int:
    cdb = shutil.which(SDK_CDB) or shutil.which("cdbX64.exe")
    if cdb is None:
        print(f"::warning::no cdb: {sys.argv[1]} runs without crash stacks.", flush=True)
        return subprocess.run(sys.argv[1:]).returncode
    # -G: no break when the program exits; -lines: file and line in the stacks. The program
    # writes to the same pipe, its output passed on; of cdb's, only what follows the initial
    # command, without its module loads.
    # A program launched under a debugger gets the debug heap, which slows allocating code many
    # times over (WARP compiling a shader), unless told not to.
    debugger = subprocess.Popen(
        [cdb, "-G", "-lines", "-c", COMMANDS, *sys.argv[1:]],
        env=dict(os.environ, _NO_DEBUG_HEAP="1"),
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    )
    assert debugger.stdout is not None
    started = False
    for line in debugger.stdout:
        if started and not line.startswith(NOISE):
            sys.stdout.write(line)
            sys.stdout.flush()
        started = started or "Reading initial command" in line
    return debugger.wait()


if __name__ == "__main__":
    sys.exit(main())
