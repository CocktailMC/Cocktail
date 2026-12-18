#!/usr/bin/env python3
"""Install Cocktail Manager from a GitHub release or a native source build."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path, PurePosixPath


REPOSITORY = "CocktailMC/Cocktail"
REQUIRED_BINARIES = ("cocktail-control", "cocktail-init", "cocktail-runtime")
OPTIONAL_BINARIES = ("cocktail-agent",)
INSTALL_MARKER = ".cocktail-install.json"
ARCHITECTURES = {
    "amd64": "x86_64", "x86_64": "x86_64", "x64": "x86_64",
    "arm64": "aarch64", "aarch64": "aarch64",
}


class InstallError(RuntimeError):
    pass


class ReleaseUnavailable(InstallError):
    """A release or matching prebuilt asset does not exist."""


def host_platform() -> tuple[str, str]:
    system = platform.system().lower()
    arch = ARCHITECTURES.get(platform.machine().lower())
    if system not in {"windows", "linux", "darwin"} or arch is None:
        raise InstallError(f"Unsupported platform: {platform.system()} {platform.machine()}")
    return system, arch


def default_install_dir(system: str) -> Path:
    if system == "windows":
        return Path(os.environ.get("LOCALAPPDATA", Path.home() / "AppData" / "Local")) / "Cocktail"
    return Path.home() / ".local" / "opt" / "cocktail"


def tool(name: str) -> str:
    executable = shutil.which(f"{name}.cmd") if os.name == "nt" and name == "npm" else None
    executable = executable or shutil.which(name)
    if executable is None:
        raise InstallError(f"Missing build/install dependency: {name}. See README for prerequisites.")
    return executable


def run(command: list[str], *, cwd: Path | None = None, env: dict[str, str] | None = None) -> None:
    print("+", subprocess.list2cmdline(command), flush=True)
    subprocess.run(command, cwd=cwd, env=env, check=True)


def request(url: str):
    if urllib.parse.urlparse(url).scheme != "https":
        raise InstallError(f"Refusing non-HTTPS download: {url}")
    response = urllib.request.urlopen(
        urllib.request.Request(url, headers={"User-Agent": "Cocktail-Installer/1", "Accept": "*/*"}),
        timeout=60,
    )
    if urllib.parse.urlparse(response.geturl()).scheme != "https":
        response.close()
        raise InstallError(f"Refusing non-HTTPS redirect: {url}")
    return response


def get_release(repo: str, version: str | None) -> dict:
    base = f"https://api.github.com/repos/{repo}/releases"
    url = f"{base}/tags/{urllib.parse.quote(version, safe='')}" if version else f"{base}?per_page=100"
    try:
        with request(url) as response:
            result = json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            raise ReleaseUnavailable(f"Release unavailable for {version or 'latest'} in {repo}") from error
        raise
    if version:
        if result.get("draft"):
            raise ReleaseUnavailable(f"Release {version} is still a draft")
        return result
    # The project also publishes DT/AT-D prereleases. GitHub /releases/latest excludes them.
    published = [release for release in result if not release.get("draft") and release.get("published_at")]
    if not published:
        raise ReleaseUnavailable(f"No published release found in {repo}")
    return max(published, key=lambda release: release["published_at"])


def release_asset(release: dict, system: str, arch: str, extension: str) -> dict:
    systems = {"windows": ("windows", "win"), "linux": ("linux",), "darwin": ("macos", "darwin", "osx")}[system]
    arches = ("x86_64", "amd64", "x64") if arch == "x86_64" else ("aarch64", "arm64")
    suffixes = tuple(
        f"{separator}{os_name}{separator}{cpu}.{extension}"
        for separator in (".", "-", "_") for os_name in systems for cpu in arches
    )
    matches = [asset for asset in release["assets"]
               if asset["name"].lower().startswith("cocktail")
               and asset["name"].lower().endswith(suffixes)]
    if len(matches) != 1:
        reason = "no" if not matches else "multiple"
        raise ReleaseUnavailable(f"{release['tag_name']} has {reason} {system}/{arch} .{extension} asset(s)")
    return matches[0]


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify_sha256(path: Path, expected: str) -> None:
    if not re.fullmatch(r"[0-9a-fA-F]{64}", expected):
        raise InstallError("Invalid SHA-256 checksum")
    if sha256_file(path) != expected.lower():
        raise InstallError(f"SHA-256 verification failed: {path.name}")


def download_asset(asset: dict, destination: Path) -> None:
    with request(asset["browser_download_url"]) as response, destination.open("xb") as output:
        shutil.copyfileobj(response, output)
    if "size" in asset and destination.stat().st_size != asset["size"]:
        raise InstallError(f"Incomplete download: {asset['name']}")


def download_release(release: dict, asset: dict, directory: Path) -> Path:
    name = asset["name"]
    if Path(name).name != name or any(char in name for char in "/\\:"):
        raise InstallError("Invalid release asset name")
    checksum_asset = next((item for item in release["assets"] if item["name"] == "SHA256SUMS"), None)
    if checksum_asset:
        sums = directory / "SHA256SUMS"
        download_asset(checksum_asset, sums)
        matching = []
        for line in sums.read_text(encoding="utf-8").splitlines():
            match = re.fullmatch(r"([0-9a-fA-F]{64})[ \t]+\*?(.+)", line)
            if match and match.group(2) == name:
                matching.append(match.group(1))
        if len(matching) != 1:
            raise InstallError(f"SHA256SUMS must contain exactly one checksum for {name}")
        expected = matching[0]
    else:
        # Recent GitHub release assets also expose a server-generated SHA-256 digest.
        digest = asset.get("digest") or ""
        if not digest.startswith("sha256:"):
            raise InstallError(f"No published SHA-256 checksum for {name}")
        expected = digest.removeprefix("sha256:")
    target = directory / name
    print(f"Downloading {release['tag_name']}: {name}", flush=True)
    download_asset(asset, target)
    verify_sha256(target, expected)
    return target


def archive_path(root: Path, name: str) -> Path:
    path = PurePosixPath(name)
    reserved_name = re.compile(r"(?i)^(?:con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)")
    if (path.is_absolute() or ".." in path.parts or any(char in name for char in "\\:\0")
            or any(reserved_name.match(part) or part.endswith((" ", ".")) for part in path.parts)
            or re.search(r'[<>"|?*\x00-\x1f]', name)):
        raise InstallError(f"Unsafe archive path: {name!r}")
    target = root.joinpath(*path.parts)
    if not target.resolve().is_relative_to(root.resolve()):
        raise InstallError(f"Unsafe archive path: {name!r}")
    return target


def extract_archive(archive: Path, destination: Path) -> None:
    destination.mkdir()
    if archive.name.lower().endswith(".zip"):
        with zipfile.ZipFile(archive) as bundle:
            for member in bundle.infolist():
                target = archive_path(destination, member.filename)
                kind = stat.S_IFMT(member.external_attr >> 16)
                if kind not in (0, stat.S_IFREG, stat.S_IFDIR):
                    raise InstallError(f"Unsupported archive member: {member.filename}")
                if member.is_dir():
                    target.mkdir(parents=True, exist_ok=True)
                else:
                    target.parent.mkdir(parents=True, exist_ok=True)
                    with bundle.open(member) as source, target.open("xb") as output:
                        shutil.copyfileobj(source, output)
    elif archive.name.lower().endswith(".tar.gz"):
        with tarfile.open(archive, "r:gz") as bundle:
            for member in bundle:
                target = archive_path(destination, member.name)
                if member.isdir():
                    target.mkdir(parents=True, exist_ok=True)
                elif member.isreg():
                    target.parent.mkdir(parents=True, exist_ok=True)
                    with bundle.extractfile(member) as source, target.open("xb") as output:
                        shutil.copyfileobj(source, output)
                else:
                    raise InstallError(f"Unsupported archive member: {member.name}")
    else:
        raise InstallError(f"Unsupported portable archive: {archive.name}")


def stage_application(binary_dir: Path, web_dir: Path, stage: Path, system: str) -> None:
    suffix = ".exe" if system == "windows" else ""
    for name in REQUIRED_BINARIES + OPTIONAL_BINARIES:
        source = binary_dir / (name + suffix)
        if not source.is_file():
            if name in REQUIRED_BINARIES:
                raise InstallError(f"Required binary is missing: {source}")
            continue
        installed = stage / source.name
        shutil.copy2(source, installed)
        if system != "windows":
            installed.chmod(0o755)
    if not (web_dir / "index.html").is_file():
        raise InstallError(f"Admin web build is missing: {web_dir / 'index.html'}")
    shutil.copytree(web_dir, stage / "web")


def stage_archive(archive: Path, temporary: Path, stage: Path, system: str) -> None:
    extracted = temporary / "extracted"
    extract_archive(archive, extracted)
    # Current Windows ZIP is flat; the Linux tarball is rooted at usr/.
    if system == "windows":
        stage_application(extracted, extracted / "web", stage, system)
    elif (extracted / "usr" / "bin").is_dir():
        stage_application(extracted / "usr" / "bin", extracted / "usr" / "share" / "cocktail" / "web", stage, system)
    else:
        stage_application(extracted, extracted / "web", stage, system)


def checkout_source(args: argparse.Namespace, temporary: Path, release_tag: str | None) -> Path:
    script_root = Path(__file__).resolve().parents[1]
    if args.source_dir:
        root = args.source_dir.resolve()
    elif not (args.version or release_tag) and (script_root / "Cargo.toml").is_file() and (script_root / "admin" / "package.json").is_file():
        root = script_root
    else:
        root = temporary / "source"
        ref = args.version or release_tag or "main"
        run([tool("git"), "clone", "--depth", "1", "--branch", ref, "--", f"https://github.com/{args.repo}.git", str(root)])
    if not (root / "Cargo.toml").is_file() or not (root / "admin" / "package-lock.json").is_file():
        raise InstallError(f"Not a Cocktail source checkout: {root}")
    return root


def build_source(root: Path, stage: Path, system: str) -> None:
    cargo, rustc, npm = tool("cargo"), tool("rustc"), tool("npm")
    tool("node")
    rust_info = subprocess.check_output([rustc, "-vV"], cwd=root, text=True)
    rust_host = next(line.split(": ", 1)[1] for line in rust_info.splitlines() if line.startswith("host: "))
    metadata = json.loads(subprocess.check_output([cargo, "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=root, text=True))
    build_dir = Path(metadata["target_directory"]) / rust_host / "release"
    run([cargo, "build", "--locked", "--release", "--target", rust_host, "-p", "cocktail-control", "-p", "cocktail-init", "--bins"], cwd=root)
    run([npm, "ci"], cwd=root / "admin")
    run([npm, "run", "build"], cwd=root / "admin")
    stage_application(build_dir, root / "admin" / "dist", stage, system)


def write_launcher(stage: Path, system: str) -> None:
    if system == "windows":
        (stage / "Start-Cocktail.cmd").write_text(
            '@echo off\nsetlocal EnableExtensions\nset "ROOT=%~dp0"\ncd /d "%ROOT%.." || exit /b 1\n'
            'set "COCKTAIL_WEB_ROOT=%ROOT%web"\n"%ROOT%cocktail-control.exe" %*\nexit /b %errorlevel%\n',
            encoding="utf-8", newline="\r\n",
        )
    else:
        launcher = stage / "start-cocktail.sh"
        launcher.write_text(
            '#!/bin/sh\nset -eu\nAPP=$(CDPATH= cd "$(dirname "$0")" && pwd)\n'
            'cd "$APP/.."\nexport COCKTAIL_WEB_ROOT="$APP/web"\nexec "$APP/cocktail-control" "$@"\n',
            encoding="utf-8", newline="\n",
        )
        launcher.chmod(0o755)


def managed_directory(path: Path) -> bool:
    marker = path / INSTALL_MARKER
    return path.is_dir() and path.resolve() == path and marker.is_file() and not marker.is_symlink()


def remove_previous(path: Path) -> None:
    # Keep the ownership marker if Windows blocks deletion of any old binary.
    marker = path / INSTALL_MARKER
    marker_contents = marker.read_bytes()
    for child in path.iterdir():
        if child == marker:
            continue
        if child.is_dir() and not child.is_symlink():
            shutil.rmtree(child)
        else:
            child.unlink()
    marker.unlink()
    try:
        path.rmdir()
    except OSError:
        marker.write_bytes(marker_contents)
        raise


def install_portable(stage: Path, prefix: Path) -> Path:
    prefix = prefix.resolve()
    app = prefix / "app"
    previous = prefix / ".app-previous"
    configured_data = os.environ.get("COCKTAIL_DATA_DIR", "").strip()
    data = (prefix / configured_data).resolve() if configured_data else prefix / "data"
    if any(data.is_relative_to(path) or (path / "data").exists() for path in (app, previous)):
        raise InstallError(f"Data is inside the managed application folder {app}; move it outside app/ before installing.")
    prefix.mkdir(parents=True, exist_ok=True)
    lock = prefix / ".cocktail-install.lock"
    try:
        lock.mkdir()
    except FileExistsError as error:
        raise InstallError(f"Installation is already locked: {lock}. Remove only if no installer is running.") from error
    try:
        for path in (app, previous):
            if (path.exists() or path.is_symlink()) and not managed_directory(path):
                raise InstallError(f"Refusing to replace an unmanaged directory: {path}")
        if previous.exists() and not app.exists():
            previous.rename(app)  # recover an interrupted replacement
        with tempfile.TemporaryDirectory(prefix=".cocktail-stage-", dir=prefix) as directory:
            staged_app = Path(directory) / "app"
            shutil.copytree(stage, staged_app)
            if previous.exists():
                remove_previous(previous)
            if app.exists():
                app.rename(previous)
            try:
                staged_app.rename(app)
            except OSError:
                if previous.exists():
                    previous.rename(app)
                raise
        if previous.exists():
            # A running Windows process may keep old files locked. The next install can clean them.
            try:
                remove_previous(previous)
            except OSError as error:
                print(f"Previous application files retained: {error}", file=sys.stderr)
        return app
    finally:
        lock.rmdir()


def package_manager() -> tuple[str, list[str]]:
    for name, extension, options in (
        ("apt-get", "deb", ["install", "-y"]), ("dnf", "rpm", ["install", "-y"]),
        ("yum", "rpm", ["install", "-y"]), ("zypper", "rpm", ["--non-interactive", "install"]),
    ):
        if executable := shutil.which(name):
            return extension, [executable, *options]
    raise InstallError("No supported Linux package manager found; use portable installation.")


def privileged(command: list[str]) -> list[str]:
    return command if os.geteuid() == 0 else [tool("sudo"), *command]


def build_system_package(root: Path, extension: str) -> Path:
    for dependency in ("cargo", "rustc", "node", "npm"):
        tool(dependency)
    # The existing packager stages binaries from target/release.
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(root / "target")
    env.pop("CARGO_BUILD_TARGET", None)
    run([sys.executable, str(root / "scripts" / "package_linux.py"), "--format", extension], cwd=root, env=env)
    packages = list((root / "dist").glob(f"cocktail*.{extension}"))
    if len(packages) != 1:
        raise InstallError(f"Expected exactly one built .{extension} package in {root / 'dist'}")
    return packages[0].resolve()


def start_portable(app: Path, system: str) -> None:
    env = os.environ.copy()
    env["COCKTAIL_WEB_ROOT"] = str(app / "web")
    binary = app / ("cocktail-control.exe" if system == "windows" else "cocktail-control")
    run([str(binary)], cwd=app.parent, env=env)


def install(args: argparse.Namespace) -> None:
    system, arch = host_platform()
    if args.system and system != "linux":
        raise InstallError("--system is available only on Linux; use the portable install on this platform.")
    extension, manager = package_manager() if args.system else ("zip" if system == "windows" else "tar.gz", [])
    print(f"Platform: {system}/{arch} | Mode: {args.mode} | Package: .{extension}", flush=True)
    with tempfile.TemporaryDirectory(prefix="cocktail-install-") as directory:
        temporary = Path(directory)
        archive = args.archive.resolve() if args.archive else None
        release_tag = None
        if archive:
            if not archive.is_file() or not archive.name.lower().endswith(f".{extension}"):
                raise InstallError(f"Expected a local .{extension} archive: {archive}")
            if args.sha256:
                verify_sha256(archive, args.sha256)
        elif args.mode != "source":
            try:
                release = get_release(args.repo, args.version)
                release_tag = release["tag_name"]
                asset = release_asset(release, system, arch, extension)
            except ReleaseUnavailable as error:
                if args.mode == "download":
                    raise
                print(f"{error}; building from source instead.", flush=True)
            else:
                archive = download_release(release, asset, temporary)
        if args.system:
            if not archive:
                archive = build_system_package(checkout_source(args, temporary, release_tag), extension)
            run(privileged([*manager, str(archive)]))
            if args.start:
                systemctl = tool("systemctl")
                run(privileged([systemctl, "enable", "--now", "cocktail-runtime.service", "cocktail-control.service"]))
            print("Installed system package. Default UI: http://127.0.0.1:11011")
            if not args.start:
                print("Start: sudo systemctl start cocktail-control")
            return

        stage = temporary / "app"
        stage.mkdir()
        if archive:
            stage_archive(archive, temporary, stage, system)
        else:
            build_source(checkout_source(args, temporary, release_tag), stage, system)
        write_launcher(stage, system)
        (stage / INSTALL_MARKER).write_text(json.dumps({
            "platform": system, "arch": arch, "version": release_tag or args.version,
            "origin": archive.name if archive else "source",
        }, indent=2) + "\n", encoding="utf-8")
        prefix = (args.install_dir or default_install_dir(system)).expanduser().resolve()
        app = install_portable(stage, prefix)
    launcher = app / ("Start-Cocktail.cmd" if system == "windows" else "start-cocktail.sh")
    print(f"Installed: {app}\nData: {prefix / 'data'} (or COCKTAIL_DATA_DIR)\nStart: {launcher}\nDefault UI: http://127.0.0.1:11011", flush=True)
    if args.start:
        start_portable(app, system)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("auto", "download", "source"), default="auto", help="auto: download if available, otherwise build native source")
    parser.add_argument("--version", help="release version/tag, e.g. v26Q4.08.AT-D.01; default: latest published release")
    parser.add_argument("--repo", default=REPOSITORY, help="GitHub OWNER/REPO (default: %(default)s)")
    parser.add_argument("--source-dir", type=Path, help="existing source checkout for source builds")
    parser.add_argument("--archive", type=Path, help="install a local release archive/package without downloading")
    parser.add_argument("--sha256", help="verify the SHA-256 of --archive")
    parser.add_argument("--install-dir", type=Path, help="portable installation root (app/ and data/)")
    parser.add_argument("--system", action="store_true", help="Linux: install native deb/rpm package with systemd services")
    parser.add_argument("--start", action="store_true", help="start after installation (portable: foreground; system: services)")
    args = parser.parse_args()
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", args.repo):
        parser.error("--repo must be GitHub OWNER/REPO")
    if args.version and not args.version.startswith("v"):
        args.version = "v" + args.version
    if args.version and not re.fullmatch(r"v[A-Za-z0-9][A-Za-z0-9._+-]*", args.version):
        parser.error("--version must be a release tag")
    if args.archive and args.mode == "source":
        parser.error("--archive cannot be used with --mode source")
    if args.sha256 and not args.archive:
        parser.error("--sha256 requires --archive")
    if args.system and args.install_dir:
        parser.error("--install-dir is for portable installations only")
    if args.source_dir and (args.mode == "download" or args.archive):
        parser.error("--source-dir requires a source build")
    if args.source_dir and args.version:
        parser.error("--version selects a release checkout; omit it when using --source-dir")
    if args.source_dir:
        args.mode = "source"
    return args


if __name__ == "__main__":
    try:
        if sys.version_info < (3, 11):
            raise InstallError("Python 3.11 or newer is required")
        install(parse_args())
    except KeyboardInterrupt:
        raise SystemExit(130)
    except (InstallError, OSError, ValueError, subprocess.CalledProcessError, tarfile.TarError, zipfile.BadZipFile, urllib.error.URLError) as error:
        print(f"Install failed: {error}", file=sys.stderr)
        raise SystemExit(1)
