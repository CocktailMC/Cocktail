"""Mirror only public CocktailMC GitHub refs and verified release assets to Gitee."""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import tempfile
from urllib.parse import quote
from urllib.error import HTTPError
from urllib.request import urlopen

ORIGIN = "CocktailMC/Cocktail"
TARGET = "cocktailmc/cocktail-panel"
GITHUB = f"https://api.github.com/repos/{ORIGIN}"
GITEE = f"https://gitee.com/api/v5/repos/{TARGET}"
BRANCHES = ("main", "codex/strict-component-signing")
TAG = re.compile(r"v[0-9][a-zA-Z0-9.+-]*")
NAME = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9_.+-]*")


def git(*args, cwd, **kwargs):
    return subprocess.check_output(["git", *args], cwd=cwd, text=True, **kwargs).strip()


def sync_refs(directory, ssh=False, dry_run=False):
    # Isolate sync from the checkout, including unpushed commits and private tags.
    git("init", "--bare", "--quiet", cwd=directory)
    source = f"https://github.com/{ORIGIN}.git"
    branches = [f"refs/heads/{name}" for name in BRANCHES]
    refs = git("ls-remote", "--refs", source, *branches, "refs/tags/v*", cwd=directory)
    selected = []
    for line in refs.splitlines():
        _, ref = line.split()
        if ref in branches or (ref.startswith("refs/tags/") and TAG.fullmatch(ref[10:])):
            selected.append(ref)
    if branches[0] not in selected:
        raise RuntimeError("Public main branch not found")
    specs = [f"{ref}:{ref}" for ref in selected]
    git("fetch", "--quiet", "--no-tags", source, *specs, cwd=directory)
    env = os.environ.copy()
    if ssh:
        destination = f"git@gitee.com:{TARGET}.git"
        hosts = Path(__file__).with_name("gitee_known_hosts").resolve().as_posix()
        env["GIT_SSH_COMMAND"] = (
            f'ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile="{hosts}"'
        )
    else:
        destination = f"https://gitee.com/{TARGET}.git"
        # Pass the token to Git through askpass, never in argv or remote URLs.
        helper = Path(directory) / "askpass.sh"
        helper.write_text('#!/bin/sh\nprintf "%s\\n" "$GITEE_TOKEN"\n', encoding="ascii")
        helper.chmod(0o700)
        env.update(GIT_ASKPASS=str(helper), GIT_TERMINAL_PROMPT="0")
    flags = ["--dry-run"] if dry_run else []
    git("-c", "credential.helper=", "-c", "credential.username=" + ("git" if ssh else os.getenv("GITEE_USERNAME") or "oauth2"),
        "-c", "http.followRedirects=false", "push", *flags, destination, *specs, cwd=directory, env=env)
    return {ref: git("rev-parse", ref + "^{commit}", cwd=directory) for ref in selected}


def read_json(url):
    with urlopen(url, timeout=45) as response:
        return json.load(response)


def get_release(tag):
    try:
        return read_json(f"{GITEE}/releases/tags/{quote(tag, safe='')}")
    except HTTPError as error:
        if error.code == 404:
            return None
        raise


def post(endpoint, fields, file=None):
    # Direct HTTPS POST. Do not follow redirects with credentials.
    fields = {**fields, "access_token": os.environ["GITEE_TOKEN"]}
    if file is None:
        data = json.dumps(fields).encode()
        content_type = "application/json"
    else:
        boundary = secrets.token_hex(24)
        content_type = "multipart/form-data; boundary=" + boundary
        data = (f'--{boundary}\r\nContent-Disposition: form-data; name="access_token"\r\n\r\n'
                f'{fields["access_token"]}\r\n--{boundary}\r\n'
                f'Content-Disposition: form-data; name="file"; filename="{file.name}"\r\n'
                'Content-Type: application/octet-stream\r\n\r\n').encode()
        data += file.read_bytes() + f"\r\n--{boundary}--\r\n".encode()
    connection = http.client.HTTPSConnection("gitee.com", timeout=240)
    try:
        connection.request("POST", f"/api/v5/repos/{TARGET}/releases{endpoint}", data,
                           {"Content-Type": content_type})
        response = connection.getresponse()
        if not 200 <= response.status < 300:
            raise RuntimeError(f"Gitee release POST {endpoint}: HTTP {response.status}")
        return json.load(response)
    finally:
        connection.close()


