"""Run on the host, never in the container. One networkless official CLI.

No shell, project, credentials parser, writable account mount or model prompt.
The host helper owns cleanup independently of the requesting window. Only
allowlisted catalog metadata crosses its stdout. No raw stderr or diagnostics.
"""
import json
import os
import re
import secrets
import signal
import subprocess as sp
import sys
import time

ACCOUNT = "cc101-home"
HOME = "/home/dev/.claude"
LIMIT = 1024 * 1024
FLAGS = [
    "--print", "--verbose", "--input-format", "stream-json",
    "--output-format", "stream-json", "--no-session-persistence",
    "--tools", "", "--strict-mcp-config", "--disable-slash-commands",
    "--setting-sources", "user", "--settings", '{"disableAllHooks":true}',
]
INSPECT = ('[{{json .Image}},{{json .Path}},{{json .Args}},'
           '{{json .HostConfig.ReadonlyRootfs}},{{json .HostConfig.NetworkMode}},'
           '{{json .HostConfig.AutoRemove}},{{json .HostConfig.Tmpfs}},'
           '{{json .State.Status}},{{json .Config.WorkingDir}},'
           '[{{range .Mounts}}[{{json .Type}},{{json .Name}},'
           '{{json .Destination}},{{json .RW}}],{{end}}null]]')


def checked(data, image):
    img, entry, args, ro, net, auto, tmp, state, cwd, mounts = data
    return (img == image and entry == "claude" and args == FLAGS
            and ro is True and net == "none" and auto is True
            and tmp == {"/tmp": "rw,noexec,nosuid,size=64m"}
            and state == "created" and cwd == "/tmp"
            and mounts == [["volume", ACCOUNT, HOME, False], None])


def project(raw):
    if len(raw) > LIMIT:
        raise ValueError()
    for line in raw.splitlines():
        row = json.loads(line)
        if row.get("type") != "control_response":
            continue
        reply = row["response"]
        if reply.get("request_id") != "catalog" or reply.get("subtype") != "success":
            raise ValueError()
        data = reply["response"]
        models = data["models"]
        if not isinstance(models, list) or not 1 < len(models) <= 128:
            raise ValueError()
        fields = ("value", "resolvedModel", "displayName", "overflow",
                  "supportsEffort", "supportedEffortLevels")
        return {"version": data["claude_code_version"],
                "models": [{k: m[k] for k in fields if k in m} for m in models]}
    raise ValueError()


def probe(host, image, timeout=10):
    if not host.startswith("unix:///") or not re.fullmatch(r"sha256:[0-9a-f]{64}", image):
        raise ValueError()
    owner = os.getppid()
    name = "herdr-models-" + secrets.token_hex(16)
    deadline = time.monotonic() + timeout
    docker = ["docker", "--host", host]

    def run(*args, body=b""):
        if os.getppid() != owner:
            raise InterruptedError()
        return sp.run([*docker, *args], input=body, stdout=sp.PIPE, stderr=sp.DEVNULL,
                      check=True, timeout=max(.01, deadline - time.monotonic())).stdout

    def stop(*_):
        raise InterruptedError()

    for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(sig, stop)

    # Docker otherwise silently creates a missing volume.
    if run("volume", "inspect", "--format", "{{.Name}}", ACCOUNT).strip() != ACCOUNT.encode():
        raise ValueError()
    cid = None
    try:
        created = run(
            "create", "--rm", "-i", "--name", name, "--pull=never",
            "--network=none", "--read-only", "--log-driver=none",
            "--user", "1000", "--cap-drop=ALL", "--security-opt=no-new-privileges",
            "--pids-limit=64", "--memory=768m", "--workdir", "/tmp",
            "--tmpfs", "/tmp:rw,noexec,nosuid,size=64m",
            "--mount", f"type=volume,src={ACCOUNT},dst={HOME},readonly,volume-nocopy",
            "--env", "CLAUDE_CONFIG_DIR=" + HOME,
            "--entrypoint", "claude", image, *FLAGS,
        ).strip().decode("ascii")
        if not re.fullmatch(r"[0-9a-f]{64}", created):
            raise ValueError()
        cid = created
        config = json.loads(run("container", "inspect", "--format", INSPECT, cid))
        if not checked(config, image):
            raise ValueError()
        msg = {"type": "control_request", "request_id": "catalog",
               "request": {"subtype": "initialize"}}
        raw = run("start", "-ai", cid, body=json.dumps(msg).encode() + b"\n")
        return project(raw)
    finally:
        for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
            signal.signal(sig, signal.SIG_IGN)
        # Use the full immutable id once known. The random name also covers
        # cancellation during create, before the client has received its id.
        for _ in range(3):
            try:
                sp.run([*docker, "rm", "-f", cid or name], stdin=sp.DEVNULL,
                       stdout=sp.DEVNULL, stderr=sp.DEVNULL, timeout=.6)
                remaining = sp.check_output([*docker, "ps", "-aq", "--no-trunc",
                    "--filter", "name=^/" + name + "$"], stderr=sp.DEVNULL, timeout=.5)
                if not remaining.strip():
                    break
            except sp.SubprocessError:
                pass
            time.sleep(.05)
        else:
            raise RuntimeError()


if __name__ == "__main__":
    if len(sys.argv)!=4 or not re.fullmatch(r'cc[1-9][0-9]{0,13}-home',sys.argv[3]):
        sys.exit(2)
    ACCOUNT=sys.argv[3]
    try:
        print(json.dumps(probe(*sys.argv[1:3]), separators=(",", ":")))
    except Exception:
        sys.exit(1)
