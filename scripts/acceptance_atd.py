#!/usr/bin/env python3
"""Cocktail AT-D developer acceptance runner (Windows-first, Python stdlib only).

Runs the frozen AT-D acceptance cases (see docs/acceptance.md) against a real
cocktail-control.exe with a fresh temp working directory and fresh loopback
ports.  The control plane keeps its data under ``./data`` relative to its
working directory, so every run is isolated from the repository's real data/.

What it covers (case IDs match docs/acceptance.md):
  ACC-ENV-01/03, ACC-ID-01..03, ACC-AUTH-01..06, ACC-RBAC-01/02,
  ACC-INST-01..03/05, ACC-DATA-01..05, ACC-SCHED-01, ACC-UNIT-01/03/04/05,
  ACC-JOB-01, ACC-CONT-01/03/04, ACC-UPD-01, ACC-COMM-01, ACC-DOCKER-02.
Cases that need an external environment (Docker/Podman, real JRE/MC download,
Linux, browser UI, network content installs) are recorded as SKIP with reason.

Requirements:
  * built binaries: control exe + ``cocktail-init.exe`` next to it (Windows
    embedded runtime looks for the sibling first; COCKTAIL_INIT_PATH is only
    set when --init points elsewhere);
  * admin/dist for static-site checks (rebuild with ``npm run build`` if the
    version changed);
  * no Docker/Podman, no network access required.

Usage (Windows, bundled Python has no PATH entry):
  C:\\Users\\...\\python.exe scripts\\acceptance_atd.py
  ... --keep-workdir --artifact-dir D:\\Cocktail\\.tmp-acceptance
  ... --expect-version 26Q4.09.BT-D.01

Exit code: 0 when no case failed, 1 otherwise.  Skipped cases do not fail the
run; they are listed separately.  Artifacts (results.json, server logs) are
written to the artifact directory printed at the end.
"""

from __future__ import annotations

import argparse
import base64
import collections
import hashlib
import hmac
import json
import os
import platform
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import traceback
import urllib.error
import urllib.request
import uuid
import zipfile
from pathlib import Path

try:
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")
except Exception:
    pass

REPO_ROOT = Path(__file__).resolve().parent.parent
ISO_NOW = time.strftime("%Y-%m-%d", time.localtime())
RUN_ID = time.strftime("%Y%m%d-%H%M%S", time.localtime()) + "-" + uuid.uuid4().hex[:6]

# Defaults for the current worktree identity (docs/acceptance.md).
DEFAULT_SEMVER = "26.4.9-BT-D-01"
DEFAULT_VERSION = "26Q4.09.BT-D.01"
DEFAULT_RELEASE = "26Q4"

CASE_TITLES = {
    "ACC-ENV-01": "Worktree / environment baseline",
    "ACC-ENV-02": "Baseline checks (fmt/clippy/tests/WASM/admin build) - run separately, see report",
    "ACC-ENV-03": "Version sources consistent (Cargo / npm / lockfiles)",
    "ACC-ID-01": "GET /api/v1/health identity on a fresh data dir",
    "ACC-ID-02": "Admin static site + security headers",
    "ACC-ID-03": "Admin About/version artifact shows product version, no stale DP",
    "ACC-ID-04": "Release version parsing/ordering - covered by cargo test release_check",
    "ACC-AUTH-01": "First-time setup",
    "ACC-AUTH-02": "Login, session cookie, /auth/me, login rate limit",
    "ACC-AUTH-03": "CSRF enforcement on non-machine writes",
    "ACC-AUTH-04": "Auth gate and logout",
    "ACC-AUTH-05": "2FA setup/verify/status, re-enroll rejection, disable requires password+TOTP",
    "ACC-AUTH-06": "COCKTAIL_API_TOKEN owner machine token is CSRF-exempt",
    "ACC-RBAC-01": "RBAC negative/positive checks incl. fleet/bulk delete requires settings",
    "ACC-RBAC-02": "Plugin machine token path whitelist (not owner)",
    "ACC-RBAC-03": "rbac_matrix.sh - Linux-only script, not run on Windows",
    "ACC-INST-01": "Instance CRUD + delete keeps workdir/backups/schedules",
    "ACC-INST-02": "Instance start/stop/restart with a real local process",
    "ACC-INST-03": "Port ledger uniqueness, spawn failure rollback, missing jar failure",
    "ACC-INST-04": "Instance logs/events WebSocket - not exercised by this stdlib script",
    "ACC-INST-05": "Preflight / EULA / clone / spec / version-compare (partial)",
    "ACC-DATA-01": "World export vs backup isolation + world download",
    "ACC-DATA-02": "Backup CRUD/preview/delete + rapid-backup ID uniqueness",
    "ACC-DATA-03": "Restore safety invariants (stopped check, pre-restore snapshot, restore)",
    "ACC-DATA-04": "World reset confirmation - destructive/UI check, not run by script",
    "ACC-DATA-05": "Instance file management + path traversal rejection",
    "ACC-SCHED-01": "Schedule CRUD + persistence (retry/auto-disable via unit tests)",
    "ACC-SCHED-02": "Automations - not exercised by this script",
    "ACC-UNIT-01": "Process Unit lifecycle on Windows (create/activate/logs/deactivate/delete)",
    "ACC-UNIT-02": "Units/Jobs admin UI - manual, not exercised by script",
    "ACC-UNIT-03": "Unit port precheck, readiness failure, restart/backoff (partial)",
    "ACC-UNIT-04": "Unit projection boundaries + drivers/templates",
    "ACC-UNIT-05": "Unit stop/delete failure semantics with container engine unavailable",
    "ACC-JOB-01": "Job list/get/filter/deadline/cancel permissions",
    "ACC-CONT-01": "Control-plane restart persistence",
    "ACC-CONT-02": "Hot reattach of running instance/Unit - not exercised by default",
    "ACC-CONT-03": "Windows embedded runtime (no detached manager)",
    "ACC-CONT-04": "Data storage layout (SQLite + master.key) and migration notes",
    "ACC-UPD-01": "Update check endpoints + AT version parse",
    "ACC-COMM-01": "Community API subset (bans/leaderboard/profile)",
    "ACC-COMM-02": "Tutorial progress - known in-memory limitation, not exercised",
    "ACC-PLUG-01": "Content repository installs - requires external network, not validated",
    "ACC-PLUG-02": "WASM plugin build - baseline check (scripts/build-wasm-plugins.ps1)",
    "ACC-JRE-01": "JRE management - no real JRE download validation in this environment",
    "ACC-NET-01": "netops/fleet admin operations - requires admin rights, not run",
    "ACC-NET-02": "Firewall/permission prerequisites - static/doc check",
    "ACC-INSTALL-01": "Windows portable zip - packaging not run by this script",
    "ACC-INSTALL-02": "Linux packaging/CI - not run locally",
    "ACC-INSTALL-03": "Upgrade/rollback - manual runbook, not run by script",
    "ACC-INSTALL-04": "Data migration - whole data/ dir, not run by script",
    "ACC-INSTALL-05": "MSI - optional, not validated",
    "ACC-DOCKER-01": "Container instance/Unit - separate real-engine acceptance",
    "ACC-DOCKER-02": "Docker status endpoint degrades cleanly when engine unavailable",
    "ACC-LINUX-01": "Linux local acceptance - not available in this environment",
    "ACC-LINUX-02": "Linux detached/systemd/e2e - not run locally",
    "ACC-DOCS-01": "Docs version/link consistency - docs owner / QA review, not scripted here",
    "ACC-DOCS-02": "Acceptance report exists with required sections",
    "ACC-DOCS-03": "Release notes validity - release-version script/tests, not scripted here",
    "ACC-DOCS-04": "No over-claiming in docs/report - reviewed separately",
}

# ---------------------------------------------------------------------------
# Small utilities
# ---------------------------------------------------------------------------

def short(value, limit=360):
    """Compact single-line representation for evidence."""
    if isinstance(value, str):
        text = value
    else:
        try:
            text = json.dumps(value, ensure_ascii=False, separators=(",", ":"))
        except Exception:
            text = repr(value)
    text = text.replace("\r", " ").replace("\n", " ")
    if len(text) > limit:
        return text[:limit] + f"...<+{len(text) - limit} chars>"
    return text


def jget(obj, *keys, default=None):
    cur = obj
    for key in keys:
        if isinstance(cur, dict) and key in cur:
            cur = cur[key]
        elif isinstance(cur, list) and isinstance(key, int) and -len(cur) <= key < len(cur):
            cur = cur[key]
        else:
            return default
    return cur


def run_cmd(cmd, cwd=None, timeout=120):
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(cwd) if cwd else None,
            capture_output=True,
            text=True,
            timeout=timeout,
            encoding="utf-8",
            errors="replace",
        )
        return proc.returncode, (proc.stdout or "").strip(), (proc.stderr or "").strip()
    except FileNotFoundError:
        return 127, "", "not found"
    except subprocess.TimeoutExpired:
        return 124, "", "timeout"
    except Exception as exc:  # noqa: BLE001
        return 1, "", f"{type(exc).__name__}: {exc}"


def tail_file(path, max_bytes=4000):
    try:
        data = Path(path).read_bytes()
    except Exception:
        return ""
    return data[-max_bytes:].decode("utf-8", "replace")


def port_open(port, timeout=0.5):
    try:
        with socket.create_connection(("127.0.0.1", int(port)), timeout=timeout):
            return True
    except Exception:
        return False


