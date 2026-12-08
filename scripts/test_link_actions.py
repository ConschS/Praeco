#!/usr/bin/env python3
"""Linux PTY smoke test: safe arguments, read state, background and terminal return.

Run `cargo build && python3 scripts/test_link_actions.py`. Uses only temporary
local feeds/settings and fake programs; never invokes a browser or real media.
"""
import argparse
import fcntl
import html
import json
import os
from pathlib import Path
import pty
import select
import signal
import sqlite3
import struct
import subprocess
import sys
import tempfile
import termios
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default="target/debug/praeco")
    binary = str(Path(parser.parse_args().binary).resolve())
    with tempfile.TemporaryDirectory(prefix="praeco-links-") as directory:
        root = Path(directory)
        original = "https://example.test/watch?v=x&value=$(id);echo%20no"
        second = "https://example.test/second"
        feed = root / "feed.xml"
        feed.write_text(
            '<rss version="2.0"><channel><title>LINK TEST SOURCE</title><item>'
            '<guid>one</guid><title>Link action article</title>'
            f'<link>{html.escape(original)}</link><description><![CDATA['
            f'<p>Hello</p><a href="{second}">Second link</a>'
            ']]></description></item></channel></rss>'
        )
        urls, cache = root / "urls", root / "cache.sqlite3"
        urls.write_text(f"{feed}\n")
        common = ["--urls", str(urls), "--cache", str(cache)]
        subprocess.run([binary, "--update", *common], check=True, capture_output=True)
        capture, helper = root / "args.jsonl", root / "helper.py"
        helper.write_text(
            "import json, sys, time\n"
            "time.sleep(0.3)  # Simulate a silent, slow application startup.\n"
            "with open(sys.argv[1], 'a') as out:\n"
            "    out.write(json.dumps(sys.argv[2:]) + '\\n')\n"
            "print('CHILD_' + sys.argv[2].upper(), flush=True)\n"
            "if sys.argv[2] == 'wait': time.sleep(60)\n"
        )
        settings = root / "config.toml"
        text = ""
        for key, label, mode in [("v", "ok", "foreground"), ("V", "bg", "background"), ("x", "wait", "foreground")]:
            command = [sys.executable, str(helper), str(capture), label, "{url}"]
            text += f"[actions.{key}]\ncommand = {json.dumps(command)}\nmode = {json.dumps(mode)}\n"
        text += '[actions.f]\ncommand = ["/no/such/praeco-program", "{url}"]\n'
        settings.write_text(text)
        pid, fd = pty.fork()
        if pid == 0:
            os.execv(binary, [binary, *common, "--config", str(settings), "--no-images"])
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
        output = bytearray()
        finished = False

        def pump():
            if select.select([fd], [], [], 0.05)[0]:
                try:
                    output.extend(os.read(fd, 65536))
                except OSError:
                    pass

        def wait_for(predicate):
            deadline = time.monotonic() + 8
            while not predicate():
                assert time.monotonic() < deadline, bytes(output[-3000:])
                pump()

        def records():
            return [json.loads(line) for line in capture.read_text().splitlines()] if capture.exists() else []

        def raw_mode():
            return not termios.tcgetattr(fd)[3] & termios.ICANON

        def read_state():
            with sqlite3.connect(cache) as database:
                return database.execute("select read from entries").fetchone()[0]

        try:
            wait_for(lambda: b"LINK TEST SOURCE" in output)
            os.write(fd, b"\r")
            wait_for(lambda: b"Link action article" in output)
            os.write(fd, b"v")
            opening = f"Opening link in {Path(sys.executable).name}…".encode()
            wait_for(lambda: opening in output)
            wait_for(lambda: b"CHILD_OK" in output)
            # The acknowledgement must survive leaving the TUI and precede the
            # child's first output, not just flash on the alternate screen.
            handoff = output.index(b"\x1b[?1049l")
            assert output.index(opening, handoff) < output.index(b"CHILD_OK")
            wait_for(raw_mode)
            assert records() == [["ok", original]]  # URL wasn't shell-expanded.
            assert read_state() == 0  # Launching alone does not mark read.
            os.write(fd, b"\r")
            wait_for(lambda: read_state() == 1)
            os.write(fd, b"2V")
            wait_for(lambda: len(records()) == 2)
            assert records()[1] == ["bg", second]
            assert raw_mode()
            # A missing foreground executable must still restore the TUI.
            os.write(fd, b"f")
            wait_for(lambda: b"An error occurred" in output)
            assert raw_mode()
            os.write(fd, b"x")
            wait_for(lambda: b"CHILD_WAIT" in output)
            assert not raw_mode()
            os.write(fd, b"\x03")  # Interrupt the child, not Praeco.
            wait_for(raw_mode)
            os.write(fd, b"q")
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline:
                exited, status = os.waitpid(pid, os.WNOHANG)
                if exited:
                    finished = True
                    assert os.waitstatus_to_exitcode(status) == 0, bytes(output[-3000:])
                    break
                pump()
            assert finished, "Praeco did not quit after foreground handoff"
            assert termios.tcgetattr(fd)[3] & termios.ICANON
        finally:
            if not finished:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
            os.close(fd)
    print("Link-action PTY smoke test passed")


if __name__ == "__main__":
    main()
