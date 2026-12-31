#!/usr/bin/env python3
"""Real WK page, bundled CLI and desktop-reader; only session metadata is simulated."""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time


def metadata(server, root, count):
    agents = []
    for n in range(count):
        agents.append(dict(workspace_id="w", pane_id=f"p{n}", terminal_id=f"term_{n}",
                           agent="pi", agent_status="idle",
                           agent_session=dict(agent="pi", source="herdr:pi", kind="id",
                                              value="fixture-native" if n == 0 else f"offline-{n}")))
    snapshot = dict(workspaces=[dict(workspace_id="w", label="Fixture")],
                    panes=[dict(**a, cwd=str(root)) for a in agents], agents=agents)
    while True:
        try:
            stream, _ = server.accept()
        except OSError:
            return
        with stream:
            q = json.loads(stream.makefile("rb").readline())
            if q["method"] == "ping":
                result = dict(type="pong", version="test", protocol=22)
            elif q["method"] == "pane.process_info":
                result = dict(process_info=dict(pane_id=q["params"]["pane_id"],
                                                foreground_process_group_id=os.getpid()))
            elif q["method"] == "session.snapshot":
                result = dict(type="session_snapshot", snapshot=snapshot)
            else:
                raise AssertionError("unexpected public method")
            stream.sendall((json.dumps(dict(id=q["id"], result=result)) + "\n").encode())


def run(target, count):
    with tempfile.TemporaryDirectory(prefix="my-", dir="/tmp") as tmp:
        root = Path(tmp).resolve()
        name = "desktop-probe-" + str(os.getpid())
        exe = root / "Contents/MacOS"
        exe.mkdir(parents=True)
        (root / ".desktop-test-only").touch()
        (root / "state").mkdir()
        ui = Path(__file__).resolve().parents[2] / "ui"
        dest = root / "Contents/Resources/ui"
        dest.mkdir(parents=True)
        for d in ["js", "css", "vendor"]:
            shutil.copytree(ui / d, dest / d)
        shutil.copyfile(ui / "index.html", dest / "index.html")
        shutil.copy2(target / "herdr", exe / "herdr")
        shutil.copy2(target / "examples/window_probe", exe / "probe")
        folder = root / ".pi/agent/sessions/fixture"
        folder.mkdir(parents=True)
        path = folder / "fixture.jsonl"
        with path.open("w") as file:
            def write(data):
                file.write(json.dumps(data) + "\n")
            write(dict(type="session", version=3, cwd=str(root), id="fixture-native"))
            for n in range(5000):
                write(dict(type="message", id=str(n), parentId=str(n-1) if n else None,
                           message=dict(role="assistant" if n % 2 else "user",
                                        content="synthetic-initial" if n == 4999 else "fixture")))
        app_dir = "herdr-dev" if target.name == "debug" else "herdr"
        socket_dir = root / "config" / app_dir / "sessions" / name
        socket_dir.mkdir(parents=True)
        env = dict(HOME=str(root), PATH="/usr/bin:/bin:/usr/sbin:/sbin", SHELL="/bin/sh",
                   XDG_CONFIG_HOME=str(root / "config"), XDG_STATE_HOME=str(root / "state"),
                   DESKTOP_PROBE_READER="1", DESKTOP_PROBE_STARTUP="1")
        with socket.socket(socket.AF_UNIX) as server:
            server.bind(str(socket_dir / "herdr.sock"))
            server.listen()
            threading.Thread(target=metadata, args=(server,root,count), daemon=True).start()
            baseline = path.stat().st_size
            for trial in ["fresh", "reopen"]:
                with path.open("ab") as file:
                    file.truncate(baseline)
                start = time.monotonic()
                with subprocess.Popen([exe / "probe", "--session", name], env=env,
                                      text=True, stdout=subprocess.PIPE) as p:
                    launch = p.stdout.readline().strip()
                    assert launch == "probe_start"
                    print(f"process_start_ms={(time.monotonic()-start)*1000:.0f}",flush=True)
                    tree = p.stdout.readline().strip()
                    assert tree.startswith("tree_dom_ms="), "missing project tree"
                    print(f"{trial} {tree} launch_to_tree_ms={(time.monotonic()-start)*1000:.0f}", flush=True)
                    ready = p.stdout.readline().strip()
                    assert ready.startswith("reader_ready_ms="), "missing initial page"
                    ms = (time.monotonic()-start)*1000
                    with path.open("a") as file:
                        write(dict(type="message",id="next",parentId="4999",
                                   message=dict(role="assistant",content="synthetic-append")))
                    result = p.communicate(timeout=20)[0].strip()
                    assert p.returncode == 0 and result == "reader=ok"
                    print(f"{count} synthetic panes, 5000 rows: {ready}, launch to DOM {ms:.0f} ms; patch/list/search/open/read/close passed")


for n in (1, 15):
    run(Path(sys.argv[1]), n)
