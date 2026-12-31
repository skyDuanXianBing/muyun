#!/usr/bin/python3
"""Synthetic, private helper for window_probe. Never touches a socket or user data."""
import base64
import json
import os
import sys
from pathlib import Path

home = Path(os.environ["HOME"])
assert (home / ".desktop-test-only").exists()
assert sys.argv[1] == "--session" and sys.argv[2].startswith("desktop-probe-")
args = sys.argv[3:]
session = dict(id="s", title="sample", projectId="w", source="pi", live=True, state="idle", updatedAt=1)
binding = dict(session_id="s", workspace_id="w", pane_id="p", terminal_id="term_sample")


def emit(**frame):
    print(json.dumps(frame), flush=True)


if args == ["api", "snapshot"]:
    emit(result={"snapshot": {"workspaces": [{"workspace_id":"w", "label":"sample"}],
                              "panes":[{"workspace_id":"w", "cwd":str(home)}]}})
elif args == ["desktop-tags"]:
    emit(tags=[], colors={})
elif args == ["desktop-reader"]:
    for line in sys.stdin:
        q = json.loads(line)
        result = {
            "projects.set": {"version": 1},
            "agents.list": {"agents":[session], "bindings":[binding]},
            "history.list": {"items":[session]},
            "transcript.read": {"session":session, "binding":"v", "seq":0, "messages":[]},
        }.get(q["method"], {})
        emit(id=q["id"], ok=True, result=result)
elif args[:4] == ["terminal", "session", "control", "term_sample"]:
    assert "--takeover" not in args
    emit(type="terminal.frame", full=True, seq=1, encoding="ansi",
         bytes=base64.b64encode("sample 中文".encode()).decode())
    for line in sys.stdin:
        q = json.loads(line)
        if q["type"] == "terminal.input":
            assert base64.b64decode(q["bytes"]) == "中文😀".encode()
            with open(home / "committed", "a") as f:
                f.write("1")
        if q["type"] == "terminal.release":
            (home / "released").touch()
            break
else:
    sys.exit(2)