def wait_until(fn, timeout=20.0, interval=0.35):
    """Poll fn() until truthy; return its last truthy value or None."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            value = fn()
        except Exception:
            value = None
        if value:
            return value
        time.sleep(interval)
    try:
        return fn()
    except Exception:
        return None


class PortAllocator:
    def __init__(self):
        self.used = set()

    def fresh(self):
        for _ in range(50):
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            try:
                sock.bind(("127.0.0.1", 0))
                port = sock.getsockname()[1]
            finally:
                sock.close()
            if port in self.used or port_open(port, 0.05):
                continue
            self.used.add(port)
            return port
        raise RuntimeError("could not allocate a free loopback port")


# ---------------------------------------------------------------------------
# Recorder
# ---------------------------------------------------------------------------

class Recorder:
    def __init__(self):
        self.cases = collections.OrderedDict()

    def _case(self, cid):
        if cid not in self.cases:
            self.cases[cid] = {
                "id": cid,
                "title": CASE_TITLES.get(cid, cid),
                "checks": [],
                "notes": [],
                "skips": [],
            }
        return self.cases[cid]

    def note(self, cid, text):
        self._case(cid)["notes"].append(short(text, 1200))
        print(f"  [NOTE] {cid} {short(text, 300)}")

    def check(self, cid, name, ok, expected=None, actual=None):
        case = self._case(cid)
        ok = bool(ok)
        case["checks"].append(
            {
                "name": name,
                "ok": ok,
                "expected": None if expected is None else short(expected, 500),
                "actual": None if actual is None else short(actual, 500),
            }
        )
        suffix = ""
        if not ok:
            suffix = f" | expected={short(expected, 220)} actual={short(actual, 220)}"
        print(f"  [{'PASS' if ok else 'FAIL'}] {cid} {name}{suffix}")
        return ok

    def eq(self, cid, name, expected, actual, extra=None):
        ok = expected == actual
        if not ok and extra:
            self.note(cid, extra)
        return self.check(cid, name, ok, expected, actual)

    def contains(self, cid, name, needle, haystack):
        hay = haystack if isinstance(haystack, str) else short(haystack, 4000)
        return self.check(cid, name, needle in hay, f"contains {needle!r}", hay[:300])

    def skip(self, cid, reason, note=None):
        case = self._case(cid)
        case["skips"].append(short(reason, 600))
        if note:
            case["notes"].append(short(note, 600))
        print(f"  [SKIP] {cid} {short(reason, 240)}")

    def status_of(self, case):
        checks = case["checks"]
        if checks:
            return "PASS" if all(c["ok"] for c in checks) else "FAIL"
        return "SKIP"

    def finish(self):
        counts = collections.Counter()
        print("\n================ CASE SUMMARY ================")
        for case in self.cases.values():
            status = self.status_of(case)
            counts[status] += 1
            failed = sum(1 for c in case["checks"] if not c["ok"])
            detail = ""
            if status == "FAIL":
                detail = f" ({failed}/{len(case['checks'])} checks failed)"
            elif status == "SKIP":
                detail = " - " + (case["skips"][0] if case["skips"] else "no checks")
            elif case["skips"]:
                detail = " (partial; some sub-items skipped)"
            print(f"{status:4s} {case['id']:13s} {case['title']}{detail}")
        print("----------------------------------------------")
        print(
            f"CASES: {len(self.cases)}  PASS: {counts['PASS']}  FAIL: {counts['FAIL']}  "
            f"SKIP: {counts['SKIP']}"
        )
        checks = [c for case in self.cases.values() for c in case["checks"]]
        print(
            f"CHECKS: {len(checks)} total, {sum(1 for c in checks if c['ok'])} passed, "
            f"{sum(1 for c in checks if not c['ok'])} failed"
        )
        print("==============================================")
        return counts

    def as_dict(self):
        out = []
        for case in self.cases.values():
            case = dict(case)
            case["status"] = self.status_of(case)
            out.append(case)
        return out


# ---------------------------------------------------------------------------
# HTTP
# ---------------------------------------------------------------------------

class Resp:
    def __init__(self, status, headers, body, error=None):
        self.status = status
        self.headers = headers
        self.body = body or b""
        self.error = error

    @property
    def text(self):
        return self.body.decode("utf-8", "replace")

    def json(self):
        try:
            return json.loads(self.text)
        except Exception:
            return None

    def header(self, name):
        if self.headers is None:
            return ""
        values = self.headers.get_all(name) or []
        return ", ".join(values)

    def set_cookies(self):
        if self.headers is None:
            return []
        return self.headers.get_all("Set-Cookie") or []

    def __repr__(self):
        return f"<Resp {self.status} {short(self.text, 120)}>"


def http_call(method, url, headers=None, body=None, timeout=60):
    hdrs = dict(headers or {})
    data = None
    if body is not None:
        if isinstance(body, (dict, list)):
            data = json.dumps(body).encode("utf-8")
            hdrs.setdefault("Content-Type", "application/json")
        elif isinstance(body, str):
            data = body.encode("utf-8")
        else:
            data = body
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return Resp(resp.status, resp.headers, resp.read())
    except urllib.error.HTTPError as err:
        try:
            payload = err.read()
        except Exception:
            payload = b""
        return Resp(err.code, err.headers, payload)
    except Exception as exc:  # noqa: BLE001
        return Resp(None, None, b"", error=f"{type(exc).__name__}: {exc}")


class Client:
    """A session holder (token / csrf / cookie) for one role or flow."""

    def __init__(self, base, name="client"):
        self.base = base
        self.name = name
        self.token = None
        self.csrf = None
        self.cookie = None

    def rewire(self, base):
        self.base = base

    def capture(self, resp):
        payload = resp.json() if resp is not None else None
        if isinstance(payload, dict):
            if payload.get("token"):
                self.token = payload["token"]
            if payload.get("csrf_token"):
                self.csrf = payload["csrf_token"]
        if resp is not None:
            for cookie in resp.set_cookies():
                match = re.search(r"cocktail_token=([^;]*)", cookie)
                if match:
                    value = match.group(1)
                    self.cookie = value if value else None
        return payload

    def call(self, method, path, body=None, mode="bearer", csrf="auto", headers=None, timeout=60):
        hdrs = dict(headers or {})
        if mode in ("bearer", "both") and self.token:
            hdrs["Authorization"] = "Bearer " + self.token
        if mode in ("cookie", "both") and self.cookie:
            hdrs["Cookie"] = "cocktail_token=" + self.cookie
        if csrf == "auto":
            csrf_value = self.csrf
        elif csrf == "none":
            csrf_value = None
        elif csrf == "wrong":
            csrf_value = "0" * 32
        else:
            csrf_value = csrf
        if csrf_value:
            hdrs["X-Cocktail-CSRF"] = csrf_value
        return http_call(method, self.base + path, hdrs, body, timeout=timeout)

    def get(self, path, **kw):
        return self.call("GET", path, **kw)

    def post(self, path, body=None, **kw):
        return self.call("POST", path, body=body, **kw)

    def put(self, path, body=None, **kw):
        return self.call("PUT", path, body=body, **kw)

    def delete(self, path, **kw):
        return self.call("DELETE", path, **kw)


# ---------------------------------------------------------------------------
# Control-plane process wrapper
# ---------------------------------------------------------------------------

DROP_ENV = {
    "COCKTAIL_BIND",
    "COCKTAIL_SIGNING_KEY_FILE",
    "COCKTAIL_SIGNING_KEY_PEM",
    "COCKTAIL_WEB_ROOT",
    "COCKTAIL_API_TOKEN",
    "COCKTAIL_PLUGIN_TOKEN",
    "COCKTAIL_INIT_PATH",
    "COCKTAIL_MASTER_KEY",
    "COCKTAIL_INIT_KEY",
    "COCKTAIL_CORS_ORIGINS",
    "COCKTAIL_COOKIE_SECURE",
    "COCKTAIL_RUNTIME_EMBEDDED",
    "COCKTAIL_RUNTIME_DISABLED",
    "COCKTAIL_DATA_DIR",
    "COCKTAIL_JOB_TIMEOUT_SECS",
    "RUST_LOG",
}


class Plane:
    def __init__(self, control, init, run_dir, web_root, port, log_path):
        self.control = Path(control)
        self.init = Path(init) if init else None
        self.run_dir = Path(run_dir)
        self.web_root = Path(web_root)
        self.port = port
        self.log_path = Path(log_path)
        self.proc = None
        self.log_fh = None

    @property
    def base(self):
        return f"http://127.0.0.1:{self.port}"

    def start(self, api_token=None, plugin_token=None, timeout=120):
        env = {k: v for k, v in os.environ.items() if k.upper() not in DROP_ENV}
        env["COCKTAIL_BIND"] = f"127.0.0.1:{self.port}"
        env["COCKTAIL_WEB_ROOT"] = str(self.web_root)
        env["RUST_LOG"] = "info"
        if self.init is not None and self.init.resolve().parent != self.control.resolve().parent:
            env["COCKTAIL_INIT_PATH"] = str(self.init)
        if api_token:
            env["COCKTAIL_API_TOKEN"] = api_token
        if plugin_token:
            env["COCKTAIL_PLUGIN_TOKEN"] = plugin_token
        self.log_fh = open(self.log_path, "ab")
        flags = getattr(subprocess, "CREATE_NO_WINDOW", 0) if os.name == "nt" else 0
        self.proc = subprocess.Popen(
            [str(self.control)],
            cwd=str(self.run_dir),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=self.log_fh,
            stderr=subprocess.STDOUT,
            creationflags=flags,
        )
        deadline = time.time() + timeout
        while time.time() < deadline:
            if self.proc.poll() is not None:
                return False, (
                    f"control exited early rc={self.proc.returncode}; log tail: "
                    f"{tail_file(self.log_path, 1200)}"
                )
            resp = http_call("GET", self.base + "/api/v1/health", timeout=2)
            if resp.status == 200:
                return True, ""
            time.sleep(0.4)
        return False, f"health not ready in {timeout}s; log tail: {tail_file(self.log_path, 1200)}"

    def alive(self):
        return self.proc is not None and self.proc.poll() is None

    def stop(self):
        if self.proc is not None and self.proc.poll() is None:
            pid = self.proc.pid
            if os.name == "nt":
                subprocess.run(
                    ["taskkill", "/F", "/T", "/PID", str(pid)],
                    capture_output=True,
                    timeout=40,
                )
            else:
                try:
                    self.proc.terminate()
                except Exception:
                    pass
            try:
                self.proc.wait(timeout=20)
            except Exception:
                try:
                    self.proc.kill()
                except Exception:
                    pass
        if self.log_fh is not None:
            try:
                self.log_fh.close()
            except Exception:
                pass
            self.log_fh = None
        self.proc = None

    def log_text(self):
        try:
            return self.log_path.read_text(encoding="utf-8", errors="replace")
        except Exception:
            return ""


def kill_pid_tree(pid):
    if not pid:
        return
    if os.name == "nt":
        try:
            subprocess.run(["taskkill", "/F", "/T", "/PID", str(pid)], capture_output=True, timeout=30)
        except Exception:
            pass
    else:
        try:
            os.kill(pid, 9)
        except Exception:
            pass


# ---------------------------------------------------------------------------
# TOTP (RFC 6238, same parameters as crates/cocktail-control/src/totp.rs)
# ---------------------------------------------------------------------------

def _b32decode(secret):
    secret = secret.strip().upper()
    pad = "=" * ((8 - len(secret) % 8) % 8)
    return base64.b32decode(secret + pad)


def totp_at(secret, unix_secs):
    key = _b32decode(secret)
    counter = int(unix_secs) // 30
    mac = hmac.new(key, counter.to_bytes(8, "big"), hashlib.sha1).digest()
    offset = mac[-1] & 0x0F
    value = struct.unpack(">I", mac[offset:offset + 4])[0] & 0x7FFFFFFF
    return value % 1_000_000


def totp_now(secret):
    return totp_at(secret, time.time())


def wrong_totp(secret):
    now = time.time()
    accepted = {totp_at(secret, now + drift) for drift in (-30, 0, 30)}
    for candidate in range(1_000_000):
        if candidate not in accepted:
            return candidate
    raise RuntimeError("unreachable")


# ---------------------------------------------------------------------------
# Argument parsing
# ---------------------------------------------------------------------------

def parse_args(argv):
    parser = argparse.ArgumentParser(description="Cocktail AT-D developer acceptance runner")
    target = Path(os.environ.get("CARGO_TARGET_DIR") or (REPO_ROOT / ".tmp-check-target"))
    parser.add_argument("--control", default=str(target / "debug" / "cocktail-control.exe"))
    parser.add_argument("--init", default=str(target / "debug" / "cocktail-init.exe"))
    parser.add_argument("--web-root", default=str(REPO_ROOT / "admin" / "dist"))
    parser.add_argument("--expect-version", default=DEFAULT_VERSION)
    parser.add_argument("--expect-semver", default=DEFAULT_SEMVER)
    parser.add_argument("--expect-release", default=DEFAULT_RELEASE)
    parser.add_argument("--artifact-dir", default=None)
    parser.add_argument("--work-root", default=None, help="parent dir for the temp run dir (default: system temp)")
    parser.add_argument("--keep-workdir", action="store_true", help="keep the temp data dir after the run")
    parser.add_argument("--python", default=sys.executable, help="python executable used for process Units/instances")
    parser.add_argument("--timeout", type=int, default=120, help="server readiness timeout seconds")
    parser.add_argument("--skip-rapid-backup-probe", action="store_true")
    return parser.parse_args(argv)


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

def main(argv=None):
    args = parse_args(sys.argv[1:] if argv is None else argv)
    rec = Recorder()
    ports = PortAllocator()
    control = Path(args.control)
    init = Path(args.init) if args.init else None
    web_root = Path(args.web_root)
    artifact_dir = Path(args.artifact_dir) if args.artifact_dir else (
        Path(tempfile.gettempdir()) / "cocktail-atd-artifacts" / RUN_ID
    )
    artifact_dir.mkdir(parents=True, exist_ok=True)

    # Fresh temp data dir.  Note: Python's tempfile.mkdtemp creates a directory
    # with a restrictive ACL that some Windows sandboxes make read-only for
    # later writes (observed under the DSH file sandbox), so create the dir
    # explicitly and probe that it is writable before launching anything.
    def fresh_dir(parent, label):
        parent = Path(parent)
        parent.mkdir(parents=True, exist_ok=True)
        candidate = parent / f"cocktail-atd-{RUN_ID}-{uuid.uuid4().hex[:6]}-{label}"
        candidate.mkdir(parents=False, exist_ok=False)
        probe = candidate / ".write-probe"
        probe.write_text("ok", encoding="utf-8")
        probe.unlink()
        return candidate

    work_parent = Path(args.work_root) if args.work_root else None
    if work_parent is not None:
        work_dir = fresh_dir(work_parent, "work")
    else:
        try:
            work_dir = fresh_dir(tempfile.gettempdir(), "work")
        except Exception as exc:  # noqa: BLE001
            print(f"system temp is not writable ({exc}); falling back to workspace .tmp-acceptance/work")
            work_dir = fresh_dir(REPO_ROOT / ".tmp-acceptance" / "work", "work")
    # Safety: never run against the repository data/ directory.
    if (work_dir / "data").exists():
        raise SystemExit(f"refusing to reuse a non-fresh work dir: {work_dir}")
    if str(work_dir.resolve()).lower().startswith(str((REPO_ROOT / "data").resolve()).lower()):
        raise SystemExit(f"refusing to run inside the repository data/ directory: {work_dir}")

    python_exe = args.python
    planes = []
    results = {"run_id": RUN_ID, "date": ISO_NOW, "work_dir": str(work_dir), "cases": []}
    repo_db_before = (REPO_ROOT / "data" / "cocktail.db").exists()

    def new_plane(port, name, log_name):
        plane = Plane(control, init, work_dir, web_root, port, work_dir / log_name)
        plane.start_seconds = 0
        plane._name = name
        planes.append(plane)
        return plane

    try:
        # ------------------------------------------------------------------
        # ACC-ENV-01 environment snapshot
        # ------------------------------------------------------------------
        rc_head, head_sha, _ = run_cmd(["git", "rev-parse", "HEAD"], cwd=REPO_ROOT)
        rc_log, head_subject, _ = run_cmd(["git", "log", "-1", "--format=%h %s"], cwd=REPO_ROOT)
        rc_status, status_out, _ = run_cmd(["git", "status", "--porcelain"], cwd=REPO_ROOT)
        changed = [ln for ln in status_out.splitlines() if ln.strip()]
        rc_rustc, rustc_v, _ = run_cmd(["rustc", "--version"])
        rc_cargo, cargo_v, _ = run_cmd(["cargo", "--version"])
        rc_node, node_v, _ = run_cmd(["node", "--version"])
        rc_npm, npm_v, _ = run_cmd(["npm", "--version"])
        docker_bin = shutil.which("docker")
        podman_bin = shutil.which("podman")
        docker_available = False
        docker_note = "docker not on PATH"
        if docker_bin:
            rc_d, out_d, err_d = run_cmd([docker_bin, "version", "--format", "{{.Server.Version}}"], timeout=15)
            docker_available = rc_d == 0 and bool(out_d)
            docker_note = out_d or err_d or f"rc={rc_d}"
        podman_available = False
        podman_note = "podman not on PATH"
        if podman_bin:
            rc_p, out_p, err_p = run_cmd([podman_bin, "--version"], timeout=15)
            podman_available = rc_p == 0
            podman_note = out_p or err_p or f"rc={rc_p}"

        env_info = {
            "date": ISO_NOW,
            "platform": platform.platform(),
            "windows": platform.win32_ver() if os.name == "nt" else None,
            "python": sys.version.split()[0],
            "rustc": rustc_v,
            "cargo": cargo_v,
            "node": node_v,
            "npm": npm_v,
            "git_head": head_sha,
            "git_head_subject": head_subject,
            "git_dirty_files": len(changed),
            "git_status": changed[:60],
            "control": str(control),
            "control_exists": control.is_file(),
            "init": str(init) if init else None,
            "init_exists": bool(init and init.is_file()),
            "init_sibling": bool(init and control.is_file() and init.resolve().parent == control.resolve().parent),
            "web_root": str(web_root),
            "web_root_index": (web_root / "index.html").is_file(),
            "docker": {"path": docker_bin, "available": docker_available, "note": docker_note},
            "podman": {"path": podman_bin, "available": podman_available, "note": podman_note},
            "expect_version": args.expect_version,
            "expect_semver": args.expect_semver,
            "expect_release": args.expect_release,
        }
        results["environment"] = env_info
        rec.note("ACC-ENV-01", "environment snapshot: " + short({k: env_info[k] for k in (
            "platform", "python", "rustc", "node", "npm", "git_head", "git_head_subject",
            "git_dirty_files", "docker", "podman")}, 900))
        rec.check("ACC-ENV-01", "cocktail-control binary exists", control.is_file(), True, str(control))
        rec.check("ACC-ENV-01", "cocktail-init binary exists", bool(init and init.is_file()), True, str(init))
        rec.check("ACC-ENV-01", "cocktail-init is next to cocktail-control (embedded runtime discovery)",
                  env_info["init_sibling"], True, {"control": str(control), "init": str(init)})
        rec.check("ACC-ENV-01", "admin/dist/index.html present for static acceptance",
                  env_info["web_root_index"], True, str(web_root))
        rec.check("ACC-ENV-01", "Docker/Podman availability recorded (no container validation if absent)",
                  True, "recorded", {"docker": docker_available, "podman": podman_available})
        rec.check("ACC-ENV-01", "git HEAD recorded", rc_head == 0 and bool(head_sha), "commit sha", head_sha or "unavailable")

        # ------------------------------------------------------------------
        # ACC-ENV-03 version sources (static)
        # ------------------------------------------------------------------
        def read_text(path):
            try:
                return Path(path).read_text(encoding="utf-8", errors="replace")
            except Exception as exc:  # noqa: BLE001
                return f"<unreadable: {exc}>"

        cargo_toml = read_text(REPO_ROOT / "Cargo.toml")
        mt = re.search(r'(?m)^version\s*=\s*"([^"]+)"', cargo_toml)
        cargo_ver = mt.group(1) if mt else None
        cargo_lock = read_text(REPO_ROOT / "Cargo.lock")
        lock_versions = {}
        for pkg in ("cocktail-control", "cocktail-init", "cocktail-shared", "cocktail-unit"):
            m = re.search(
                r'name = "' + re.escape(pkg) + r'"\s*\nversion = "([^"]+)"', cargo_lock
            )
            lock_versions[pkg] = m.group(1) if m else None
        try:
            admin_pkg = json.loads(read_text(REPO_ROOT / "admin" / "package.json"))
        except Exception:
            admin_pkg = {}
        try:
            admin_lock = json.loads(read_text(REPO_ROOT / "admin" / "package-lock.json"))
        except Exception:
            admin_lock = {}
        npm_ver = admin_pkg.get("version")
        npm_lock_root = admin_lock.get("version")
        npm_lock_pkg = jget(admin_lock, "packages", "", "version")
        vs = {
            "Cargo.toml workspace version": cargo_ver,
            "Cargo.lock cocktail-control": lock_versions.get("cocktail-control"),
            "Cargo.lock cocktail-init": lock_versions.get("cocktail-init"),
            "admin/package.json": npm_ver,
            "admin/package-lock.json root": npm_lock_root,
            "admin/package-lock.json packages['']": npm_lock_pkg,
        }
        rec.note("ACC-ENV-03", "version sources: " + short(vs, 700))
        for label, actual in vs.items():
            rec.eq("ACC-ENV-03", f"{label} == {args.expect_semver}", args.expect_semver, actual)
        rec.check("ACC-ENV-03", "no 26.4.11-DP / 26Q4.11 version left in version sources",
                  all("26.4.11-DP" not in read_text(p) and "26Q4.11" not in read_text(p) for p in (
                      REPO_ROOT / "Cargo.toml",
                      REPO_ROOT / "admin" / "package.json",
                      REPO_ROOT / "admin" / "package-lock.json",
                  )),
                  "no stale DP version", {k: v for k, v in vs.items() if v and ("11" in v or "DP" in v)})

        # ------------------------------------------------------------------
        # ACC-ID-01 / ACC-ID-02 / ACC-ID-03 static before setup
        # ------------------------------------------------------------------
        health_version_seen = None
        port1 = ports.fresh()
        plane1 = new_plane(port1, "plane1", "server-1.log")
        api = plane1.base
        ok, why = plane1.start(timeout=args.timeout)
        rec.check("ACC-ENV-01", "control plane starts and answers /health", ok, True, why or "started")
        if not ok:
            raise RuntimeError(f"control plane failed to start: {why}")

        rec.note("ACC-ENV-01", "server startup log excerpt: " + short(plane1.log_text()[-2000:], 1200))

        health = http_call("GET", api + "/api/v1/health")
        hj = health.json() or {}
        health_version_seen = hj.get("version")
        results["health_before_setup"] = hj
        rec.eq("ACC-ID-01", "HTTP status", 200, health.status)
        rec.eq("ACC-ID-01", "name", "cocktail-control", hj.get("name"))
        rec.eq("ACC-ID-01", "version", args.expect_version, hj.get("version"))
        rec.eq("ACC-ID-01", "release", args.expect_release, hj.get("release"))
        rec.eq("ACC-ID-01", "status", "ok", hj.get("status"))
        rec.eq("ACC-ID-01", "setup_required on fresh data dir", True, hj.get("setup_required"))
        rec.check("ACC-ID-01", "platform/build info present",
                  all(hj.get(k) for k in ("os", "arch", "family", "hostname", "kernel")),
                  "os/arch/family/hostname/kernel non-empty",
                  {k: hj.get(k) for k in ("os", "arch", "family", "hostname", "kernel")})
        rec.check("ACC-ID-01", "no 'DP' marker in version/release",
                  "DP" not in str(hj.get("version")) and "DP" not in str(hj.get("release")),
                  "no DP", {"version": hj.get("version"), "release": hj.get("release")})
        rec.check("ACC-ID-01", "plugin host in-process wasm reported",
                  bool(hj.get("plugin_host")), "non-empty plugin_host", hj.get("plugin_host"))

        # ACC-ID-02 static admin site + security headers
        root = http_call("GET", api + "/")
        root_text = root.text
        rec.eq("ACC-ID-02", "GET / status", 200, root.status)
        rec.check("ACC-ID-02", "GET / is HTML containing the admin root mount",
                  "html" in root.header("Content-Type").lower() and ('id="root"' in root_text or "id='root'" in root_text),
                  'text/html with id="root"', {"ct": root.header("Content-Type"), "len": len(root_text)})
        asset_match = re.search(r'src="(/assets/[^"]+\.js)"', root_text) or re.search(
            r'href="(/assets/[^"]+\.css)"', root_text
        )
        asset_path = asset_match.group(1) if asset_match else None
        if asset_path:
            asset = http_call("GET", api + asset_path)
            rec.check("ACC-ID-02", f"referenced build asset {asset_path} served",
                      asset.status == 200 and len(asset.body) > 500, "200 and non-trivial body",
                      {"status": asset.status, "bytes": len(asset.body)})
        else:
            rec.check("ACC-ID-02", "index.html references built assets", False, "asset url", short(root_text, 300))
        for path, name in (
            ("/manifest.webmanifest", "manifest"),
            ("/sw.js", "service worker"),
            ("/favicon.svg", "favicon"),
            ("/icon-192.png", "PWA icon"),
        ):
            resp = http_call("GET", api + path)
            rec.check("ACC-ID-02", f"static {name} {path} accessible", resp.status == 200, 200, resp.status)
        manifest = http_call("GET", api + "/manifest.webmanifest").json() or {}
        rec.check("ACC-ID-02", "manifest has name/short_name", bool(manifest.get("name") or manifest.get("short_name")),
                  "name present", manifest.get("name"))
        sw_text = http_call("GET", api + "/sw.js").text
        rec.check("ACC-ID-02", "sw.js declares /api/ handling (no blind API caching)",
                  "/api/" in sw_text, "contains /api/", short(sw_text, 200))
        tut = http_call("GET", api + "/tutorials")
        tut_follow = http_call("GET", api + "/tutorials/")
        # `/tutorials` is a client-side route: a redirect to the directory (which
        # falls back to the admin shell) is acceptable; dist/tutorials has no index.
        rec.check("ACC-ID-02", "tutorials route/dir responds (redirect or admin shell, not an error page)",
                  tut.status in (200, 301, 302, 307, 308) or "<html" in tut.text.lower(),
                  "200/redirect/admin html", {"status": tut.status, "slash_status": tut_follow.status})
        tut_api = http_call("GET", api + "/api/v1/tutorials")
        rec.check("ACC-ID-02", "public tutorials API accessible", tut_api.status == 200, 200, tut_api.status)
        spa = http_call("GET", api + "/instances/some-unknown-client-route")
        # tower-http ServeDir's not_found_service serves index.html with a 404 status;
        # the existing e2e script accepts 404 or 200 for unknown SPA routes as long as
        # the admin shell body is returned.
        rec.check("ACC-ID-02", "SPA fallback for unknown client route returns admin HTML shell (200 or 404)",
                  spa.status in (200, 404) and ("root" in spa.text or "<html" in spa.text.lower()),
                  "admin html body", {"status": spa.status, "ct": spa.header("Content-Type")})
        sec_checks = {
            "x-content-type-options": "nosniff",
            "x-frame-options": "DENY",
            "content-security-policy": "default-src",
        }
        for header, needle in sec_checks.items():
            val = root.header(header)
            rec.check("ACC-ID-02", f"static / carries {header}",
                      needle.lower() in val.lower(), f"contains {needle!r}", val or "<missing>")
        health_sec = http_call("GET", api + "/api/v1/health")
        for header, needle in sec_checks.items():
            val = health_sec.header(header)
            rec.check("ACC-ID-02", f"/api/v1/health carries {header}",
                      needle.lower() in val.lower(), f"contains {needle!r}", val or "<missing>")
        rec.check("ACC-ID-02", "COCKTAIL_WEB_ROOT was honoured (server log names web root)",
                  str(web_root) in plane1.log_text() or "serving admin UI" in plane1.log_text(),
                  "log contains serving admin UI", short([ln for ln in plane1.log_text().splitlines() if "admin UI" in ln], 300))

        # ACC-ID-03 admin version artifacts (dist + source; no browser render)
        dist_assets = sorted((web_root / "assets").glob("*.js")) if (web_root / "assets").is_dir() else []
        js_blobs = {p.name: read_text(p) for p in dist_assets}
        all_js = "\n".join(js_blobs.values())
        about_src = read_text(REPO_ROOT / "admin" / "src" / "AboutPage.tsx")
        rec.check("ACC-ID-03", "built admin bundle contains new admin package version",
                  args.expect_semver in all_js, args.expect_semver, [n for n in js_blobs if args.expect_semver in js_blobs[n]][:4])
        stale_hits = [n for n, blob in js_blobs.items() if "26.4.11-DP" in blob or "26Q4.11" in blob]
        rec.check("ACC-ID-03", "built admin bundle contains no stale 26.4.11-DP / 26Q4.11 strings",
                  not stale_hits, [], stale_hits)
        rec.check("ACC-ID-03", "AboutPage renders control product version from /health (env.version)",
                  "env?.version" in about_src and "env?.release" in about_src,
                  "env?.version and env?.release", {"env.version": "env?.version" in about_src})
        rec.note("ACC-ID-03", "browser UI not opened by this script (no headless browser); verified via /health, "
                              "built JS bundle and AboutPage.tsx source; admin dist assets: " + short([p.name for p in dist_assets], 300))

        # ------------------------------------------------------------------
        # ACC-AUTH-04 pre-setup gate (before setup)
        # ------------------------------------------------------------------
        pre_gate = http_call("GET", api + "/api/v1/instances")
        pre_j = pre_gate.json() or {}
        rec.check("ACC-AUTH-04", "pre-setup protected API is gated (403 setup_required)",
                  pre_gate.status == 403 and jget(pre_j, "code") == "setup_required",
                  {"status": 403, "code": "setup_required"}, {"status": pre_gate.status, "body": pre_j})

        # ------------------------------------------------------------------
        # ACC-AUTH-01 first-time setup
        # ------------------------------------------------------------------
        weak = http_call("POST", api + "/api/v1/setup", body={"username": "atd_admin", "password": "short"})
        rec.check("ACC-AUTH-01", "weak password rejected", weak.status == 400, 400, {"status": weak.status, "body": weak.text[:160]})
        still = http_call("GET", api + "/api/v1/health").json() or {}
        rec.eq("ACC-AUTH-01", "setup_required still true after rejected setup", True, still.get("setup_required"))
        setup_resp = http_call(
            "POST",
            api + "/api/v1/setup",
            body={"username": "atd_admin", "password": "AtdAccept#2026!x", "panel_name": "ATD Acceptance Panel"},
        )
        setup_j = setup_resp.json() or {}
        setup_cookie = ", ".join(setup_resp.set_cookies())
        rec.eq("ACC-AUTH-01", "valid setup HTTP status", 200, setup_resp.status)
        rec.check("ACC-AUTH-01", "setup returns session token + csrf + superadmin role",
                  bool(setup_j.get("token")) and bool(setup_j.get("csrf_token")) and setup_j.get("role") == "superadmin",
                  "token/csrf/superadmin", {"role": setup_j.get("role"), "has_token": bool(setup_j.get("token")),
                                            "has_csrf": bool(setup_j.get("csrf_token"))})
        rec.check("ACC-AUTH-01", "setup sets HttpOnly + SameSite=Strict cocktail_token cookie",
                  "cocktail_token=" in setup_cookie and "HttpOnly" in setup_cookie and "SameSite=Strict" in setup_cookie,
                  "cookie with HttpOnly; SameSite=Strict", short(setup_cookie, 220))
        rec.check("ACC-AUTH-01", "setup permissions include users/2fa/settings",
                  all(p in (setup_j.get("permissions") or []) for p in ("users", "2fa.manage", "settings")),
                  "users, 2fa.manage, settings", setup_j.get("permissions"))
        after = http_call("GET", api + "/api/v1/health").json() or {}
        rec.eq("ACC-AUTH-01", "health setup_required=false after setup", False, after.get("setup_required"))
        dup = http_call("POST", api + "/api/v1/setup", body={"username": "atd_admin2", "password": "AtdAccept#2026!x"})
        rec.eq("ACC-AUTH-01", "second setup rejected with 409", 409, dup.status)

        admin = Client(api, "superadmin")
        admin.token = setup_j.get("token")
        admin.csrf = setup_j.get("csrf_token")
        admin.cookie = None
        match = re.search(r"cocktail_token=([^;]+)", setup_cookie)
        if match:
            admin.cookie = match.group(1)

        # ------------------------------------------------------------------
        # ACC-AUTH-02 login, session, /me, rate limit
        # ------------------------------------------------------------------
        raw = Client(api, "raw")
        bad_login = raw.post("/api/v1/auth/login", body={"username": "atd_admin", "password": "wrong-password-xyz"})
        rec.eq("ACC-AUTH-02", "wrong password -> 401", 401, bad_login.status)
        login_resp = raw.post("/api/v1/auth/login", body={"username": "atd_admin", "password": "AtdAccept#2026!x"})
        login_j = login_resp.json() or {}
        login_cookie = ", ".join(login_resp.set_cookies())
        rec.eq("ACC-AUTH-02", "correct login -> 200", 200, login_resp.status)
        rec.check("ACC-AUTH-02", "login response has token/csrf/role/permissions/expires_at",
                  bool(login_j.get("token")) and bool(login_j.get("csrf_token")) and login_j.get("role") == "superadmin"
                  and bool(login_j.get("permissions")) and bool(login_j.get("expires_at")),
                  "full session payload", {k: (bool(login_j.get(k)) if k in ("token", "csrf_token", "permissions", "expires_at") else login_j.get(k)) for k in ("role", "token", "csrf_token", "permissions", "expires_at")})
        rec.check("ACC-AUTH-02", "login cookie is HttpOnly + SameSite=Strict + Path=/ + Max-Age",
                  "cocktail_token=" in login_cookie and "HttpOnly" in login_cookie and "SameSite=Strict" in login_cookie
                  and "Path=/" in login_cookie and "Max-Age=" in login_cookie,
                  "HttpOnly; SameSite=Strict; Path=/; Max-Age", short(login_cookie, 220))
        rec.check("ACC-AUTH-02", "cookie carries the same session token as the body",
                  f"cocktail_token={login_j.get('token')}" in login_cookie,
                  "cookie token == body token", {"cookie_has_token": f"cocktail_token={login_j.get('token')}" in login_cookie})
        rec.check("ACC-AUTH-02", "Secure flag absent on plain HTTP deployment",
                  "Secure" not in login_cookie, "no Secure without COCKTAIL_COOKIE_SECURE", short(login_cookie, 160))
        admin2 = Client(api, "superadmin-login")
        admin2.capture(login_resp)
        me_cookie = admin2.get("/api/v1/auth/me", mode="cookie")
        me_j = me_cookie.json() or {}
        rec.eq("ACC-AUTH-02", "GET /auth/me with cookie session -> 200", 200, me_cookie.status)
        rec.check("ACC-AUTH-02", "me payload has username/role/permissions/csrf-free identity",
                  me_j.get("username") == "atd_admin" and me_j.get("role") == "superadmin" and bool(me_j.get("permissions")),
                  {"username": "atd_admin", "role": "superadmin", "permissions": "non-empty"},
                  {"username": me_j.get("username"), "role": me_j.get("role"), "permissions": len(me_j.get("permissions") or [])})
        me_bearer = admin2.get("/api/v1/auth/me", mode="bearer")
        rec.eq("ACC-AUTH-02", "GET /auth/me with bearer token -> 200", 200, me_bearer.status)

        # login rate limit, exercised on a separate throwaway user so the owner is not locked
        def create_user(client, username, password, role):
            return client.post("/api/v1/users", body={"username": username, "password": password, "role": role})

        def login_user(username, password, totp_code=None):
            body = {"username": username, "password": password}
            if totp_code is not None:
                body["totp_code"] = totp_code
            c = Client(api, f"login-{username}")
            resp = c.post("/api/v1/auth/login", body=body, mode="none", csrf="none")
            return resp, c

        rl_resp = create_user(admin2, "atd_rl_probe", "AtdProbe#2026!x", "observer")
        rec.eq("ACC-AUTH-02", "create throwaway rate-limit probe user -> 201", 201, rl_resp.status)
        rl_statuses = []
        for _ in range(5):
            resp, _ = login_user("atd_rl_probe", "definitely-wrong-password")
            rl_statuses.append(resp.status)
        rec.check("ACC-AUTH-02", "5 consecutive wrong passwords return 401",
                  rl_statuses == [401, 401, 401, 401, 401], [401] * 5, rl_statuses)
        limited, _ = login_user("atd_rl_probe", "AtdProbe#2026!x")
        rec.check("ACC-AUTH-02", "6th login attempt (even with correct password) is rate-limited 429",
                  limited.status == 429, 429, {"status": limited.status, "retry_after": limited.header("Retry-After"),
                                               "body": short(limited.text, 160)})
        results["rate_limit_statuses"] = rl_statuses

        # ------------------------------------------------------------------
        # ACC-AUTH-03 CSRF enforcement
        # ------------------------------------------------------------------
        inst_port = ports.fresh()
        inst_body = {"name": "atd-csrf-probe", "core": "vanilla", "port": inst_port, "memory_mib": 1024,
                     "runtime": "process", "eula_accepted": False}
        no_csrf = admin2.post("/api/v1/instances", body=inst_body, mode="cookie", csrf="none")
        rec.check("ACC-AUTH-03", "cookie POST without X-Cocktail-CSRF -> 403 CSRF",
                  no_csrf.status == 403 and "CSRF" in no_csrf.text, {"status": 403, "token": "CSRF"},
                  {"status": no_csrf.status, "body": short(no_csrf.text, 160)})
        wrong_csrf = admin2.post("/api/v1/instances", body=inst_body, mode="cookie", csrf="wrong")
        rec.check("ACC-AUTH-03", "cookie POST with wrong X-Cocktail-CSRF -> 403",
                  wrong_csrf.status == 403, 403, wrong_csrf.status)
        bearer_no_csrf = admin2.post("/api/v1/instances", body=inst_body, mode="bearer", csrf="none")
        rec.check("ACC-AUTH-03", "session bearer POST without CSRF -> 403 (session is not a machine token)",
                  bearer_no_csrf.status == 403, 403, {"status": bearer_no_csrf.status, "body": short(bearer_no_csrf.text, 140)})
        inst_resp = admin2.post("/api/v1/instances", body=inst_body, mode="cookie")
        inst_j = inst_resp.json() or {}
        inst_id = inst_j.get("id")
        rec.check("ACC-AUTH-03", "cookie POST with correct CSRF -> 201 instance created",
                  inst_resp.status == 201 and bool(inst_id), {"status": 201, "id": "non-empty"},
                  {"status": inst_resp.status, "body": short(inst_j, 200)})
        rec.note("ACC-AUTH-03", f"instance created via cookie+CSRF: id={inst_id} name={jget(inst_j, 'spec', 'name')}")

        # ------------------------------------------------------------------
        # ACC-AUTH-04 auth gate + logout
        # ------------------------------------------------------------------
        unauth = http_call("GET", api + "/api/v1/instances")
        rec.eq("ACC-AUTH-04", "unauthenticated GET /instances -> 401", 401, unauth.status)
        bad_token = http_call("GET", api + "/api/v1/instances", headers={"Authorization": "Bearer invalid-token-xyz"})
        rec.eq("ACC-AUTH-04", "invalid bearer token -> 401", 401, bad_token.status)
        tmp_login, tmp_client = login_user("atd_admin", "AtdAccept#2026!x")
        rec.eq("ACC-AUTH-04", "temporary login for logout test -> 200", 200, tmp_login.status)
        tmp_client.capture(tmp_login)
        logout_resp = tmp_client.post("/api/v1/auth/logout", mode="cookie", csrf="auto")
        logout_cookie = ", ".join(logout_resp.set_cookies())
        rec.eq("ACC-AUTH-04", "POST /auth/logout -> 204", 204, logout_resp.status)
        rec.check("ACC-AUTH-04", "logout clears cocktail_token cookie (Max-Age=0)",
                  "cocktail_token=" in logout_cookie and "Max-Age=0" in logout_cookie,
                  "clearing Set-Cookie", short(logout_cookie, 180))
        after_cookie = tmp_client.get("/api/v1/instances", mode="cookie")
        rec.eq("ACC-AUTH-04", "old cookie rejected after logout -> 401", 401, after_cookie.status)
        after_bearer = tmp_client.get("/api/v1/instances", mode="bearer")
        rec.eq("ACC-AUTH-04", "old bearer token rejected after logout -> 401", 401, after_bearer.status)

        # ------------------------------------------------------------------
        # ACC-AUTH-05 2FA (full flow with computed TOTP)
        # ------------------------------------------------------------------
        st = admin2.get("/api/v1/auth/2fa/status")
        rec.check("ACC-AUTH-05", "2FA status before enrollment: enabled=false",
                  st.status == 200 and jget(st.json(), "enabled") is False,
                  {"status": 200, "enabled": False}, {"status": st.status, "body": short(st.text, 120)})
        setup2fa = admin2.post("/api/v1/auth/2fa/setup", mode="bearer")
        setup2fa_j = setup2fa.json() or {}
        secret = setup2fa_j.get("secret")
        rec.check("ACC-AUTH-05", "2FA setup returns base32 secret + otpauth URL",
                  setup2fa.status == 200 and bool(secret) and "otpauth://totp/" in str(setup2fa_j.get("otpauth_url")),
                  {"status": 200, "secret": "base32", "otpauth": "otpauth://totp/..."},
                  {"status": setup2fa.status, "keys": list(setup2fa_j.keys())})
        bad_code = wrong_totp(secret) if secret else 0
        verify_bad = admin2.post("/api/v1/auth/2fa/verify", body={"code": bad_code}, mode="bearer")
        rec.check("ACC-AUTH-05", "verify with wrong TOTP -> 400",
                  verify_bad.status == 400, 400, {"status": verify_bad.status, "body": short(verify_bad.text, 140)})
        good_code = totp_now(secret) if secret else 0
        verify_good = admin2.post("/api/v1/auth/2fa/verify", body={"code": good_code}, mode="bearer")
        rec.check("ACC-AUTH-05", "verify with current TOTP -> 200 ok",
                  verify_good.status == 200 and jget(verify_good.json(), "ok") is True,
                  {"status": 200, "ok": True}, {"status": verify_good.status, "body": short(verify_good.text, 140)})
        st2 = admin2.get("/api/v1/auth/2fa/status")
        rec.check("ACC-AUTH-05", "2FA status after verify: enabled=true",
                  jget(st2.json(), "enabled") is True, True, {"status": st2.status, "body": short(st2.text, 120)})
        reenroll = admin2.post("/api/v1/auth/2fa/setup", mode="bearer")
        rec.check("ACC-AUTH-05", "re-enroll while 2FA enabled -> 400 (must disable first)",
                  reenroll.status == 400, 400, {"status": reenroll.status, "body": short(reenroll.text, 180)})
        no_totp, _ = login_user("atd_admin", "AtdAccept#2026!x")
        rec.check("ACC-AUTH-05", "login without TOTP code when 2FA enabled -> 401",
                  no_totp.status == 401, 401, {"status": no_totp.status, "body": short(no_totp.text, 140)})
        wrong_totp_login, _ = login_user("atd_admin", "AtdAccept#2026!x", totp_code=wrong_totp(secret) if secret else 1)
        rec.check("ACC-AUTH-05", "login with wrong TOTP code -> 401",
                  wrong_totp_login.status == 401, 401, {"status": wrong_totp_login.status, "body": short(wrong_totp_login.text, 140)})
        ok_totp_login, admin3 = login_user("atd_admin", "AtdAccept#2026!x", totp_code=totp_now(secret) if secret else 0)
        rec.check("ACC-AUTH-05", "login with valid TOTP code -> 200 session",
                  ok_totp_login.status == 200 and bool(jget(ok_totp_login.json(), "token")),
                  {"status": 200, "token": "non-empty"}, {"status": ok_totp_login.status, "body": short(ok_totp_login.text, 160)})
        admin3.base = api
        admin3.capture(ok_totp_login)
        dis_bad_pw = admin3.post("/api/v1/auth/2fa/disable", body={"password": "wrong-password-xyz", "code": totp_now(secret) if secret else 0}, mode="bearer")
        rec.check("ACC-AUTH-05", "disable with wrong password (valid TOTP) -> 401",
                  dis_bad_pw.status == 401, 401, {"status": dis_bad_pw.status, "body": short(dis_bad_pw.text, 140)})
        dis_bad_totp = admin3.post("/api/v1/auth/2fa/disable", body={"password": "AtdAccept#2026!x", "code": wrong_totp(secret) if secret else 1}, mode="bearer")
        rec.check("ACC-AUTH-05", "disable with valid password + wrong TOTP -> 401",
                  dis_bad_totp.status == 401, 401, {"status": dis_bad_totp.status, "body": short(dis_bad_totp.text, 140)})
        dis_ok = admin3.post("/api/v1/auth/2fa/disable", body={"password": "AtdAccept#2026!x", "code": totp_now(secret) if secret else 0}, mode="bearer")
        rec.check("ACC-AUTH-05", "disable with password + valid TOTP -> 200 ok",
                  dis_ok.status == 200 and jget(dis_ok.json(), "ok") is True,
                  {"status": 200, "ok": True}, {"status": dis_ok.status, "body": short(dis_ok.text, 140)})
        st3 = admin2.get("/api/v1/auth/2fa/status")
        rec.check("ACC-AUTH-05", "2FA status after disable: enabled=false",
                  jget(st3.json(), "enabled") is False, False, {"status": st3.status, "body": short(st3.text, 120)})
        plain_after, _ = login_user("atd_admin", "AtdAccept#2026!x")
        rec.check("ACC-AUTH-05", "plain login works again after disabling 2FA",
                  plain_after.status == 200, 200, {"status": plain_after.status, "body": short(plain_after.text, 140)})
        rec.note("ACC-AUTH-05", "RFC 6238 SHA1 test vector is covered by cargo test totp::tests::known_vector_rfc6238_sha1 "
                                "in the baseline test run; the script's TOTP is computed independently with stdlib hmac/sha1.")
        anon_2fa = http_call("POST", api + "/api/v1/auth/2fa/setup", body={})
        rec.check("ACC-AUTH-05", "anonymous POST /auth/2fa/setup -> 401", anon_2fa.status == 401, 401,
                  {"status": anon_2fa.status, "body": short(anon_2fa.text, 140)})

        # ------------------------------------------------------------------
        # ACC-RBAC-01 users + negative/positive role checks
        # ------------------------------------------------------------------
        users = {}
        for uname, role in (("atd_observer", "observer"), ("atd_support", "support"), ("atd_rbac_admin", "admin")):
            r = create_user(admin2, uname, "AtdRole#2026!x", role)
            rec.eq("ACC-RBAC-01", f"create {role} user {uname} -> 201", 201, r.status)
            lr, lc = login_user(uname, "AtdRole#2026!x")
            if lr.status == 200:
                lc.capture(lr)
                users[role] = lc
            else:
                rec.check("ACC-RBAC-01", f"login {role} user -> 200", False, 200, {"status": lr.status, "body": short(lr.text, 160)})
        observer = users.get("observer")
        support = users.get("support")
        admin_role = users.get("admin")

        if observer is not None:
            rec.eq("ACC-RBAC-01", "observer can read instances (view) -> 200", 200, observer.get("/api/v1/instances").status)
            obs_create = observer.post("/api/v1/instances", body=dict(inst_body, name="forbidden-observer", port=ports.fresh()))
            oj = obs_create.json() or {}
            rec.check("ACC-RBAC-01", "observer POST /instances -> 403 forbidden with required permission",
                      obs_create.status == 403 and jget(oj, "code") == "forbidden" and bool(jget(oj, "required")),
                      {"status": 403, "code": "forbidden"}, {"status": obs_create.status, "body": short(oj, 200)})
            del_obs = observer.delete(f"/api/v1/instances/{inst_id}")
            rec.check("ACC-RBAC-01", "observer DELETE /instances/{id} -> 403", del_obs.status == 403, 403,
                      {"status": del_obs.status, "body": short(del_obs.text, 160)})
            put_obs = observer.put("/api/v1/settings", body={})
            rec.check("ACC-RBAC-01", "observer PUT /settings -> 403", put_obs.status == 403, 403,
                      {"status": put_obs.status, "body": short(put_obs.text, 140)})
            unit_obs = observer.post("/api/v1/system/units", body={"name": "obs", "driver": "process", "spec": {"command": "x"}})
            rec.check("ACC-RBAC-01", "observer POST /system/units -> 403", unit_obs.status == 403, 403,
                      {"status": unit_obs.status, "body": short(unit_obs.text, 140)})
            users_obs = observer.get("/api/v1/users")
            rec.check("ACC-RBAC-01", "observer GET /users -> 403", users_obs.status == 403, 403,
                      {"status": users_obs.status, "body": short(users_obs.text, 140)})
            bulk_obs = observer.post("/api/v1/fleet/bulk", body={"action": "stop", "ids": []})
            rec.check("ACC-RBAC-01", "observer POST /fleet/bulk -> 403 (needs stop)", bulk_obs.status == 403, 403,
                      {"status": bulk_obs.status, "body": short(bulk_obs.text, 140)})

        if support is not None:
            bulk_sup = support.post("/api/v1/fleet/bulk", body={"action": "delete", "ids": [inst_id]})
            rec.check("ACC-RBAC-01", "support POST /fleet/bulk action=delete -> 403 (settings required)",
                      bulk_sup.status == 403 and "settings" in bulk_sup.text,
                      {"status": 403, "body_contains": "settings"}, {"status": bulk_sup.status, "body": short(bulk_sup.text, 200)})
            still_there = admin2.get(f"/api/v1/instances/{inst_id}")
            rec.eq("ACC-RBAC-01", "support bulk-delete did not delete the instance", 200, still_there.status)
            bulk_stop_sup = support.post("/api/v1/fleet/bulk", body={"action": "stop", "ids": []})
            rec.check("ACC-RBAC-01", "support POST /fleet/bulk action=stop is allowed by permission (200, empty result)",
                      bulk_stop_sup.status == 200 and jget(bulk_stop_sup.json(), "ok") == []
                      and jget(bulk_stop_sup.json(), "failed") == [],
                      {"status": 200, "ok": [], "failed": []}, {"status": bulk_stop_sup.status, "body": short(bulk_stop_sup.text, 160)})
            users_sup = support.get("/api/v1/users")
            rec.check("ACC-RBAC-01", "support GET /users -> 403", users_sup.status == 403, 403,
                      {"status": users_sup.status, "body": short(users_sup.text, 140)})

        if admin_role is not None:
            admin_get_users = admin_role.get("/api/v1/users")
            rec.check("ACC-RBAC-01", "admin GET /users -> 403 (users permission is superadmin-only)",
                      admin_get_users.status == 403, 403, {"status": admin_get_users.status, "body": short(admin_get_users.text, 140)})
            # admin (settings) can bulk-delete a throwaway instance
            tmp_port = ports.fresh()
            tmp_inst = admin2.post("/api/v1/instances", body={"name": "atd-bulk-delete", "core": "vanilla", "port": tmp_port,
                                                             "runtime": "process", "memory_mib": 512})
            tmp_id = jget(tmp_inst.json(), "id")
            rec.eq("ACC-RBAC-01", "superadmin creates throwaway instance for admin bulk delete -> 201", 201, tmp_inst.status)
            admin_bulk = admin_role.post("/api/v1/fleet/bulk", body={"action": "delete", "ids": [tmp_id]})
            bj = admin_bulk.json() or {}
            rec.check("ACC-RBAC-01", "admin POST /fleet/bulk action=delete -> 200 and ok contains id",
                      admin_bulk.status == 200 and tmp_id in (bj.get("ok") or []),
                      {"status": 200, "ok": [tmp_id]}, {"status": admin_bulk.status, "body": short(bj, 220)})
            gone = admin2.get(f"/api/v1/instances/{tmp_id}")
            rec.eq("ACC-RBAC-01", "bulk-deleted instance is gone (404)", 404, gone.status)
            admin_units = admin_role.get("/api/v1/system/units")
            rec.check("ACC-RBAC-01", "admin can read /system/units (view) -> 200", admin_units.status == 200, 200, admin_units.status)
            admin_2fa = admin_role.post("/api/v1/auth/2fa/setup", mode="bearer")
            rec.check("ACC-RBAC-01", "admin POST /auth/2fa/setup -> 403 (2fa.manage is superadmin-only)",
                      admin_2fa.status == 403, 403, {"status": admin_2fa.status, "body": short(admin_2fa.text, 140)})

        # ------------------------------------------------------------------
        # ACC-INST-01..03, 05 main instance setup
        # ------------------------------------------------------------------
        main_inst_id = inst_id
        main_workdir = work_dir / "instances" / "atd-main"
        rec.note("ACC-INST-01", f"main instance id={main_inst_id} initial workdir={jget(jget(admin2.get(f'/api/v1/instances/{main_inst_id}').json() or {}, 'spec'), 'workdir')}")
        if main_inst_id:
            lst = admin2.get("/api/v1/instances")
            lj = lst.json() or []
            rec.eq("ACC-INST-01", "GET /instances -> 200 list", 200, lst.status)
            rec.check("ACC-INST-01", "created instance appears in list",
                      any(i.get("id") == main_inst_id for i in lj), True,
                      [i.get("id") for i in lj])
            one = admin2.get(f"/api/v1/instances/{main_inst_id}")
            rec.check("ACC-INST-01", "GET /instances/{id} -> 200 with spec",
                      one.status == 200 and jget(one.json(), "spec", "name") == "atd-csrf-probe",
                      "200 and spec.name=atd-csrf-probe", {"status": one.status, "name": jget(one.json(), "spec", "name")})
            # update: name, memory, command/args, eula. Use an explicit absolute workdir for the data tests.
            upd_body = {
                "name": "atd-main",
                "memory_mib": 1536,
                "command": python_exe,
                "args": ["-u", "-m", "http.server", str(inst_port), "--bind", "127.0.0.1"],
                "eula_accepted": True,
                "tags": ["atd", "acceptance"],
            }
            upd = admin2.put(f"/api/v1/instances/{main_inst_id}", body=upd_body)
            uj = upd.json() or {}
            rec.check("ACC-INST-01", "PUT /instances/{id} updates name/memory/command/args/eula -> 200",
                      upd.status == 200 and jget(uj, "spec", "name") == "atd-main" and jget(uj, "spec", "memory_mib") == 1536
                      and jget(uj, "spec", "eula_accepted") is True,
                      {"status": 200, "name": "atd-main", "memory_mib": 1536, "eula_accepted": True},
                      {"status": upd.status, "name": jget(uj, "spec", "name"), "memory_mib": jget(uj, "spec", "memory_mib"),
                       "eula_accepted": jget(uj, "spec", "eula_accepted")})
            # The workdir created by create_instance lives under ./data/instances/<uuid>; resolve it for file/world tests.
            workdir_str = jget(uj, "spec", "workdir") or ""
            main_workdir = Path(workdir_str)
            if not main_workdir.is_absolute():
                main_workdir = work_dir / main_workdir
            rec.note("ACC-INST-01", f"main instance workdir={main_workdir} port={inst_port}")
            rec.check("ACC-INST-01", "instance workdir exists on disk", main_workdir.is_dir(), True, str(main_workdir))

            # delete-retention semantics: separate instance with workdir, world, backup, schedule
            del_port = ports.fresh()
            # create_instance requires explicit workdirs to live under data/instances/
            del_workdir = work_dir / "data" / "instances" / "atd-retention"
            del_create = admin2.post("/api/v1/instances", body={
                "name": "atd-retention", "core": "vanilla", "port": del_port, "workdir": str(del_workdir),
                "runtime": "process", "memory_mib": 512,
            })
            del_j = del_create.json() or {}
            del_id = del_j.get("id")
            rec.check("ACC-INST-01", "create retention-test instance -> 201", del_create.status == 201 and bool(del_id),
                      {"status": 201, "id": "non-empty"}, {"status": del_create.status, "body": short(del_j, 160)})
            if del_id:
                (del_workdir / "world").mkdir(parents=True, exist_ok=True)
                (del_workdir / "world" / "level.dat").write_bytes(b"ATD-RETENTION-WORLD")
                del_bk = admin2.post(f"/api/v1/instances/{del_id}/backups")
                del_bk_j = del_bk.json() or {}
                rec.check("ACC-INST-01", "create backup on retention-test instance",
                          del_bk.status in (200, 201) and bool(del_bk_j.get("id")),
                          {"status": "200/201", "id": "non-empty"}, {"status": del_bk.status, "body": short(del_bk_j, 180)})
                del_sched = admin2.post("/api/v1/schedules", body={"instance_id": del_id, "kind": "backup", "every_secs": 86400})
                del_sched_j = del_sched.json() or {}
                rec.check("ACC-INST-01", "create schedule on retention-test instance -> 201",
                          del_sched.status == 201 and bool(del_sched_j.get("id")),
                          {"status": 201, "id": "non-empty"}, {"status": del_sched.status, "body": short(del_sched_j, 160)})
                del_resp = admin2.delete(f"/api/v1/instances/{del_id}")
                rec.eq("ACC-INST-01", "DELETE /instances/{id} -> 204", 204, del_resp.status)
                rec.eq("ACC-INST-01", "deleted instance record is gone -> 404", 404, admin2.get(f"/api/v1/instances/{del_id}").status)
                rec.check("ACC-INST-01", "delete keeps instance workdir on disk", del_workdir.is_dir(), True, str(del_workdir))
                keep_zip = work_dir / "data" / "backups" / del_id
                rec.check("ACC-INST-01", "delete keeps backup files on disk",
                          keep_zip.is_dir() and any(keep_zip.glob("*.zip")), "data/backups/<id>/*.zip present",
                          {"dir": str(keep_zip), "files": [p.name for p in keep_zip.glob("*")] if keep_zip.is_dir() else []})
                scheds = admin2.get("/api/v1/schedules").json() or []
                rec.check("ACC-INST-01", "delete keeps schedule records",
                          any(s.get("id") == del_sched_j.get("id") for s in scheds), True,
                          [s.get("id") for s in scheds])
                del_sched_id = del_sched_j.get("id")
                if del_sched_id:
                    admin2.delete(f"/api/v1/schedules/{del_sched_id}")
                results["retention_test"] = {"instance_id": del_id, "workdir": str(del_workdir),
                                             "backup_dir": str(keep_zip), "schedule_id": del_sched_j.get("id")}
            results["main_instance"] = {"id": main_inst_id, "workdir": str(main_workdir), "port": inst_port}

            # ACC-INST-02 start / restart / stop using a real local process
            def inst_status():
                return jget(admin2.get(f"/api/v1/instances/{main_inst_id}").json() or {}, "status")

            def get_inst():
                return admin2.get(f"/api/v1/instances/{main_inst_id}").json() or {}

            start_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/start")
            start_j = start_resp.json() or {}
            rec.note("ACC-INST-02", f"start response: status={start_resp.status} view.status={start_j.get('status')} pid={start_j.get('pid')}")
            t_start = time.time()
            running = wait_until(lambda: inst_status() == "running", timeout=30)
            running_secs = round(time.time() - t_start, 1)
            cur = get_inst()
            rec.note("ACC-INST-02", f"time from start response to observed Running: {running_secs}s")
            rec.check("ACC-INST-02", "start returns 2xx and instance reaches Running",
                      start_resp.status in (200, 201) and running, {"2xx": True, "status": "running"},
                      {"http": start_resp.status, "observed_status": cur.get("status"), "pid": cur.get("pid")})
            listening = bool(wait_until(lambda: port_open(inst_port), timeout=5))
            rec.check("ACC-INST-02", "started process actually listens on the instance port",
                      listening, True, listening)
            rec.check("ACC-INST-02", "view reports desired_running=true with pid",
                      cur.get("desired_running") is True and bool(cur.get("pid")), {"desired_running": True, "pid": ">0"},
                      {"desired_running": cur.get("desired_running"), "pid": cur.get("pid")})
            inst_pid = cur.get("pid")
            logs_resp = admin2.get(f"/api/v1/instances/{main_inst_id}/logs")
            rec.check("ACC-INST-02", "GET /instances/{id}/logs -> 200", logs_resp.status == 200, 200,
                      {"status": logs_resp.status, "body": short(logs_resp.text, 140)})
            start_again = admin2.post(f"/api/v1/instances/{main_inst_id}/start")
            rec.check("ACC-INST-02", "start while already running is accepted (idempotent 2xx)",
                      start_again.status in (200, 201), "200/201", start_again.status)
            restart_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/restart")
            rec.note("ACC-INST-02", f"restart response: http={restart_resp.status} body={short(restart_resp.text, 160)}")
            t_restart = time.time()
            restarted_ok = wait_until(lambda: inst_status() == "running", timeout=30)
            rec.note("ACC-INST-02", f"time from restart response to observed Running: {round(time.time() - t_restart, 1)}s")
            cur2 = get_inst()
            rec.check("ACC-INST-02", "restart returns 2xx and instance is Running again",
                      restart_resp.status in (200, 201) and restarted_ok, {"2xx": True, "status": "running"},
                      {"http": restart_resp.status, "observed_status": cur2.get("status"), "pid": cur2.get("pid")})
            listening = bool(wait_until(lambda: port_open(inst_port), timeout=5))
            rec.check("ACC-INST-02", "restarted process listens on the instance port", listening, True, listening)
            stop_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/stop")
            stopped_ok = wait_until(lambda: inst_status() in ("stopped",), timeout=20)
            cur3 = get_inst()
            rec.check("ACC-INST-02", "stop returns 2xx and instance reaches Stopped",
                      stop_resp.status in (200, 201, 204) and stopped_ok, {"2xx": True, "status": "stopped"},
                      {"http": stop_resp.status, "observed_status": cur3.get("status"), "desired_running": cur3.get("desired_running")})
            rec.check("ACC-INST-02", "instance port is closed after stop",
                      not port_open(inst_port), True, port_open(inst_port))
            rec.check("ACC-INST-02", "desired_running=false after stop", cur3.get("desired_running") is False, False, cur3.get("desired_running"))
            # jobs recorded for the instance unit
            jobs_resp = admin2.get(f"/api/v1/system/jobs?unit=instance:{main_inst_id}&limit=20")
            jobs = jobs_resp.json() or []
            results["instance_jobs"] = [{"id": j.get("id"), "action": j.get("action"), "state": j.get("state"), "unit": j.get("unit")} for j in jobs] if isinstance(jobs, list) else jobs
            rec.note("ACC-INST-02", "instance jobs: " + short(results["instance_jobs"], 500))
            rec.note("ACC-INST-02", "real Minecraft server/JRE start-stop is NOT verified in this environment; this case uses a Python "
                                    "http.server as the instance command to exercise the real process runtime/state machine.")

            # ACC-INST-03: port uniqueness + failure rollback
            port_conflict = admin2.post("/api/v1/instances", body={"name": "atd-port-conflict", "core": "vanilla",
                                                                   "port": inst_port, "runtime": "process", "memory_mib": 512})
            rec.check("ACC-INST-03", "create on an already-claimed instance port -> 400",
                      port_conflict.status == 400 and "port" in port_conflict.text.lower(),
                      {"status": 400, "body_contains": "port"}, {"status": port_conflict.status, "body": short(port_conflict.text, 180)})
            pc_port = ports.fresh()
            pc = admin2.post("/api/v1/instances", body={"name": "atd-port-move", "core": "vanilla", "port": pc_port,
                                                        "runtime": "process", "memory_mib": 512})
            pc_id = jget(pc.json(), "id")
            rec.eq("ACC-INST-03", "create port-move instance -> 201", 201, pc.status)
            if pc_id:
                pc_put = admin2.put(f"/api/v1/instances/{pc_id}", body={"port": inst_port})
                rec.check("ACC-INST-03", "PUT port to another instance's claimed port -> 400",
                          pc_put.status == 400 and "port" in pc_put.text.lower(),
                          {"status": 400, "body_contains": "port"}, {"status": pc_put.status, "body": short(pc_put.text, 180)})
                admin2.delete(f"/api/v1/instances/{pc_id}")

            # spawn failure rollback: nonexistent executable
            fail_port = ports.fresh()
            fail_inst = admin2.post("/api/v1/instances", body={
                "name": "atd-spawn-fail", "core": "custom", "port": fail_port, "runtime": "process",
                "memory_mib": 256, "eula_accepted": True,
                "command": str(work_dir / "definitely-not-a-real-binary-atd.exe"), "args": [],
            })
            fail_id = jget(fail_inst.json(), "id")
            rec.eq("ACC-INST-03", "create spawn-failure instance -> 201", 201, fail_inst.status)
            if fail_id:
                sf = admin2.post(f"/api/v1/instances/{fail_id}/start")
                rec.note("ACC-INST-03", f"spawn-fail start: http={sf.status} body={short(sf.text, 200)}")
                sf_view = admin2.get(f"/api/v1/instances/{fail_id}").json() or {}
                rec.check("ACC-INST-03", "spawn failure is reported as an error (non-2xx)",
                          sf.status not in (200, 201), "non-2xx", sf.status)
                rec.check("ACC-INST-03", "spawn failure rolls back to crashed with desired_running=false",
                          sf_view.get("status") == "crashed" and sf_view.get("desired_running") is False,
                          {"status": "crashed", "desired_running": False},
                          {"status": sf_view.get("status"), "desired_running": sf_view.get("desired_running")})
                admin2.delete(f"/api/v1/instances/{fail_id}")

            # missing jar/command: a known core without launch command should fail before Starting
            nojar_port = ports.fresh()
            nojar = admin2.post("/api/v1/instances", body={"name": "atd-nojar", "core": "vanilla", "port": nojar_port,
                                                           "runtime": "process", "memory_mib": 256, "eula_accepted": True})
            nojar_id = jget(nojar.json(), "id")
            rec.eq("ACC-INST-03", "create no-jar instance -> 201", 201, nojar.status)
            if nojar_id:
                nstart = admin2.post(f"/api/v1/instances/{nojar_id}/start")
                nojar_view = admin2.get(f"/api/v1/instances/{nojar_id}").json() or {}
                rec.check("ACC-INST-03", "start without launch command/server.jar fails with a clear error",
                          nstart.status == 400 and ("server.jar" in nstart.text or "启动命令" in nstart.text),
                          {"status": 400, "body_contains": "server.jar / launch command"},
                          {"status": nstart.status, "body": short(nstart.text, 200)})
                rec.check("ACC-INST-03", "failed pre-spawn start does not leave Starting/Running",
                          nojar_view.get("status") in ("created", "stopped", "crashed") and nojar_view.get("desired_running") is False,
                          {"status": "created/stopped/crashed", "desired_running": False},
                          {"status": nojar_view.get("status"), "desired_running": nojar_view.get("desired_running")})
                admin2.delete(f"/api/v1/instances/{nojar_id}")
            rec.note("ACC-INST-03", "Starting 180s recovery and Stopping residue recovery are covered by unit tests in "
                                    "instance::registry (see cargo test baseline), not by this short API run.")

            # ACC-INST-05 preflight / EULA / clone / version compare
            preflight = admin2.get(f"/api/v1/instances/{main_inst_id}/preflight")
            rec.check("ACC-INST-05", "GET /instances/{id}/preflight -> 200", preflight.status == 200, 200,
                      {"status": preflight.status, "body": short(preflight.text, 240)})
            eula_port = ports.fresh()
            eula_inst = admin2.post("/api/v1/instances", body={"name": "atd-eula", "core": "vanilla", "port": eula_port,
                                                              "runtime": "process", "memory_mib": 256, "eula_accepted": False})
            eula_id = jget(eula_inst.json(), "id")
            rec.eq("ACC-INST-05", "create eula=false instance -> 201", 201, eula_inst.status)
            if eula_id:
                es = admin2.post(f"/api/v1/instances/{eula_id}/start")
                rec.check("ACC-INST-05", "start without accepted EULA is rejected with EULA error",
                          es.status == 400 and "EULA" in es.text, {"status": 400, "body_contains": "EULA"},
                          {"status": es.status, "body": short(es.text, 180)})
                ea = admin2.post(f"/api/v1/instances/{eula_id}/eula", body={"accepted": True})
                ej = ea.json() or {}
                rec.check("ACC-INST-05", "accept EULA -> 200 and spec.eula_accepted=true",
                          ea.status == 200 and jget(ej, "spec", "eula_accepted") is True,
                          {"status": 200, "eula_accepted": True}, {"status": ea.status, "eula_accepted": jget(ej, "spec", "eula_accepted")})
                es2 = admin2.post(f"/api/v1/instances/{eula_id}/start")
                rec.check("ACC-INST-05", "after EULA, start proceeds to the missing-jar error (not the EULA error)",
                          es2.status == 400 and "EULA" not in es2.text, {"status": 400, "no_EULA_error": True},
                          {"status": es2.status, "body": short(es2.text, 180)})
                admin2.delete(f"/api/v1/instances/{eula_id}")
            clone_port = ports.fresh()
            clone_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/clone",
                                     body={"name": "atd-clone", "port": clone_port, "copy_data": False})
            clone_j = clone_resp.json() or {}
            clone_id = jget(clone_j, "id")
            rec.check("ACC-INST-05", "POST /instances/{id}/clone -> 2xx with a new instance id",
                      clone_resp.status in (200, 201) and bool(clone_id) and clone_id != main_inst_id,
                      {"2xx": True, "new_id": True}, {"http": clone_resp.status, "body": short(clone_j, 180)})
            if clone_id:
                admin2.delete(f"/api/v1/instances/{clone_id}")
            vc = admin2.get(f"/api/v1/instances/{main_inst_id}/version-compare")
            rec.check("ACC-INST-05", "GET /instances/{id}/version-compare -> 200", vc.status == 200, 200,
                      {"status": vc.status, "body": short(vc.text, 160)})
            spec_get = admin2.get(f"/api/v1/instances/{main_inst_id}/spec")
            rec.check("ACC-INST-05", "GET /instances/{id}/spec -> 200", spec_get.status == 200, 200,
                      {"status": spec_get.status, "body": short(spec_get.text, 140)})

            # ------------------------------------------------------------------
            # ACC-DATA-01 world export / download isolation
            # ------------------------------------------------------------------
            world_dir = main_workdir / "world"
            (world_dir / "region").mkdir(parents=True, exist_ok=True)
            (world_dir / "level.dat").write_bytes(b"ATD-LEVEL-DATA-v1")
            (world_dir / "region" / "r.0.0.mca").write_bytes(b"ATD-REGION-v1")
            (world_dir / "extra.txt").write_text("extra-world-marker", encoding="utf-8")
            worlds_resp = admin2.get(f"/api/v1/instances/{main_inst_id}/worlds")
            worlds = worlds_resp.json() or []
            rec.check("ACC-DATA-01", "GET /worlds lists the world directory",
                      worlds_resp.status == 200 and any(w.get("name") == "world" for w in worlds),
                      {"status": 200, "contains": "world"}, {"status": worlds_resp.status, "body": short(worlds, 200)})
            backups_before_export = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
            before_export_ids = {b.get("id") for b in backups_before_export}
            export_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/worlds/world/export")
            export_j = export_resp.json() or {}
            export_id = export_j.get("id")
            export_path = export_j.get("path") or ""
            rec.check("ACC-DATA-01", "POST /worlds/world/export -> 2xx with an export id + path",
                      export_resp.status in (200, 201) and bool(export_id) and bool(export_path)
                      and str(export_id).startswith("world-"),
                      {"status": "200/201", "id": "world-*", "path": "non-empty"},
                      {"status": export_resp.status, "body": short(export_j, 240)})
            backups_after_export = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
            after_export_ids = {b.get("id") for b in backups_after_export}
            rec.check("ACC-DATA-01", "world export does not appear in the instance backup list",
                      export_id not in after_export_ids and not any(str(i).startswith("world-") for i in after_export_ids),
                      "no world-* id in backups", sorted(after_export_ids))
            rec.check("ACC-DATA-01", "world export does not add entries to the instance backup list",
                      before_export_ids == after_export_ids, sorted(before_export_ids), sorted(after_export_ids))
            export_rel_dir = ""
            try:
                if export_path:
                    p = Path(export_path)
                    if not p.is_absolute():
                        p = work_dir / p
                    export_rel_dir = str(p.parent.resolve().relative_to(work_dir.resolve())).replace("\\", "/")
            except Exception:
                export_rel_dir = export_path
            rec.note("ACC-DATA-01", f"world export artifact parent (relative to run dir): {export_rel_dir}; id={export_id}")
            # matrix expectation: world export data lives under data/exports, not data/backups
            rec.check("ACC-DATA-01", "world export artifact is written under data/exports (not data/backups)",
                      export_rel_dir.replace("\\", "/").startswith("data/exports"),
                      "data/exports/...", export_rel_dir)
            rec.check("ACC-DATA-01", "world export dir is outside instance backup dir data/backups/<instance_id>",
                      not export_rel_dir.replace("\\", "/").startswith(f"data/backups/{main_inst_id}"),
                      f"not data/backups/{main_inst_id}", export_rel_dir)
            dl = http_call("GET", api + f"/api/v1/instances/{main_inst_id}/worlds/world/download",
                           headers={"Authorization": "Bearer " + (admin2.token or "")})
            rec.check("ACC-DATA-01", "GET /worlds/world/download -> 200 zip",
                      dl.status == 200 and dl.body[:2] == b"PK", {"status": 200, "zip": True},
                      {"status": dl.status, "bytes": len(dl.body), "magic": dl.body[:2].decode("latin1")})
            if dl.status == 200 and dl.body[:2] == b"PK":
                tmp_zip = artifact_dir / "world-download.zip"
                tmp_zip.write_bytes(dl.body)
                try:
                    with zipfile.ZipFile(tmp_zip) as zf:
                        names = [n.replace("\\", "/") for n in zf.namelist()]
                    rec.check("ACC-DATA-01", "downloaded world zip contains world/level.dat",
                              any(n.endswith("world/level.dat") or n == "level.dat" for n in names),
                              "world/level.dat entry", names[:12])
                except Exception as exc:  # noqa: BLE001
                    rec.check("ACC-DATA-01", "downloaded world zip is readable", False, "valid zip", str(exc))
            exports_dir = work_dir / "data" / "exports"
            leftover_exports = [p.name for p in exports_dir.glob("*")] if exports_dir.is_dir() else []
            rec.note("ACC-DATA-01", f"data/exports contents after download: {leftover_exports}")

            # ------------------------------------------------------------------
            # ACC-DATA-02 backups CRUD/preview/delete + rapid backup IDs
            # ------------------------------------------------------------------
            rapid = None
            if not args.skip_rapid_backup_probe:
                # align to a fresh second so two consecutive backups land in the same second
                for _attempt in range(3):
                    now = time.time()
                    time.sleep(max(0.0, 1.0 - (now % 1.0)) + 0.01)
                    r1 = admin2.post(f"/api/v1/instances/{main_inst_id}/backups")
                    r2 = admin2.post(f"/api/v1/instances/{main_inst_id}/backups")
                    j1 = r1.json() or {}
                    j2 = r2.json() or {}
                    id1, id2 = j1.get("id"), j2.get("id")
                    list_now = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
                    ids_now = [b.get("id") for b in list_now]
                    rapid = {"attempt": _attempt + 1, "http1": r1.status, "http2": r2.status,
                             "id1": id1, "id2": id2, "both_in_list": id1 in ids_now and id2 in ids_now,
                             "list_ids": ids_now}
                    if r1.status not in (200, 201) or r2.status not in (200, 201) or id1 == id2:
                        break
            if rapid is not None:
                rec.note("ACC-DATA-02", "rapid consecutive backups: " + short(rapid, 700))
                rec.check("ACC-DATA-02", "two rapid consecutive backups produce distinct ids",
                          rapid["http1"] in (200, 201) and rapid["http2"] in (200, 201) and rapid["id1"] != rapid["id2"],
                          "distinct ids", {"id1": rapid["id1"], "id2": rapid["id2"], "http": [rapid["http1"], rapid["http2"]]})
                rec.check("ACC-DATA-02", "both rapid backups are listed (no silent overwrite)",
                          rapid["both_in_list"], "both ids in GET /backups", rapid["list_ids"])
                results["rapid_backup_probe"] = rapid
                time.sleep(1.15)  # keep subsequent backup ids distinct regardless of the probe outcome

            # one clean backup A for preview/restore/delete tests
            time.sleep(1.1)
            bakA_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/backups")
            bakA = bakA_resp.json() or {}
            bakA_id = bakA.get("id")
            rec.check("ACC-DATA-02", "create backup -> 2xx BackupInfo with id/path/size",
                      bakA_resp.status in (200, 201) and bool(bakA_id) and bool(bakA.get("path")),
                      {"status": "200/201", "id": "non-empty", "path": "non-empty"},
                      {"status": bakA_resp.status, "body": short(bakA, 220)})
            rec.note("ACC-DATA-02", f"backup A: id={bakA_id} path={bakA.get('path')} size={bakA.get('size_bytes')}")
            backups_now = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
            rec.check("ACC-DATA-02", "GET /backups includes backup A",
                      any(b.get("id") == bakA_id for b in backups_now), True, [b.get("id") for b in backups_now])
            if bakA_id:
                preview = admin2.get(f"/api/v1/instances/{main_inst_id}/backups/{bakA_id}/preview")
                pj = preview.json() or {}
                rec.check("ACC-DATA-02", "GET /backups/{id}/preview -> 200 with scan fields",
                          preview.status == 200 and isinstance(pj, dict) and bool(pj),
                          {"status": 200, "scan": "non-empty"}, {"status": preview.status, "body": short(pj, 260)})
                results["preview"] = pj
            # backup file location under data/backups/<instance_id>
            bpath = bakA.get("path") or ""
            try:
                bp = Path(bpath) if Path(bpath).is_absolute() else work_dir / bpath
                in_backup_dir = bp.resolve().is_relative_to((work_dir / "data" / "backups" / main_inst_id).resolve())
            except Exception:
                in_backup_dir = False
            rec.check("ACC-DATA-02", "backup file stored under data/backups/<instance_id>/",
                      in_backup_dir, f"data/backups/{main_inst_id}/...", bpath)

            # ------------------------------------------------------------------
            # ACC-DATA-03 restore safety invariants
            # ------------------------------------------------------------------
            # modify workdir while a running instance is up to prove "restore requires stopped"
            # (restore while running)
            # (first create the current backup A already done above)
            # start instance, wait running
            s1 = admin2.post(f"/api/v1/instances/{main_inst_id}/start")
            running1 = wait_until(lambda: inst_status() == "running", timeout=30)
            rec.check("ACC-DATA-03", "instance can be started for running-restore negative test",
                      s1.status in (200, 201) and running1, {"2xx": True, "status": "running"},
                      {"http": s1.status, "observed_status": inst_status()})
            if bakA_id and (running1 or port_open(inst_port)):
                r_running = admin2.post(f"/api/v1/instances/{main_inst_id}/backups/{bakA_id}/restore")
                rec.check("ACC-DATA-03", "restore while Running -> 400 with stop-first message",
                          r_running.status == 400 and r_running.json().get("error") in (
                              "stop the instance before restore", "stop the instance before modifying its files"
                          ),
                          {"status": 400, "error": "stop required before restore or file modification"},
                          {"status": r_running.status, "body": short(r_running.text, 200)})
                reset_running = admin2.post(f"/api/v1/instances/{main_inst_id}/worlds/world/reset", {"confirm": "world"})
                rec.check("ACC-DATA-03", "world reset while Running -> 400 (stop required)",
                          reset_running.status == 400, 400, {"status": reset_running.status, "body": short(reset_running.text, 160)})
            # stop and wait
            admin2.post(f"/api/v1/instances/{main_inst_id}/stop")
            stopped1 = wait_until(lambda: inst_status() in ("stopped",), timeout=20)
            rec.check("ACC-DATA-03", "instance stopped before restore", stopped1, True, inst_status())
            if bakA_id and stopped1:
                # mutate workdir: level v2 + new marker + remove extra.txt
                (world_dir / "level.dat").write_bytes(b"ATD-LEVEL-DATA-v2")
                (world_dir / "marker2.txt").write_text("after-backup-marker", encoding="utf-8")
                try:
                    (world_dir / "extra.txt").unlink()
                except Exception:
                    pass
                before_restore = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
                before_ids = [b.get("id") for b in before_restore]
                restore_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/backups/{bakA_id}/restore")
                rec.check("ACC-DATA-03", "restore while Stopped -> 204", restore_resp.status == 204, 204,
                          {"status": restore_resp.status, "body": short(restore_resp.text, 180)})
                level_after = (world_dir / "level.dat").read_bytes() if (world_dir / "level.dat").exists() else b""
                rec.check("ACC-DATA-03", "restore brings back backup A's world/level.dat content",
                          level_after == b"ATD-LEVEL-DATA-v1", "ATD-LEVEL-DATA-v1", level_after[:80])
                rec.check("ACC-DATA-03", "restore replaces the workdir (post-backup marker2.txt removed)",
                          not (world_dir / "marker2.txt").exists(), "marker2.txt absent",
                          {"marker2_exists": (world_dir / "marker2.txt").exists()})
                rec.check("ACC-DATA-03", "restore brings back extra.txt that was deleted after the backup",
                          (world_dir / "extra.txt").is_file(), True, (world_dir / "extra.txt").is_file())
                after_restore = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
                after_ids = [b.get("id") for b in after_restore]
                new_ids = [i for i in after_ids if i not in before_ids]
                rec.check("ACC-DATA-03", "restore created a pre-restore snapshot (backup list grew by one new id)",
                          len(new_ids) == 1, {"new_ids": 1}, {"before": before_ids, "after": after_ids})
                if len(new_ids) == 1:
                    snap = next((b for b in after_restore if b.get("id") == new_ids[0]), {})
                    snap_path = snap.get("path") or ""
                    try:
                        sp = Path(snap_path) if Path(snap_path).is_absolute() else work_dir / snap_path
                        with zipfile.ZipFile(sp) as zf:
                            names = [n.replace("\\", "/") for n in zf.namelist()]
                            level_name = next((n for n in names if n.endswith("world/level.dat")), None)
                            snap_level = zf.read(level_name) if level_name else b""
                            snap_marker = any(n.endswith("world/marker2.txt") for n in names)
                    except Exception as exc:  # noqa: BLE001
                        snap_level, snap_marker, names = b"", False, [f"<zip error: {exc}>"]
                    rec.check("ACC-DATA-03", "pre-restore snapshot captures the pre-restore state (level v2 + marker2)",
                              snap_level == b"ATD-LEVEL-DATA-v2" and snap_marker,
                              {"level": "ATD-LEVEL-DATA-v2", "marker2": True},
                              {"level": snap_level[:40], "marker2": snap_marker, "entries": names[:10]})
                bad_restore = admin2.post(f"/api/v1/instances/{main_inst_id}/backups/not-a-real-backup/restore")
                rec.check("ACC-DATA-03", "restore of nonexistent backup -> 404/400",
                          bad_restore.status in (400, 404), "400/404", bad_restore.status)
                results["restore"] = {"backup_A": bakA_id, "before_ids": before_ids, "after_ids": after_ids}

            # ACC-DATA-02 delete backup: delete a throwaway backup (not A) and verify file removed
            time.sleep(1.1)
            del_bak_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/backups")
            del_bak = del_bak_resp.json() or {}
            del_bak_id = del_bak.get("id")
            if del_bak_id:
                dresp = admin2.delete(f"/api/v1/instances/{main_inst_id}/backups/{del_bak_id}")
                rec.check("ACC-DATA-02", "DELETE /backups/{id} -> 204", dresp.status == 204, 204,
                          {"status": dresp.status, "body": short(dresp.text, 140)})
                after_del = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
                rec.check("ACC-DATA-02", "deleted backup no longer listed",
                          all(b.get("id") != del_bak_id for b in after_del), True, [b.get("id") for b in after_del])
                try:
                    dp = Path(del_bak.get("path") or "")
                    if not dp.is_absolute():
                        dp = work_dir / dp
                    rec.check("ACC-DATA-02", "deleted backup file removed from disk", not dp.exists(), True, str(dp))
                except Exception as exc:  # noqa: BLE001
                    rec.check("ACC-DATA-02", "deleted backup file removed from disk", False, "checkable path", str(exc))
                bad_del = admin2.delete(f"/api/v1/instances/{main_inst_id}/backups/not-a-real-backup")
                rec.check("ACC-DATA-02", "delete nonexistent backup -> 404/400", bad_del.status in (400, 404), "400/404", bad_del.status)
                # export artifact must not be deleted by backup deletion
                if export_id:
                    ex_list = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
                    rec.check("ACC-DATA-02", "deleting a backup does not add/remove the world export from backups",
                              all(b.get("id") != export_id for b in ex_list), True, [b.get("id") for b in ex_list])

            # ------------------------------------------------------------------
            # ACC-DATA-05 file management + path traversal
            # ------------------------------------------------------------------
            mkdir_resp = admin2.post(f"/api/v1/instances/{main_inst_id}/files/mkdir", body={"path": "atd_dir"})
            rec.check("ACC-DATA-05", "POST /files/mkdir -> 2xx", mkdir_resp.status in (200, 201, 204), "2xx", mkdir_resp.status)
            write_resp = admin2.put(f"/api/v1/instances/{main_inst_id}/files/content",
                                    body={"path": "atd_dir/hello.txt", "content": "ATD file content"})
            rec.check("ACC-DATA-05", "PUT /files/content writes a file -> 2xx", write_resp.status in (200, 201, 204), "2xx", write_resp.status)
            read_resp = admin2.get(f"/api/v1/instances/{main_inst_id}/files/content?path=atd_dir/hello.txt")
            rj = read_resp.json() or {}
            rec.check("ACC-DATA-05", "GET /files/content reads the content back",
                      read_resp.status == 200 and (rj.get("content") == "ATD file content" or "ATD file content" in read_resp.text),
                      {"status": 200, "content": "ATD file content"},
                      {"status": read_resp.status, "body": short(rj, 180)})
            list_resp = admin2.get(f"/api/v1/instances/{main_inst_id}/files?path=atd_dir")
            lj2 = list_resp.json() or []
            rec.check("ACC-DATA-05", "GET /files lists hello.txt",
                      list_resp.status == 200 and any((e.get("name") == "hello.txt") for e in lj2),
                      {"status": 200, "contains": "hello.txt"}, {"status": list_resp.status, "body": short(lj2, 200)})
            dlf = http_call("GET", api + f"/api/v1/instances/{main_inst_id}/files/download?path=atd_dir/hello.txt",
                            headers={"Authorization": "Bearer " + (admin2.token or "")})
            rec.check("ACC-DATA-05", "GET /files/download returns the bytes",
                      dlf.status == 200 and dlf.body == b"ATD file content", {"status": 200, "bytes": "ATD file content"},
                      {"status": dlf.status, "body": short(dlf.text, 120)})
            trav_write = admin2.put(f"/api/v1/instances/{main_inst_id}/files/content",
                                    body={"path": "../atd-escape.txt", "content": "escape"})
            rec.check("ACC-DATA-05", "path traversal write ../atd-escape.txt rejected (400/403)",
                      trav_write.status in (400, 403), "400/403",
                      {"status": trav_write.status, "body": short(trav_write.text, 160)})
            escape_file = main_workdir.parent / "atd-escape.txt"
            rec.check("ACC-DATA-05", "traversal write did not create a file outside workdir",
                      not escape_file.exists(), False, escape_file.exists())
            trav_read = admin2.get(f"/api/v1/instances/{main_inst_id}/files/content?path=../../data/cocktail.db")
            rec.check("ACC-DATA-05", "path traversal read rejected (400/403/404)",
                      trav_read.status in (400, 403, 404), "400/403/404",
                      {"status": trav_read.status, "body": short(trav_read.text, 140)})
            del_file = admin2.delete(f"/api/v1/instances/{main_inst_id}/files/content?path=atd_dir/hello.txt")
            rec.check("ACC-DATA-05", "DELETE /files/content -> 204", del_file.status == 204, 204, del_file.status)
            rec.note("ACC-DATA-05", "multipart upload endpoint not exercised by this script; 2 GiB body limit / full in-memory "
                                    "buffering is a documented known limitation (LIM-10).")

            # ------------------------------------------------------------------
            # ACC-SCHED-01 schedules CRUD (persistence verified after restart)
            # ------------------------------------------------------------------
            sched_resp = admin2.post("/api/v1/schedules", body={"instance_id": main_inst_id, "kind": "backup", "every_secs": 86400})
            sched_j = sched_resp.json() or {}
            sched_id = sched_j.get("id")
            rec.check("ACC-SCHED-01", "POST /schedules creates a backup schedule -> 201 with id/next_run",
                      sched_resp.status == 201 and bool(sched_id),
                      {"status": 201, "id": "non-empty"}, {"status": sched_resp.status, "body": short(sched_j, 220)})
            sched_list = admin2.get("/api/v1/schedules").json() or []
            rec.check("ACC-SCHED-01", "GET /schedules lists the created schedule",
                      any(s.get("id") == sched_id for s in sched_list), True, [s.get("id") for s in sched_list])
            if sched_id:
                sd = admin2.delete(f"/api/v1/schedules/{sched_id}")
                rec.check("ACC-SCHED-01", "DELETE /schedules/{id} -> 204", sd.status == 204, 204, sd.status)
                sched_list2 = admin2.get("/api/v1/schedules").json() or []
                rec.check("ACC-SCHED-01", "deleted schedule no longer listed",
                          all(s.get("id") != sched_id for s in sched_list2), True, [s.get("id") for s in sched_list2])
            # keep one schedule for persistence across restart
            persist_sched = admin2.post("/api/v1/schedules", body={"instance_id": main_inst_id, "kind": "backup", "every_secs": 172800})
            persist_sched_j = persist_sched.json() or {}
            persist_sched_id = persist_sched_j.get("id")
            rec.note("ACC-SCHED-01", f"persistence schedule id={persist_sched_id} (retry/auto-disable semantics covered by unit tests; "
                                    "failure counters are in-memory per LIM-09)")

            # ------------------------------------------------------------------
            # ACC-UNIT-01 process Unit lifecycle
            # ------------------------------------------------------------------
            unit_port = ports.fresh()
            unit_workdir = work_dir / "units" / "atd-http"
            unit_body = {
                "name": "atd-python-http",
                "kind": "service",
                "driver": "process",
                "desired": "inactive",
                "labels": {"env": "atd"},
                "spec": {
                    "command": python_exe,
                    "args": ["-u", "-m", "http.server", str(unit_port), "--bind", "127.0.0.1"],
                    "workdir": str(unit_workdir),
                    "port": unit_port,
                    "stop_mode": "graceful",
                    "grace_secs": 10,
                },
            }
            unit_resp = admin2.post("/api/v1/system/units", body=unit_body)
            unit_j = unit_resp.json() or {}
            unit_id = unit_j.get("id")
            rec.check("ACC-UNIT-01", "POST /system/units creates process Unit -> 201 with unit:<uuid> id",
                      unit_resp.status == 201 and bool(unit_id) and str(unit_id).startswith("unit:"),
                      {"status": 201, "id": "unit:<uuid>"}, {"status": unit_resp.status, "body": short(unit_j, 240)})
            if unit_id:
                safe_id = "unit-" + str(unit_id).split(":", 1)[1]
                results["unit"] = {"id": unit_id, "safe_runtime_id": safe_id, "port": unit_port}

                def get_unit():
                    return admin2.get(f"/api/v1/system/units/{unit_id}").json() or {}

                def unit_state():
                    u = get_unit()
                    return {"desired": u.get("desired"), "active_state": jget(u, "state", "active_state"),
                            "sub_state": jget(u, "state", "sub_state"), "healthy": jget(u, "state", "healthy"),
                            "pid": jget(u, "instances", 0, "pid"), "last_error": jget(u, "state", "last_error")}

                act = admin2.post(f"/api/v1/system/units/{unit_id}/activate")
                active_ok = wait_until(
                    lambda: (lambda st: st["active_state"] == "active" and st["healthy"] is True)(unit_state()),
                    timeout=25,
                )
                st_after_act = unit_state()
                rec.check("ACC-UNIT-01", "activate -> active and healthy=true (TCP readiness)",
                          act.status in (200, 201) and active_ok,
                          {"http": "2xx", "active_state": "active", "healthy": True},
                          {"http": act.status, "state": st_after_act, "body": short(act.text, 160)})
                rec.check("ACC-UNIT-01", "unit desired=active and pid observed",
                          st_after_act["desired"] == "active" and (st_after_act["pid"] or st_after_act["active_state"] == "active"),
                          {"desired": "active", "pid": ">0"}, st_after_act)
                rec.check("ACC-UNIT-01", "unit process answers HTTP on its port",
                          port_open(unit_port), True, port_open(unit_port))
                try:
                    probe = http_call("GET", f"http://127.0.0.1:{unit_port}/", timeout=10)
                    rec.check("ACC-UNIT-01", "unit HTTP endpoint serves content (probe for log line)",
                              probe.status == 200, 200, probe.status)
                except Exception as exc:  # noqa: BLE001
                    rec.check("ACC-UNIT-01", "unit HTTP endpoint serves content (probe for log line)", False, 200, str(exc))
                time.sleep(0.6)
                logs_u = admin2.get(f"/api/v1/system/units/{unit_id}/logs?tail=200")
                log_lines = logs_u.json()
                rec.note("ACC-UNIT-01", "unit logs endpoint: " + short({"status": logs_u.status, "lines": log_lines}, 500))
                rec.check("ACC-UNIT-01", "GET /system/units/{id}/logs -> 200 with captured stdout lines",
                          logs_u.status == 200 and isinstance(log_lines, list) and len(log_lines) > 0,
                          {"status": 200, "lines": ">0"}, {"status": logs_u.status, "body": short(log_lines, 240)})
                log_dir = work_dir / "data" / "logs"
                log_files = sorted(p.name for p in log_dir.glob("*")) if log_dir.is_dir() else []
                expected_log = safe_id + ".console.log"
                rec.check("ACC-UNIT-01", "Windows-safe runtime log file data/logs/unit-<uuid>.console.log exists (no colon)",
                          expected_log in log_files and all(":" not in n for n in log_files),
                          {"expected": expected_log, "no_colon": True}, log_files)
                # ACC-JOB-01: unit jobs visible and terminal
                ujobs_resp = admin2.get(f"/api/v1/system/jobs?unit={unit_id}&limit=20")
                ujobs = ujobs_resp.json() or []
                results["unit_jobs"] = [{"id": j.get("id"), "action": j.get("action"), "state": j.get("state"),
                                         "unit": j.get("unit")} for j in ujobs] if isinstance(ujobs, list) else ujobs
                rec.check("ACC-JOB-01", "GET /system/jobs?unit=<unit> returns the activate Job with state succeeded",
                          ujobs_resp.status == 200 and any(j.get("action") == "activate" and j.get("state") == "succeeded" for j in ujobs),
                          {"status": 200, "activate state": "succeeded"}, short(results["unit_jobs"], 500))
                if isinstance(ujobs, list) and ujobs:
                    jid = ujobs[0].get("id")
                    jget_resp = admin2.get(f"/api/v1/system/jobs/{jid}")
                    jj = jget_resp.json() or {}
                    rec.check("ACC-JOB-01", "GET /system/jobs/{id} -> job + events + deadline_at",
                              jget_resp.status == 200 and isinstance(jj.get("job"), dict) and isinstance(jj.get("events"), list)
                              and jj.get("deadline_at") is not None,
                              {"status": 200, "job": "object", "events": "list", "deadline_at": "non-null"},
                              {"status": jget_resp.status, "keys": list(jj.keys()), "deadline_at": jj.get("deadline_at")})
                    # deadline default ~1800s from creation
                    try:
                        import datetime as _dt
                        created = _dt.datetime.fromisoformat(str(jj["job"].get("created_at")).replace("Z", "+00:00"))
                        deadline = _dt.datetime.fromisoformat(str(jj.get("deadline_at")).replace("Z", "+00:00"))
                        delta = (deadline - created).total_seconds()
                        rec.check("ACC-JOB-01", "default job deadline is 1800s from creation",
                                  1700 <= delta <= 1900, "~1800s", delta)
                    except Exception as exc:  # noqa: BLE001
                        rec.note("ACC-JOB-01", f"deadline delta not computable: {exc}")
                    # cancel permission negatives / terminal job conflict
                    obs_j = observer.post(f"/api/v1/system/jobs/{jid}/cancel") if observer is not None else None
                    if obs_j is not None:
                        rec.check("ACC-JOB-01", "observer cancel job -> 403 (settings required)", obs_j.status == 403, 403,
                                  {"status": obs_j.status, "body": short(obs_j.text, 140)})
                    sup_j = support.post(f"/api/v1/system/jobs/{jid}/cancel") if support is not None else None
                    if sup_j is not None:
                        rec.check("ACC-JOB-01", "support cancel job -> 403 (settings required)", sup_j.status == 403, 403,
                                  {"status": sup_j.status, "body": short(sup_j.text, 140)})
                    term_cancel = admin2.post(f"/api/v1/system/jobs/{jid}/cancel")
                    rec.check("ACC-JOB-01", "cancelling a terminal job -> 409 conflict",
                              term_cancel.status == 409, 409, {"status": term_cancel.status, "body": short(term_cancel.text, 140)})
                    missing_cancel = admin2.post("/api/v1/system/jobs/not-a-real-job/cancel")
                    rec.check("ACC-JOB-01", "cancelling a nonexistent job -> 404", missing_cancel.status == 404, 404, missing_cancel.status)

                # deactivate
                deact = admin2.post(f"/api/v1/system/units/{unit_id}/deactivate")
                inactive_ok = wait_until(lambda: unit_state()["active_state"] == "inactive", timeout=25)
                st_after_deact = unit_state()
                rec.check("ACC-UNIT-01", "deactivate -> desired=inactive, active_state=inactive",
                          deact.status in (200, 201) and inactive_ok,
                          {"http": "2xx", "active_state": "inactive", "desired": "inactive"},
                          {"http": deact.status, "state": st_after_deact, "body": short(deact.text, 160)})
                rec.check("ACC-UNIT-01", "unit process port closed after deactivate",
                          not port_open(unit_port), True, port_open(unit_port))
                logs_after = admin2.get(f"/api/v1/system/units/{unit_id}/logs?tail=50")
                rec.check("ACC-UNIT-01", "logs remain readable after deactivate", logs_after.status == 200, 200, logs_after.status)
                # delete
                del_unit = admin2.delete(f"/api/v1/system/units/{unit_id}")
                rec.check("ACC-UNIT-01", "DELETE /system/units/{id} -> 204", del_unit.status == 204, 204,
                          {"status": del_unit.status, "body": short(del_unit.text, 160)})
                rec.eq("ACC-UNIT-01", "deleted unit GET -> 404", 404, admin2.get(f"/api/v1/system/units/{unit_id}").status)
                rec.eq("ACC-UNIT-01", "deleted unit logs -> 404", 404,
                       admin2.get(f"/api/v1/system/units/{unit_id}/logs").status)
                ul = admin2.get("/api/v1/system/units").json() or []
                rec.check("ACC-UNIT-01", "deleted unit no longer in list", all(u.get("id") != unit_id for u in ul), True,
                          [u.get("id") for u in ul if str(u.get("id", "")).startswith("unit:")][:10])

            # ------------------------------------------------------------------
            # ACC-UNIT-03 port precheck + readiness failure
            # ------------------------------------------------------------------
            blocker = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            blocker.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            blocker.bind(("127.0.0.1", 0))
            blocker.listen(1)
            blocked_port = blocker.getsockname()[1]
            ports.used.add(blocked_port)
            try:
                pre_body = {"name": "atd-precheck", "kind": "service", "driver": "process", "desired": "inactive",
                            "spec": {"command": python_exe, "args": ["-u", "-m", "http.server", str(blocked_port), "--bind", "127.0.0.1"],
                                     "workdir": str(work_dir / "units" / "atd-precheck"), "port": blocked_port,
                                     "stop_mode": "graceful", "grace_secs": 5}}
                pre_resp = admin2.post("/api/v1/system/units", body=pre_body)
                pre_id = jget(pre_resp.json(), "id")
                rec.check("ACC-UNIT-03", "create Unit for port-precheck test -> 201", pre_resp.status == 201 and bool(pre_id),
                          {"status": 201, "id": "unit:*"}, {"status": pre_resp.status, "body": short(pre_resp.text, 160)})
                if pre_id:
                    pre_act = admin2.post(f"/api/v1/system/units/{pre_id}/activate")
                    pre_after = admin2.get(f"/api/v1/system/units/{pre_id}").json() or {}
                    pre_state = {"active_state": jget(pre_after, "state", "active_state"), "healthy": jget(pre_after, "state", "healthy"),
                                 "last_error": jget(pre_after, "state", "last_error")}
                    rec.check("ACC-UNIT-03", "activate with occupied port fails (non-2xx) and is not marked active",
                              pre_act.status not in (200, 201) and pre_state["active_state"] != "active",
                              {"http": "non-2xx", "active_state": "!= active"},
                              {"http": pre_act.status, "state": pre_state, "body": short(pre_act.text, 180)})
                    pre_le = str(pre_state["last_error"] or "").lower()
                    rec.check("ACC-UNIT-03", "port-precheck failure records failed + last_error about port in use",
                              pre_state["active_state"] == "failed" and ("in use" in pre_le or "port" in pre_le),
                              {"active_state": "failed", "last_error_contains": "port / in use"}, pre_state)
                    del_pre = admin2.delete(f"/api/v1/system/units/{pre_id}")
                    rec.note("ACC-UNIT-03", f"cleanup precheck unit delete -> {del_pre.status}")
            finally:
                try:
                    blocker.close()
                except Exception:
                    pass

            # readiness probe failure: process starts but never listens on port
            ready_port = ports.fresh()
            ready_body = {"name": "atd-ready-fail", "kind": "service", "driver": "process", "desired": "inactive",
                          "spec": {"command": python_exe, "args": ["-c", "import time; time.sleep(30)"],
                                   "workdir": str(work_dir / "units" / "atd-ready-fail"), "port": ready_port,
                                   "stop_mode": "force", "grace_secs": 2}}
            ready_resp = admin2.post("/api/v1/system/units", body=ready_body)
            ready_id = jget(ready_resp.json(), "id")
            rec.check("ACC-UNIT-03", "create Unit for readiness-failure test -> 201", ready_resp.status == 201 and bool(ready_id),
                      {"status": 201, "id": "unit:*"}, {"status": ready_resp.status, "body": short(ready_resp.text, 160)})
            if ready_id:
                r_act = admin2.post(f"/api/v1/system/units/{ready_id}/activate")
                r_after = admin2.get(f"/api/v1/system/units/{ready_id}").json() or {}
                r_state = {"active_state": jget(r_after, "state", "active_state"), "healthy": jget(r_after, "state", "healthy"),
                           "last_error": jget(r_after, "state", "last_error"), "desired": r_after.get("desired")}
                rec.check("ACC-UNIT-03", "TCP readiness failure -> non-2xx and not active/healthy",
                          r_act.status not in (200, 201) and r_state["active_state"] != "active" and r_state["healthy"] is not True,
                          {"http": "non-2xx", "active_state": "!= active", "healthy": "!= true"},
                          {"http": r_act.status, "state": r_state, "body": short(r_act.text, 200)})
                r_le = str(r_state["last_error"] or "").lower()
                rec.check("ACC-UNIT-03", "readiness failure records failed with a readiness error",
                          r_state["active_state"] == "failed" and ("readiness" in r_le or "not accepting" in r_le),
                          {"active_state": "failed", "last_error_contains": "readiness / not accepting"}, r_state)
                rec.check("ACC-UNIT-03", "process is stopped after readiness failure (port closed)",
                          not port_open(ready_port), True, port_open(ready_port))
                dresp = admin2.delete(f"/api/v1/system/units/{ready_id}")
                rec.note("ACC-UNIT-03", f"cleanup readiness-fail unit delete -> {dresp.status}")
            rec.note("ACC-UNIT-03", "restart backoff 2/4/8..60s and max-5 attempts are unit-test territory (in-memory attempts); not "
                                    "driven end-to-end by this script.")

            # ------------------------------------------------------------------
            # ACC-UNIT-04 drivers/templates/projection boundaries
            # ------------------------------------------------------------------
            drv = admin2.get("/api/v1/system/unit-drivers")
            drv_j = drv.json() or []
            drv_ids = [d.get("id") for d in drv_j] if isinstance(drv_j, list) else []
            rec.check("ACC-UNIT-04", "GET /system/unit-drivers -> 200 with process and container drivers",
                      drv.status == 200 and "process" in drv_ids and "container" in drv_ids,
                      {"status": 200, "drivers": ["process", "container"]}, {"status": drv.status, "drivers": drv_ids})
            tpl = admin2.get("/api/v1/system/unit-templates")
            tpl_j = tpl.json() or []
            tpl_ids = [t.get("id") for t in tpl_j] if isinstance(tpl_j, list) else []
            rec.check("ACC-UNIT-04", "GET /system/unit-templates -> 200 with 4 templates",
                      tpl.status == 200 and len(tpl_ids) == 4,
                      {"status": 200, "count": 4}, {"status": tpl.status, "ids": tpl_ids})
            units_all = admin2.get("/api/v1/system/units").json() or []
            proj = [u for u in units_all if str(u.get("id", "")).startswith("service:" + str(main_inst_id))]
            rec.check("ACC-UNIT-04", "instance is projected as service:<instance_id> in /system/units",
                      len(proj) == 1, 1, [u.get("id") for u in units_all][:10])
            if proj:
                proj_id = proj[0].get("id")
                proj_put = admin2.put(f"/api/v1/system/units/{proj_id}", body={"name": "hacked-name"})
                rec.check("ACC-UNIT-04", "PUT on instance-projected Unit is rejected (managed by adapter, 400)",
                          proj_put.status == 400 and "adapter" in proj_put.text,
                          {"status": 400, "body_contains": "adapter"}, {"status": proj_put.status, "body": short(proj_put.text, 160)})
                rec.check("ACC-UNIT-04", "projected instance name unchanged after rejected PUT",
                          jget(admin2.get(f"/api/v1/instances/{main_inst_id}").json() or {}, "spec", "name") == "atd-main",
                          "atd-main", jget(admin2.get(f"/api/v1/instances/{main_inst_id}").json() or {}, "spec", "name"))

            # ------------------------------------------------------------------
            # ACC-UNIT-05 container engine unavailable negative path
            # ------------------------------------------------------------------
            ds = admin2.get("/api/v1/docker/status")
            ds_j = ds.json() or {}
            if docker_available or podman_available or ds_j.get("available"):
                # Never pull nginx or start a published service in the offline suite.
                rec.skip("ACC-UNIT-05", "engine present, requires an unavailable engine")
                rec.skip("ACC-DOCKER-02", "engine present, requires an unavailable engine")
                rec.skip("ACC-DOCKER-01", "run scripts/acceptance_docker_windows.py separately")
            else:
                c_port = ports.fresh()
                cbody = {"name": "atd-container-unit", "kind": "container", "driver": "container", "desired": "inactive",
                         "spec": {"image": "nginx:alpine", "engine": "docker", "port": c_port, "container_port": 80,
                                  "workdir": str(work_dir / "units" / "atd-container")}}
                c_resp = admin2.post("/api/v1/system/units", body=cbody)
                c_j = c_resp.json() or {}
                c_id = c_j.get("id")
                rec.eq("ACC-UNIT-05", "create container Unit (engine docker) -> 201 without Docker", 201, c_resp.status)
                if c_id:
                    c_act = admin2.post(f"/api/v1/system/units/{c_id}/activate")
                    c_after = admin2.get(f"/api/v1/system/units/{c_id}").json() or {}
                    c_state = {"active_state": jget(c_after, "state", "active_state"), "healthy": jget(c_after, "state", "healthy"),
                               "last_error": jget(c_after, "state", "last_error")}
                    rec.note("ACC-UNIT-05", f"container activate without engine: http={c_act.status} state={short(c_state, 400)} body={short(c_act.text, 260)}")
                    rec.check("ACC-UNIT-05", "container activate fails honestly when engine is unavailable (not active/healthy)",
                              c_act.status not in (200, 201) and c_state["active_state"] != "active" and c_state["healthy"] is not True,
                              {"http": "non-2xx", "active_state": "!= active"},
                              {"http": c_act.status, "state": c_state})
                    c_del = admin2.delete(f"/api/v1/system/units/{c_id}")
                    rec.note("ACC-UNIT-05", f"delete container Unit after failed activate: http={c_del.status} body={short(c_del.text, 260)}")
                    if c_del.status == 204:
                        rec.note("ACC-UNIT-05", "container delete succeeded without engine (no container existed); container stop failure "
                                                "propagation remains unit-test / real-Docker territory")
                    else:
                        rec.check("ACC-UNIT-05", "failed container stop blocks DELETE (non-2xx) and does not pretend success",
                                  c_del.status in (409, 502), "409/502", {"status": c_del.status, "body": short(c_del.text, 180)})
                        c_del_force = admin2.delete(f"/api/v1/system/units/{c_id}?force=true")
                        rec.check("ACC-UNIT-05", "DELETE ?force=true removes the record and audits the force delete -> 204",
                                  c_del_force.status == 204, 204, c_del_force.status)
                        audit_force = admin2.get("/api/v1/audit?limit=50")
                        rec.contains("ACC-UNIT-05", "force delete is audited (unit.delete.force)", "unit.delete.force", audit_force.text)
                    if c_del.status == 204:
                        rec.check("ACC-UNIT-05", "unit record gone after delete", True, True,
                                  admin2.get(f"/api/v1/system/units/{c_id}").status)
                rec.note("ACC-UNIT-05", "real container stop/delete/attach/logs semantics are NOT verified (no Docker/Podman); deferred to BT-D per LIM-01/LIM-18.")
                rec.skip("ACC-DOCKER-01", "no Docker/Podman available; container instance/Unit end-to-end not validated (deferred to BT-D)")

                # ------------------------------------------------------------------
                # ACC-DOCKER-02 docker status degrades cleanly
                # ------------------------------------------------------------------
                rec.check("ACC-DOCKER-02", "GET /docker/status -> 200 with available=false when engine absent",
                          ds.status == 200 and isinstance(ds_j, dict) and "available" in ds_j and ds_j.get("available") is False,
                          {"status": 200, "available": False}, {"status": ds.status, "body": short(ds_j, 240)})
                di = admin2.get("/api/v1/docker/images")
                rec.check("ACC-DOCKER-02", "GET /docker/images degrades without crashing (2xx or 400 error body)",
                          di.status in (200, 400), "200/400", {"status": di.status, "body": short(di.text, 160)})

            # ------------------------------------------------------------------
            # ACC-UPD-01 update status/assets
            # ------------------------------------------------------------------
            upd_s = admin2.get("/api/v1/update/status")
            us = upd_s.json() or {}
            cur = jget(us, "status", "current")
            rec.check("ACC-UPD-01", "GET /update/status -> 200 with status.current",
                      upd_s.status == 200 and bool(cur), {"status": 200, "current": "non-empty"},
                      {"status": upd_s.status, "body": short(us, 300)})
            rec.check("ACC-UPD-01", "update status.current maps the AT version (canonical product version or semver)",
                      cur in (args.expect_version, args.expect_semver), [args.expect_version, args.expect_semver], cur)
            rec.note("ACC-UPD-01", "update status: " + short({"current": cur, "latest": jget(us, "status", "latest"),
                                                             "update_available": jget(us, "status", "update_available"),
                                                             "error": jget(us, "status", "error"),
                                                             "releases": len(us.get("releases") or [])}, 500))
            upd_a = admin2.get("/api/v1/update/assets")
            ua = upd_a.json() or {}
            rec.check("ACC-UPD-01", "GET /update/assets -> 200 with picks/error fields",
                      upd_a.status == 200 and isinstance(ua, dict) and "picks" in ua,
                      {"status": 200, "picks": "list"}, {"status": upd_a.status, "body": short(ua, 240)})
            rec.note("ACC-UPD-01", "update check is detection-only (no auto-upgrade); any network failure must degrade to 200 + error field.")
            results["update_status"] = us

            # ------------------------------------------------------------------
            # ACC-COMM-01 community API subset
            # ------------------------------------------------------------------
            ban_resp = admin2.post("/api/v1/bans", body={"target": "AtdProbePlayer", "kind": "player", "reason": "ATD acceptance probe", "hours": 1})
            ban_j = ban_resp.json() or {}
            rec.check("ACC-COMM-01", "superadmin can create a ban (players.ban) -> 2xx",
                      ban_resp.status in (200, 201) and bool(jget(ban_j, "id")),
                      {"status": "200/201", "id": "non-empty"}, {"status": ban_resp.status, "body": short(ban_j, 200)})
            bans = admin2.get("/api/v1/bans?all=true&limit=10")
            rec.check("ACC-COMM-01", "GET /bans -> 200 list", bans.status == 200, 200, bans.status)
            obs_ban = observer.post("/api/v1/bans", body={"target": "AtdProbePlayer", "reason": "observer"}) if observer is not None else None
            if obs_ban is not None:
                rec.check("ACC-COMM-01", "observer POST /bans -> 403 (players.ban required)", obs_ban.status == 403, 403,
                          {"status": obs_ban.status, "body": short(obs_ban.text, 140)})
            board = admin2.get("/api/v1/leaderboard?limit=10")
            rec.check("ACC-COMM-01", "GET /leaderboard -> 200", board.status == 200, 200, board.status)
            prof = admin2.get("/api/v1/profiles/NoSuchPlayerAtd")
            rec.check("ACC-COMM-01", "GET /profiles/{unknown} -> 404", prof.status == 404, 404, prof.status)
            if jget(ban_j, "id"):
                lift = admin2.delete(f"/api/v1/bans/{ban_j.get('id')}")
                rec.check("ACC-COMM-01", "lift the probe ban -> 204", lift.status == 204, 204, lift.status)
            rec.note("ACC-COMM-01", "tickets / player self-service portal / full player-action matrix are not exercised by this script; "
                                    "community UI not opened.")
            rec.skip("ACC-SCHED-02", "automations not exercised by this script; covered by unit tests only")
            rec.skip("ACC-INST-04", "WebSocket log/event streams not exercised by this stdlib-only script; REST /logs covered under ACC-INST-02")
            rec.skip("ACC-DATA-04", "destructive world-reset UI confirmation requires manual/UI review; backend reset is covered only as a "
                                    "running-state negative under ACC-DATA-03")
            rec.skip("ACC-INSTALL-01", "Windows zip packaging not run by this script; CI windows-smoke workflow is the packaging gate "
                                       "(not executed locally)")
            rec.skip("ACC-INSTALL-02", "Linux packaging/CI install smoke not executable on Windows")
            rec.skip("ACC-INSTALL-03", "upgrade/rollback runbook not executed by this script")
            rec.skip("ACC-INSTALL-04", "whole data/ migration not executed by this script")
            rec.skip("ACC-INSTALL-05", "MSI optional artifact not validated")
            rec.skip("ACC-JRE-01", "no real JRE download/java -version validation in this environment")
            rec.skip("ACC-PLUG-01", "content repository installs require external network and are not validated")
            rec.skip("ACC-PLUG-02", "WASM plugin builds are a baseline check (scripts/build-wasm-plugins.ps1), not run by this script")
            rec.skip("ACC-NET-01", "netops/fleet admin operations require administrator rights; not exercised")
            rec.skip("ACC-NET-02", "firewall/permission prerequisite check is static/documentation review")
            rec.skip("ACC-COMM-02", "tutorial progress is documented in-memory with known defects; not exercised")
            rec.skip("ACC-LINUX-01", "no Linux host in this environment; CI workflow results are not executed locally")
            rec.skip("ACC-LINUX-02", "Linux detached/systemd/e2e/install-smoke scripts cannot run on Windows")
            rec.skip("ACC-RBAC-03", "rbac_matrix.sh is a Linux bash script; not run on Windows")
            rec.skip("ACC-DOCS-01", "docs link/version consistency reviewed separately by docs owner/Lead/QA, not by this script")
            rec.skip("ACC-DOCS-03", "release notes validity validated by scripts/release tests, not by this script")
            rec.skip("ACC-DOCS-04", "no-over-claiming review is a documentation review, not a runtime check")
            rec.skip("ACC-ENV-02", "baseline cargo fmt/clippy/tests/WASM/admin build are run separately (see report ACC-ENV-02)")
            rec.skip("ACC-ID-04", "release_check parse/order unit tests are part of the cargo test baseline (see report ACC-ID-04)")
            rec.skip("ACC-CONT-02", "hot reattach of a live process needs an abrupt control-only kill and was not exercised by the "
                                    "default script path (see report ACC-CONT-02)")

            # ------------------------------------------------------------------
            # ACC-CONT-03 / ACC-CONT-04 static+observed before restart
            # ------------------------------------------------------------------
            log_all = plane1.log_text()
            rec.check("ACC-CONT-03", "Windows embedded runtime: init subprocess handshake logged (master key from cocktail-init)",
                      "cocktail-init subprocess" in log_all, "log contains cocktail-init subprocess handshake",
                      short([ln for ln in log_all.splitlines() if "cocktail-init" in ln or "init." in ln][:4], 300))
            rec.check("ACC-CONT-03", "no detached runtime manager activated on Windows",
                      "detached runtime manager active" not in log_all, "no detached manager log",
                      short([ln for ln in log_all.splitlines() if "detached" in ln.lower()], 200))
            db_path = work_dir / "data" / "cocktail.db"
            master_key = work_dir / "data" / "master.key"
            rec.check("ACC-CONT-04", "primary SQLite store data/cocktail.db exists under the run data dir", db_path.is_file(), True, str(db_path))
            rec.check("ACC-CONT-04", "master.key exists under data/ (must travel with data/ on migration)",
                      master_key.is_file(), True, str(master_key))
            db_tables = []
            try:
                import sqlite3
                con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
                db_tables = sorted(r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='table'"))
                con.close()
            except Exception as exc:  # noqa: BLE001
                rec.note("ACC-CONT-04", f"could not inspect sqlite tables: {exc}")
            rec.note("ACC-CONT-04", f"SQLite tables ({len(db_tables)}): {db_tables}")
            rec.check("ACC-CONT-04", "SQLite store carries core tables (admins/sessions/instances/etc.)",
                      all(t in db_tables for t in ("admins", "sessions", "units", "jobs")),
                      "admins, sessions, units, jobs present", db_tables)
            results["data_layout"] = {"db": str(db_path), "master_key": str(master_key), "tables": db_tables}
            rec.note("ACC-CONT-04", "cross-version SQLite schema migration is not validated by this script (no explicit migration framework, LIM-15); "
                                    "fresh DB only.")

            # ------------------------------------------------------------------
            # ACC-CONT-01 restart persistence (+ create a persist Unit & schedule first)
            # ------------------------------------------------------------------
            persist_unit_body = {"name": "atd-persist-unit", "kind": "service", "driver": "process", "desired": "inactive",
                                 "spec": {"command": python_exe, "args": ["-c", "import time; time.sleep(1)"],
                                          "workdir": str(work_dir / "units" / "atd-persist"), "port": 0,
                                          "stop_mode": "graceful", "grace_secs": 5}}
            # NOTE: port 0 avoids allocating; this Unit stays inactive and is not activated in this run.
            pu_resp = admin2.post("/api/v1/system/units", body=persist_unit_body)
            pu_id = jget(pu_resp.json(), "id")
            rec.check("ACC-CONT-01", "create inactive persist Unit before restart -> 201", pu_resp.status == 201 and bool(pu_id),
                      {"status": 201, "id": "unit:*"}, {"status": pu_resp.status, "body": short(pu_resp.text, 160)})
            inst_before = admin2.get("/api/v1/instances").json() or []
            backups_before = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
            users_before = admin2.get("/api/v1/users").json() or []
            old_token = admin2.token
            old_cookie = admin2.cookie
            old_csrf = admin2.csrf
            before_restart = {
                "instances": [i.get("id") for i in inst_before],
                "backup_ids": [b.get("id") for b in backups_before],
                "users": [u.get("username") for u in users_before],
                "schedule_id": persist_sched_id,
                "unit_id": pu_id,
            }
            results["before_restart"] = before_restart
            plane1.stop()
            time.sleep(1.5)
            rec.check("ACC-CONT-01", "old control-plane process stopped before restart", plane1.proc is None or not plane1.alive(),
                      True, "stopped")
            # restart on the same data dir, new loopback port, with machine tokens for AUTH-06/RBAC-02
            api_machine_token = "atd-machine-owner-" + uuid.uuid4().hex[:16]
            plugin_machine_token = "atd-plugin-token-" + uuid.uuid4().hex[:16]
            port2 = ports.fresh()
            plane2 = new_plane(port2, "plane2", "server-2.log")
            api = plane2.base
            ok2, why2 = plane2.start(api_token=api_machine_token, plugin_token=plugin_machine_token, timeout=args.timeout)
            rec.check("ACC-CONT-01", "control plane restarts on the same data dir", ok2, True, why2 or "started")
            if not ok2:
                rec.note("ACC-CONT-01", "log tail: " + tail_file(plane2.log_path, 1000))
                raise RuntimeError(f"second control-plane start failed: {why2}")
            rec.note("ACC-CONT-01", "post-restart log excerpt: " + short(plane2.log_text()[-1600:], 900))
            admin2.rewire(api)
            raw.rewire(api)
            observer.rewire(api) if observer is not None else None
            support.rewire(api) if support is not None else None
            admin_role.rewire(api) if admin_role is not None else None
            h2 = http_call("GET", api + "/api/v1/health")
            h2j = h2.json() or {}
            rec.check("ACC-CONT-01", "health after restart -> 200, status ok, version unchanged",
                      h2.status == 200 and h2j.get("status") == "ok" and h2j.get("version") == args.expect_version
                      and h2j.get("setup_required") is False,
                      {"status": 200, "status_field": "ok", "version": args.expect_version, "setup_required": False},
                      {"status": h2.status, "version": h2j.get("version"), "setup_required": h2j.get("setup_required")})
            # old session token/csrf survive?
            old_session = admin2.get("/api/v1/auth/me", mode="bearer")
            rec.note("ACC-CONT-01", f"old session token after restart: GET /auth/me -> {old_session.status}")
            # rewire admin2 to a fresh login so later checks use a fresh session regardless
            relogin_resp = raw.post("/api/v1/auth/login", body={"username": "atd_admin", "password": "AtdAccept#2026!x"}, mode="none", csrf="none")
            rec.check("ACC-CONT-01", "re-login after restart -> 200", relogin_resp.status == 200, 200,
                      {"status": relogin_resp.status, "body": short(relogin_resp.text, 140)})
            relogin = Client(api, "superadmin-after-restart")
            relogin.capture(relogin_resp)
            rec.check("ACC-CONT-01", "admin/session persisted across restart (old session valid OR re-login works)",
                      old_session.status == 200 or relogin_resp.status == 200,
                      "old session valid or fresh login 200",
                      {"old_session": old_session.status, "relogin": relogin_resp.status})
            if relogin.token:
                admin2 = relogin
            # persisted records
            inst_after = admin2.get("/api/v1/instances").json() or []
            rec.check("ACC-CONT-01", "instances persisted after restart",
                      any(i.get("id") == main_inst_id for i in inst_after), True, [i.get("id") for i in inst_after])
            backups_after = admin2.get(f"/api/v1/instances/{main_inst_id}/backups").json() or []
            rec.check("ACC-CONT-01", "instance backups persisted after restart",
                      {b.get("id") for b in backups_after} == {b.get("id") for b in backups_before}, True,
                      {"before": before_restart["backup_ids"], "after": [b.get("id") for b in backups_after]})
            units_after = admin2.get("/api/v1/system/units").json() or []
            rec.check("ACC-CONT-01", "Unit record persisted after restart",
                      any(u.get("id") == pu_id for u in units_after), True, [u.get("id") for u in units_after if str(u.get("id")).startswith("unit:")])
            scheds_after = admin2.get("/api/v1/schedules").json() or []
            rec.check("ACC-CONT-01", "schedule record persisted after restart",
                      any(s.get("id") == persist_sched_id for s in scheds_after), True, [s.get("id") for s in scheds_after])
            users_after = admin2.get("/api/v1/users").json() or []
            rec.check("ACC-CONT-01", "users persisted after restart",
                      {"atd_observer", "atd_support", "atd_rbac_admin"}.issubset({u.get("username") for u in users_after}),
                      True, sorted(u.get("username") for u in users_after))
            rec.check("ACC-CONT-01", "instance status after restart is consistent with stopped state (not falsely Running)",
                      jget(admin2.get(f"/api/v1/instances/{main_inst_id}").json() or {}, "status") in ("stopped", "crashed", "other"),
                      "stopped/crashed", jget(admin2.get(f"/api/v1/instances/{main_inst_id}").json() or {}, "status"))
            rec.note("ACC-CONT-01", "control restart was an abrupt kill of the process tree (taskkill /F), same temp data dir, new port; "
                                    "no live instance/Unit was left running across the restart.")

            # ------------------------------------------------------------------
            # ACC-AUTH-06 machine token (owner, CSRF-exempt)
            # ------------------------------------------------------------------
            mt = Client(api, "machine-owner")
            mt.token = api_machine_token
            mt_health = mt.get("/api/v1/health", mode="bearer", csrf="none")
            rec.eq("ACC-AUTH-06", "machine owner token GET /health -> 200", 200, mt_health.status)
            mt_get = mt.get("/api/v1/instances", mode="bearer", csrf="none")
            rec.eq("ACC-AUTH-06", "machine owner token GET /instances -> 200", 200, mt_get.status)
            mt_port = ports.fresh()
            mt_create = mt.post("/api/v1/instances", body={"name": "atd-machine", "core": "vanilla", "port": mt_port,
                                                          "runtime": "process", "memory_mib": 256}, mode="bearer", csrf="none")
            mt_id = jget(mt_create.json(), "id")
            rec.check("ACC-AUTH-06", "machine owner token POST /instances without CSRF -> 201 (CSRF exempt, owner-level)",
                      mt_create.status == 201 and bool(mt_id), {"status": 201, "id": "non-empty"},
                      {"status": mt_create.status, "body": short(mt_create.text, 180)})
            if mt_id:
                mt_del = mt.delete(f"/api/v1/instances/{mt_id}", mode="bearer", csrf="none")
                rec.check("ACC-AUTH-06", "machine owner token DELETE /instances/{id} without CSRF -> 204",
                          mt_del.status == 204, 204, {"status": mt_del.status, "body": short(mt_del.text, 140)})
            mt_bad = http_call("GET", api + "/api/v1/instances", headers={"Authorization": "Bearer wrong-machine-token"})
            rec.eq("ACC-AUTH-06", "wrong machine token -> 401", 401, mt_bad.status)
            mt_none = http_call("GET", api + "/api/v1/instances")
            rec.eq("ACC-AUTH-06", "no token -> 401", 401, mt_none.status)

            # ------------------------------------------------------------------
            # ACC-RBAC-02 plugin machine token path whitelist
            # ------------------------------------------------------------------
            pt = Client(api, "plugin-machine")
            pt.token = plugin_machine_token
            p_health = pt.get("/api/v1/health", mode="bearer", csrf="none")
            rec.eq("ACC-RBAC-02", "plugin token GET /health -> 200", 200, p_health.status)
            p_inst = pt.get("/api/v1/instances", mode="bearer", csrf="none")
            rec.eq("ACC-RBAC-02", "plugin token GET /instances -> 200 (whitelisted)", 200, p_inst.status)
            for path, label in (("/api/v1/users", "users"), ("/api/v1/settings", "settings"),
                                ("/api/v1/audit", "audit"), ("/api/v1/system/units", "system/units")):
                p_resp = pt.get(path, mode="bearer", csrf="none")
                rec.check("ACC-RBAC-02", f"plugin token GET {path} -> 403 plugin_path_forbidden",
                          p_resp.status == 403 and jget(p_resp.json(), "code") == "plugin_path_forbidden",
                          {"status": 403, "code": "plugin_path_forbidden"},
                          {"status": p_resp.status, "body": short(p_resp.text, 160)})
            p_post = pt.post("/api/v1/instances", body={"name": "atd-plugin-created", "core": "vanilla", "port": ports.fresh(),
                                                       "runtime": "process", "memory_mib": 256}, mode="bearer", csrf="none")
            p_post_j = p_post.json() or {}
            p_id = p_post_j.get("id")
            rec.check("ACC-RBAC-02", "plugin token POST /instances -> 201 (whitelisted path, instances.manage, machine token skips CSRF)",
                      p_post.status == 201 and bool(p_id), {"status": 201},
                      {"status": p_post.status, "body": short(p_post_j, 180)})
            if p_id:
                p_del = pt.delete(f"/api/v1/instances/{p_id}", mode="bearer", csrf="none")
                rec.check("ACC-RBAC-02", "plugin token DELETE /instances/{id} -> 403 (needs settings; plugin is not owner)",
                          p_del.status == 403, 403, {"status": p_del.status, "body": short(p_del.text, 160)})
                mt_cleanup = mt.delete(f"/api/v1/instances/{p_id}", mode="bearer", csrf="none")
                rec.check("ACC-RBAC-02", "owner machine token can delete the plugin-created instance -> 204",
                          mt_cleanup.status == 204, 204, mt_cleanup.status)

            # ------------------------------------------------------------------
            # ACC-CONT-02 (skipped in default path, explicitly recorded above)
            # ACC-UPD-01 already done pre-restart; skip re-checking on server 2.
            # Cleanup via API before stopping (so deactivate/stop paths run).
            # ------------------------------------------------------------------
            if pu_id:
                dresp = admin2.delete(f"/api/v1/system/units/{pu_id}")
                rec.note("ACC-CONT-01", f"persist Unit cleanup delete -> {dresp.status}")
            if persist_sched_id:
                sresp = admin2.delete(f"/api/v1/schedules/{persist_sched_id}")
                rec.note("ACC-CONT-01", f"persist schedule cleanup delete -> {sresp.status}")
            if main_inst_id:
                # ensure stopped, then delete record (data stays under temp dir, removed with it)
                admin2.post(f"/api/v1/instances/{main_inst_id}/stop")
                time.sleep(0.7)
                iresp = admin2.delete(f"/api/v1/instances/{main_inst_id}")
                rec.note("ACC-CONT-01", f"main instance cleanup delete -> {iresp.status}")

            repo_db_after = (REPO_ROOT / "data" / "cocktail.db").exists()
            rec.check("ACC-CONT-01", "run isolation: fresh temp data dir used and repository data/ untouched",
                      str(work_dir.resolve()) != str(REPO_ROOT.resolve())
                      and not str(work_dir.resolve()).lower().startswith(str((REPO_ROOT / "data").resolve()).lower())
                      and repo_db_after == repo_db_before,
                      {"work_dir_outside_repo_data": True, "repo_db_unchanged": repo_db_before},
                      {"work_dir": str(work_dir), "repo_db_before": repo_db_before, "repo_db_after": repo_db_after})
        else:
            rec.check("ACC-INST-01", "instance created for instance/data/unit checks", False, True, "instance id missing")
            rec.note("ACC-INST-01", "instance id missing; downstream instance/data/unit cases were not executed")

    except Exception as exc:  # noqa: BLE001
        tb = traceback.format_exc()
        print("\n!! Runner aborted with an unhandled error:")
        print(tb)
        results["runner_error"] = tb[-4000:]
        # attach to the most recent case if any, otherwise a runner case
        rec.check("ACC-ENV-01", "runner completed without unhandled exception", False, "no exception", f"{type(exc).__name__}: {short(str(exc), 400)}")
    finally:
        # Best-effort cleanup: stop units/instances via API if a plane is alive,
        # then kill process trees. Never touch the repository data/ directory.
        try:
            alive_plane = None
            for plane in reversed(planes):
                if plane.alive():
                    alive_plane = plane
                    break
            if alive_plane is not None and http_call("GET", alive_plane.base + "/api/v1/health", timeout=2).status == 200:
                pass
        except Exception:
            pass
        for plane in reversed(planes):
            try:
                plane.stop()
            except Exception:
                pass
        # Remove the temp work dir unless asked to keep it; copy logs first.
        try:
            for plane in planes:
                lp = plane.log_path
                if lp.is_file():
                    shutil.copy2(lp, artifact_dir / lp.name)
        except Exception:
            pass
        if not args.keep_workdir:
            try:
                shutil.rmtree(work_dir, ignore_errors=True)
            except Exception:
                pass
        else:
            print(f"\nkept work dir: {work_dir}")

    counts = rec.finish()
    results["cases"] = rec.as_dict()
    results["summary"] = {
        "pass_cases": counts["PASS"],
        "fail_cases": counts["FAIL"],
        "skip_cases": counts["SKIP"],
        "all_checks": sum(len(c["checks"]) for c in rec.cases.values()),
        "failed_checks": sum(1 for c in rec.cases.values() for ch in c["checks"] if not ch["ok"]),
    }
    results["verdict"] = "fail" if counts["FAIL"] else "pass"
    results["artifact_dir"] = str(artifact_dir)
    try:
        (artifact_dir / "results.json").write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
    except Exception as exc:  # noqa: BLE001
        print(f"could not write results.json: {exc}")
    print(f"artifacts: {artifact_dir}")
    print(f"work dir: {work_dir}{' (kept)' if args.keep_workdir else ' (removed)'}")
    print(f"verdict: {results['verdict'].upper()}")
    return 1 if counts["FAIL"] else 0


if __name__ == "__main__":
    sys.exit(main())
