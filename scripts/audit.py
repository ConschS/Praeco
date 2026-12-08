#!/usr/bin/env python3
"""Run correctness probes and timing measurements against a temporary source copy.

Runs the permanent audit regressions (also included in cargo test) and reports
cold/cached reader, action, and metadata-load timings. No personal feeds or cache
are opened. Requires the locked Cargo dependencies to be available locally.
"""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--debug", action="store_true", help="use a debug build instead of release")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="praeco-audit-") as directory:
        scratch = Path(directory)
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copy2(ROOT / name, scratch / name)
        for name in ("src", "fixtures"):
            shutil.copytree(ROOT / name, scratch / name)
        command = ["cargo", "test", "--locked", "--offline"]
        if not args.debug:
            command.append("--release")
        command += ["--manifest-path", str(scratch / "Cargo.toml"), "regressions::",
                    "--", "--nocapture", "--test-threads=1"]
        environment = os.environ.copy()
        # Share compiled dependencies, not source files or user data.
        environment["CARGO_TARGET_DIR"] = str(ROOT / "target")
        print("Running permanent audit regressions and performance measurements.",
              flush=True)
        return subprocess.run(command, cwd=scratch, env=environment, check=False).returncode


if __name__ == "__main__":
    raise SystemExit(main())
