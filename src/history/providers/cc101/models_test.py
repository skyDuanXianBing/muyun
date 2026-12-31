"""Synthetic Docker transcripts. Never touch a daemon or a login."""
import importlib.util
import json
from pathlib import Path
import subprocess as sp
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("models", Path(__file__).with_name("models.py"))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)

IMAGE = "sha256:" + "d" * 64
HOST = "unix:///example.sock"
CID = "a" * 64
MOUNT = ["volume", m.ACCOUNT, m.HOME, False]
VALID = [IMAGE, "claude", m.FLAGS, True, "none", True,
         {"/tmp": "rw,noexec,nosuid,size=64m"}, "created", "/tmp", [MOUNT, None]]


class Gate(unittest.TestCase):
    def exercise(self, config, interrupted=None, residual=False):
        calls = []

        def run(argv, **kw):
            op = argv[3]
            calls.append(op)
            if op == "start":
                self.assertEqual(argv[-1], CID)
                self.assertEqual(json.loads(kw["input"]), {
                    "type": "control_request", "request_id": "catalog",
                    "request": {"subtype": "initialize"}})
                if interrupted:
                    raise interrupted
                reply = {"claude_code_version": "1.2.3", "private": "omitted",
                         "models": [{"value": "default"}, {"value": "m", "private": "omitted"}]}
                out = json.dumps({"type": "control_response", "response": {
                    "request_id": "catalog", "subtype": "success", "response": reply}})
            else:
                out = {"volume": m.ACCOUNT, "create": CID, "container": json.dumps(config),
                       "rm": "", "ps": CID if residual else ""}[op]
            return sp.CompletedProcess(argv, 0, out.encode())

        with patch.object(m.sp, "run", run), patch.object(m.signal, "signal"):
            if config != VALID or interrupted or residual:
                with self.assertRaises((ValueError, InterruptedError, sp.TimeoutExpired, RuntimeError)):
                    m.probe(HOST, IMAGE)
            else:
                result = m.probe(HOST, IMAGE)
                self.assertNotIn("omitted", json.dumps(result))
        self.assertEqual(calls[:3], ["volume", "create", "container"])
        self.assertEqual(calls.count("start"), int(config == VALID))
        self.assertEqual(calls[-2:], ["rm", "ps"])
        self.assertEqual(calls.count("ps"), 3 if residual else 1)

    def test_must_not_start(self):
        for i, bad in [(0, "other"), (1, "sh"), (2, []), (3, False), (4, "bridge"),
                       (5, False), (6, {}), (7, "running"), (8, "/project"),
                       (9, [[*MOUNT[:3], True], None]), (9, [MOUNT, MOUNT, None])]:
            config = VALID.copy()
            config[i] = bad
            self.exercise(config)

    def test_always_check_removal(self):
        self.exercise(VALID)
        self.exercise(VALID, interrupted=InterruptedError())
        self.exercise(VALID, interrupted=sp.TimeoutExpired("start", 10))
        self.exercise(VALID, residual=True)


if __name__ == "__main__":
    unittest.main()
