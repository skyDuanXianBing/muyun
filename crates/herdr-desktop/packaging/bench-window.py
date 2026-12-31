#!/usr/bin/env python3
"""Opt-in, isolated macOS smoke/bench. Never attaches to a running user's server.
Build --release -p herdr-desktop --example window_probe and package the app.
Usage: python3 bench-window.py target/release target/Muyun.app
"""
import base64
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time


def ps(pid, field):
    return subprocess.check_output(["/bin/ps", "-p", str(pid), "-o", field + "="], text=True).strip()


def cpu_secs(pid):
    parts = ps(pid, "time").split(":")
    return sum(float(part) * 60 ** i for i, part in enumerate(reversed(parts)))


def sample(args, env):
    t = time.monotonic()
    with subprocess.Popen(args, env={**env, "DESKTOP_PROBE_SAMPLE": "1"},
                          stdout=subprocess.PIPE, text=True) as child:
        ready = child.stdout.readline().strip()
        ms = (time.monotonic() - t) * 1000
        assert ready.startswith("ready_ms="), "UI did not initialize"
        time.sleep(1)
        start = cpu_secs(child.pid)
        t = time.monotonic()
        rss = []
        for _ in range(6):
            time.sleep(1)
            rss.append(int(ps(child.pid, "rss")))
        cpu = (cpu_secs(child.pid) - start) / (time.monotonic() - t) * 100
        assert child.wait(timeout=5) == 0
        print(f"cold to rendered DOM={ms:.0f} ms; {ready}; host CPU={cpu:.2f}% "
              f"RSS={sum(rss)/len(rss)/1024:.2f} MiB (WebKit XPC processes excluded)")


def main(release, app):
    with tempfile.TemporaryDirectory(prefix="window-probe-", dir="/tmp") as tmp:
        home = Path(tmp).resolve()
        exe = home / "Contents/MacOS"
        exe.mkdir(parents=True)
        (home / ".desktop-test-only").touch()
        (home / "config").mkdir()
        (home / "state").mkdir()
        shutil.copytree(app / "Contents/Resources/ui", home / "Contents/Resources/ui")
        shutil.copy2(app / "Contents/MacOS/herdr", exe / "herdr")
        shutil.copy2(release / "examples/window_probe", exe / "probe")
        env = dict(HOME=str(home), XDG_CONFIG_HOME=str(home / "config"),
                   XDG_STATE_HOME=str(home / "state"), PATH="/usr/bin:/bin:/usr/sbin:/sbin",
                   SHELL="/bin/sh")
        args = [str(exe / "probe"), "--session", "desktop-probe-" + str(os.getpid())]
        sample(args, env)
        # Only the offline test controller receives these synthetic keystrokes.
        shutil.copyfile(Path(__file__).parent / "probe/fixture.py", exe / "herdr")
        (exe / "herdr").chmod(0o700)
        subprocess.run(args, env={**env, "DESKTOP_PROBE_NATIVE": "1"}, check=True, timeout=18)
        for _ in range(30):
            if (home / "released").exists():
                break
            time.sleep(.05)
        assert (home / "committed").read_text() == "1"
        assert (home / "released").exists()
        print("synthetic controller: one IME commit; released")
        # The test page is copied only into the temporary probe tree, never the app.
        (home / "pixel.bin").write_bytes(base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+sVaQAAAAASUVORK5CYII="))
        for name in ("index.html", "probe.js"):
            shutil.copyfile(Path(__file__).parent / "probe" / name,
                            home / "Contents/Resources/ui" / name)
        subprocess.run(args, env=env, check=True, timeout=18)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