def download_checked(url, path, asset):
    h = hashlib.sha256()
    size = 0
    with urlopen(url, timeout=180) as response, path.open("wb") as out:
        if not response.geturl().startswith("https://"):
            raise RuntimeError("Expected HTTPS asset")
        while block := response.read(1024 * 1024):
            size += len(block)
            if size > asset["size"]:
                raise RuntimeError(f"Oversized asset: {path.name}")
            h.update(block)
            out.write(block)
    if size != asset["size"] or "sha256:" + h.hexdigest() != asset.get("digest"):
        raise RuntimeError(f"Digest mismatch: {path.name}")


def sync_release(tag, commit, directory, dry_run=False):
    if not TAG.fullmatch(tag):
        raise ValueError("Invalid release tag")
    enc = quote(tag, safe="")
    release = read_json(f"{GITHUB}/releases/tags/{enc}")
    if release["draft"] or release["tag_name"] != tag:
        raise ValueError("Expected a published GitHub release")
    existing = get_release(tag)
    if not existing and not dry_run:
        existing = post("", {"tag_name": tag, "target_commitish": commit,
                             "name": release["name"] or tag, "body": release["body"] or tag,
                             "prerelease": release["prerelease"]})
    if existing and existing["tag_name"] != tag:
        raise ValueError("Unexpected Gitee tag")
    names = {item["name"] for item in ((existing or {}).get("assets") or [])}
    for asset in release["assets"]:
        name = asset["name"]
        if not NAME.fullmatch(name) or not re.fullmatch("sha256:[0-9a-f]{64}", asset.get("digest") or ""):
            raise ValueError(f"Unsafe or unverified asset: {name}")
        path = directory / name
        suffix = f"/releases/download/{enc}/{quote(name, safe='')}"
        if name not in names:
            print("Check GitHub:", name, flush=True)
            download_checked(f"https://github.com/{ORIGIN}{suffix}", path, asset)
            if not dry_run:
                post(f"/{int(existing['id'])}/attach_files", {}, file=path)
        if not dry_run or name in names:
            print("Verify Gitee:", name, flush=True)
            download_checked(f"https://gitee.com/{TARGET}{suffix}", path, asset)
        path.unlink()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ssh", action="store_true", help="Use local SSH for code sync")
    parser.add_argument("--release", action="append", default=[], help="Published GitHub tag to mirror")
    parser.add_argument("--bootstrap", action="store_true", help="Fill missing Linux installer releases")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    if not os.getenv("GITEE_TOKEN") and (not args.ssh or ((args.release or args.bootstrap) and not args.dry_run)):
        parser.error("Set GITEE_TOKEN for cloud pushes or release uploads")
    with tempfile.TemporaryDirectory() as repo, tempfile.TemporaryDirectory() as assets:
        commits = sync_refs(repo, args.ssh, args.dry_run)
        print(f"Checked {len(commits)} public refs", flush=True)
        if args.bootstrap:
            for tag in ("v26Q4.09.BT-D.02", "v26Q4.10.DT.01-arm64"):
                existing = get_release(tag) or {}
                names = {asset["name"] for asset in existing.get("assets") or []}
                source = read_json(f"{GITHUB}/releases/tags/{tag}")
                if any(asset["name"] not in names for asset in source["assets"]):
                    args.release.append(tag)
        for tag in dict.fromkeys(args.release):
            sync_release(tag, commits["refs/tags/" + tag], Path(assets), args.dry_run)


if __name__ == "__main__":
    main()
