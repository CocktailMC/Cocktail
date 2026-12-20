"""Local Docker Desktop or Linux Docker/Podman smoke test. Preload busybox:1.37.0."""
import argparse
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time

from acceptance_atd import Plane, PortAllocator, http_call

IMAGE = "busybox:1.37.0"
ROOT = Path(__file__).resolve().parents[1]
# Serve only a disposable readiness marker, never the mounted work directory.
COMMAND = """
mkdir -p /tmp/check
echo ready >/tmp/check/index.html
httpd -p 25565 -h /tmp/check
echo READY
trap 'echo TERM >> probe; exit 0' TERM
while :; do
    if read -t 1 line; then
        echo "reply-$line" | tee -a probe
        if [ "$line" = stop ]; then sleep 1; echo saved >> probe; exit 0; fi
    else sleep 0.1; fi
done
"""


def wait_for(check, label, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(0.25)
    raise RuntimeError(f"timeout waiting for {label}")


def engine_cli(engine, *args):
    if engine == "podman":
        cli = ["podman", "--remote", "--url", "unix://"+os.environ["XDG_RUNTIME_DIR"]+"/podman/podman.sock"]
    else:
        endpoint = "npipe:////./pipe/docker_engine" if os.name == "nt" else "unix:///var/run/docker.sock"
        cli = ["docker", "--host", endpoint]
    return subprocess.check_output(
        [*cli, *args],
        text=True, timeout=20
    ).strip()


def exercise(api, ports, root, unit, engine):
    port = ports.fresh()
    spec = dict(port=port, command="/bin/sh", args=["-c", COMMAND], memory_mib=512)
    if unit:
        base = "/system/units"
        work = root / "unit space"
        spec.update(engine=engine, image=IMAGE, container_port=25565, workdir=str(work))
        body = dict(name="docker-unit", kind="container", driver="container",
                    desired="inactive", spec=spec)
        start, stop = "/activate", "/deactivate"
    else:
        base = "/instances"
        body = dict(spec, name="docker-instance", core="vanilla", runtime=engine,
                    docker_image=IMAGE, eula_accepted=True)
        start, stop = "/start", "/stop"
    item = api("POST", base, body).json()
    key = item["id"]
    path = f"{base}/{key}"
    if unit:
        name = "cocktail-unit-" + "".join(c for c in key if c.isalnum())[:12]
    else:
        name = "cocktail-" + key[:8]
        work = root / item["spec"]["workdir"]
    probe = work / "probe"

    def exists():
        return name in engine_cli(engine, "ps", "-a", "--format", "{{.Names}}").splitlines()

    if exists():
        raise RuntimeError(f"container name already in use: {name}")
    for cycle in range(2):
        try:
            api("POST", path + start)
            wait_for(exists, f"{name} on {engine}")
            wait_for(lambda: http_call("GET", f"http://127.0.0.1:{port}/", timeout=1).text.strip() == "ready", "published port")
            for seq in range(2):
                marker = f"probe{cycle}-{seq}"
                action = "/actions/exec" if unit else "/command"
                command = f"echo reply-{marker} >> probe" if unit else marker
                api("POST", path + action, {"command": command})
                wait_for(lambda: probe.exists() and f"reply-{marker}" in probe.read_text(), "mounted output")
            if not unit:
                wait_for(lambda: f"reply-{marker}" in api("GET", path + "/logs").text, "console logs")
        finally:
            api("POST", path + stop)
        wait_for(lambda: not exists(), "container removal")
        expected = "TERM" if unit else "saved"
        if probe.read_text().splitlines().count(expected) != cycle + 1:
            raise RuntimeError(f"{name} did not finish graceful shutdown")
        print(f"PASS {name} cycle {cycle + 1}")
    api("DELETE", path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "dist/stage-win")
    parser.add_argument("--engine", choices=["docker", "podman"], default="docker")
    args = parser.parse_args()
    binaries = args.bin_dir.resolve()
    if os.getenv("DOCKER_HOST") or os.getenv("CONTAINER_HOST") or os.getenv("DOCKER_CONTEXT"):
        raise RuntimeError("requires the default local endpoint")
    if args.engine == "podman" and not (sys.platform == "linux" and os.getenv("XDG_RUNTIME_DIR")):
        raise RuntimeError("requires a local Linux user Podman socket")
    suffix = ".exe" if os.name == "nt" else ""
    control = binaries / ("cocktail-control" + suffix)
    subprocess.run([control, "--verify-components"], check=True, cwd=binaries)
    engine_cli(args.engine, "image", "inspect", IMAGE)
    ports = PortAllocator()
    work_parent = ROOT / "target" / "docker-tests"
    work_parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="cocktail docker ", dir=work_parent) as tmp:
        root = Path(tmp)
        plane = Plane(control, binaries / ("cocktail-init" + suffix), root, binaries / "web",
                      ports.fresh(), root / "control.log")
        headers = {}

        def api(method, path, body=None):
            res = http_call(method, plane.base + "/api/v1" + path, headers=headers, body=body)
            if not res.status or not 200 <= res.status < 300:
                raise RuntimeError(f"{method} {path}: {res.status} {res.text[:400]}")
            return res

        try:
            ok, why = plane.start()
            if not ok:
                raise RuntimeError(why)
            auth = api("POST", "/setup", dict(username="docker_test", panel_name="Smoke",
                        password="Aa1!" + secrets.token_hex(16))).json()
            headers.update({"Authorization": "Bearer " + auth["token"],
                            "X-Cocktail-CSRF": auth["csrf_token"]})
            if args.engine == "docker":
                status = api("GET", "/docker/status").json()
                if not status["available"] or IMAGE not in api("GET", "/docker/images").text:
                    raise RuntimeError(f"Docker or image not available: {status}")
            for unit in [False, True]:
                exercise(api, ports, root, unit, args.engine)
        finally:
            plane.stop()


if __name__ == "__main__":
    main()
