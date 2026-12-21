#!/usr/bin/env python3
"""Install Cocktail Manager from a GitHub release or a native source build."""

from __future__ import annotations

import argparse
import hashlib
import http.client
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
REQUIRED_BINARIES = ("cocktail-control", "cocktail-init", "cocktail-runtime", "cocktail-agent")

INSTALL_MARKER = ".cocktail-install.json"
ARCHITECTURES = {
    "amd64": "x86_64", "x86_64": "x86_64", "x64": "x86_64",
    "arm64": "aarch64", "aarch64": "aarch64",
}


class InstallError(RuntimeError):
    pass


class ReleaseUnavailable(InstallError):
    """A release or matching prebuilt asset does not exist."""


class DownloadWriteError(InstallError):
    """A local write failed, so switching download sources cannot help."""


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
    if response.status != 200:
        response.close()
        raise InstallError(f"Unexpected HTTP status: {response.status}")
    return response


def parse_release_tag(value: str) -> str:
    tag = value if value.startswith(("v", "V")) else "v" + value
    if not re.fullmatch(r"[vV][A-Za-z0-9][A-Za-z0-9._+-]*", tag):
        raise ValueError("Invalid release tag")
    return tag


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
        if not isinstance(result, dict) or result.get("tag_name") != version:
            raise InstallError(f"Release response does not match requested tag {version}")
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


def asset_urls(url: str, *, proxy: bool = True) -> list[str]:
    prefix = f"https://github.com/{REPOSITORY}/releases/download/"
    if (proxy and os.environ.get("COCKTAIL_GH_PROXY") != "0"
            and url.startswith(prefix) and "?" not in url and "#" not in url):
        return ["https://v4.gh-proxy.org/" + url, "https://gh-proxy.com/" + url, url]
    return [url]


def download_asset(asset: dict, destination: Path) -> None:
    urls = asset_urls(asset["browser_download_url"], proxy=asset.get("allow_proxy", True))
    with destination.open("xb") as output:
        for url in urls:
            size = 0
            try:
                with request(url) as response:
                    while chunk := response.read(1024 * 1024):
                        try:
                            written = output.write(chunk)
                        except OSError as error:
                            raise DownloadWriteError(f"Cannot write {destination}: {error}") from error
                        if written != len(chunk):
                            raise DownloadWriteError(f"Cannot write {destination}: short write")
                        size += written
                if "size" in asset and size != asset["size"]:
                    raise InstallError(f"Incomplete download: {asset['name']}")
                return
            except DownloadWriteError:
                raise
            except (OSError, http.client.HTTPException, InstallError) as error:
                if url == urls[-1]:
                    raise InstallError(f"Download failed: {error}") from error
                print("Download interrupted, trying the next source.", file=sys.stderr)
                output.seek(0)
                output.truncate()


def download_release(release: dict, asset: dict, directory: Path) -> Path:
    name = asset["name"]
    if Path(name).name != name or any(char in name for char in "/\\:"):
        raise InstallError("Invalid release asset name")
    checksum_asset = next((item for item in release["assets"] if item["name"] == "SHA256SUMS"), None)
    digest = asset.get("digest") or ""
    if checksum_asset:
        sums = directory / "SHA256SUMS"
        # Without an independent digest from the GitHub API, fetch the checksum directly.
        verified_digest = re.fullmatch(r"sha256:[0-9a-fA-F]{64}", digest) is not None
        download_asset({**checksum_asset, "allow_proxy": verified_digest}, sums)
        matching = []
        for line in sums.read_text(encoding="utf-8").splitlines():
            match = re.fullmatch(r"([0-9a-fA-F]{64})[ \t]+\*?(.+)", line)
            if match and match.group(2) == name:
                matching.append(match.group(1))
        if len(matching) != 1:
            raise InstallError(f"SHA256SUMS must contain exactly one checksum for {name}")
        expected = matching[0]
        if digest and digest.lower() != "sha256:" + expected.lower():
            raise InstallError("GitHub digest and SHA256SUMS disagree")
    else:
        # Recent GitHub release assets also expose a server-generated SHA-256 digest.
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


MAX_ARCHIVE_ENTRIES = 100_000
MAX_EXTRACTED_BYTES = 4 * 1024**3


def extract_archive(archive: Path, destination: Path) -> None:
    remaining = MAX_EXTRACTED_BYTES

    def reserve(index: int, size: int) -> None:
        nonlocal remaining
        if index >= MAX_ARCHIVE_ENTRIES or not 0 <= size <= remaining:
            raise InstallError("Archive exceeds installation limits")
        remaining -= size

    destination.mkdir()
    if archive.name.lower().endswith(".zip"):
        with zipfile.ZipFile(archive) as bundle:
            for index, member in enumerate(bundle.infolist()):
                reserve(index, member.file_size)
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
            for index, member in enumerate(bundle):
                reserve(index, member.size)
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
    for name in REQUIRED_BINARIES:
        source = binary_dir / (name + suffix)
        if not source.is_file():
            raise InstallError(f"Required binary is missing: {source}")
        installed = stage / source.name
        shutil.copy2(source, installed)
        if system != "windows":
            installed.chmod(0o755)
    if not (web_dir / "index.html").is_file():
        raise InstallError(f"Admin web build is missing: {web_dir / 'index.html'}")
    shutil.copytree(web_dir, stage / "web")
    if (binary_dir / "plugins").is_dir():
        shutil.copytree(binary_dir / "plugins", stage / "plugins")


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
    binary_dir = extracted / "usr/bin" if system != "windows" and (extracted / "usr/bin").is_dir() else extracted
    for name in ("cocktail.manifest.json", "cocktail.manifest.sig"):
        shutil.copy2(binary_dir / name, stage / name)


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


def add_tool_dir(directory: Path) -> None:
    if directory.is_dir():
        os.environ["PATH"] = str(directory) + os.pathsep + os.environ.get("PATH", "")


def tool_version(name: str) -> tuple[int, ...]:
    try:
        output = subprocess.check_output([tool(name), "--version"], text=True,
                                         stderr=subprocess.DEVNULL, timeout=30)
    except (InstallError, OSError, subprocess.SubprocessError):
        return ()
    match = re.search(r"(\d+)\.(\d+)\.(\d+)", output)
    return tuple(map(int, match.groups())) if match else ()


def rust_ready() -> bool:
    return tool_version("rustc") >= (1, 85) and tool_version("cargo") >= (1, 85)


def node_ready() -> bool:
    version = tool_version("node")
    return (version >= (22, 12) or (20, 19) <= version < (21,)) and bool(tool_version("npm"))


def ensure_rust(system: str, arch: str, temporary: Path) -> None:
    if rust_ready():
        return
    cargo_bin = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo") / "bin"
    add_tool_dir(cargo_bin)
    if rust_ready():
        return
    if rustup := shutil.which("rustup"):
        run([rustup, "toolchain", "install", "stable", "--profile", "minimal"])
        os.environ["RUSTUP_TOOLCHAIN"] = "stable"
    else:
        if system == "windows":
            url = f"https://static.rust-lang.org/rustup/dist/{arch}-pc-windows-msvc/rustup-init.exe"
            installer = temporary / "rustup-init.exe"
            download_asset({"browser_download_url": url}, installer)
            with request(url + ".sha256") as response:
                checksum = response.read(1024).decode("ascii").split()
            verify_sha256(installer, checksum[0] if checksum else "")
            command = [str(installer)]
        else:
            installer = temporary / "rustup-init.sh"
            run([tool("curl"), "--proto", "=https", "--tlsv1.2", "-sSf",
                 "https://sh.rustup.rs", "-o", str(installer)])
            command = [tool("sh"), str(installer)]
        run([*command, "-y", "--profile", "minimal", "--default-toolchain", "stable"])
        add_tool_dir(cargo_bin)
    if not rust_ready():
        raise InstallError("Rust installation incomplete. Check rustc --version and cargo --version (1.85+).")


def ensure_node(system: str, arch: str, temporary: Path) -> None:
    if node_ready():
        return
    if system == "windows":
        node_dir = Path(os.environ.get("ProgramW6432") or os.environ.get("ProgramFiles", r"C:\Program Files")) / "nodejs"
        add_tool_dir(node_dir)
        if node_ready():
            return
        run([tool("winget"), "install", "--id", "OpenJS.NodeJS.LTS", "--exact",
             "--source", "winget", "--silent", "--accept-package-agreements", "--accept-source-agreements"])
        add_tool_dir(node_dir)
    else:
        # Use the official Node distribution for this build only, without changing system packages.
        base = "https://nodejs.org/dist/latest-v22.x"
        cpu = {"x86_64": "x64", "aarch64": "arm64"}[arch]
        with request(f"{base}/SHASUMS256.txt") as response:
            sums = response.read(1024 * 1024).decode("ascii")
        match = re.search(rf"^([0-9a-f]{{64}}) +((?:node-v22\.\d+\.\d+)-{system}-{cpu})\.tar\.gz$", sums, re.M)
        if not match:
            raise InstallError(f"No official Node.js 22 archive for {system}/{arch}")
        digest, folder = match.groups()
        archive = temporary / f"{folder}.tar.gz"
        version = folder.split("-")[1]
        run([tool("curl"), "--proto", "=https", "--tlsv1.2", "-fsS", "--retry", "2",
             "-o", str(archive), f"https://nodejs.org/dist/{version}/{archive.name}"])
        verify_sha256(archive, digest)
        if not hasattr(tarfile, "data_filter"):
            raise InstallError("Update Python to 3.11.4+ for safe Node.js extraction.")
        with tarfile.open(archive, "r:gz") as bundle:
            bundle.extractall(temporary / "node", filter="data")
        add_tool_dir(temporary / "node" / folder / "bin")
    if not node_ready():
        raise InstallError("Node.js installation incomplete. Check node --version and npm --version (Node.js 22.12+ recommended).")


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
        # Both installers use the same ownership marker. Never discard the Go
        # host, even if an interrupted swap left it only in the previous tree.
        hosts = (path / name for path in (app, previous) for name in ("cocktail-host", "cocktail-host.exe"))
        if os.path.lexists(prefix / ".cocktail-service") or any(os.path.lexists(host) for host in hosts):
            raise InstallError(f"Use the Go installer to upgrade this installation: {prefix}")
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


def build_system_package(root: Path, extension: str, signing: dict[str, str]) -> Path:
    for dependency in ("cargo", "rustc", "node", "npm"):
        tool(dependency)
    # The existing packager stages binaries from target/release.
    env = {**os.environ, **signing}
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
    # Never forward signing credentials to package managers, builds or services.
    signing = {k: os.environ.pop(k) for k in ("COCKTAIL_SIGNING_KEY_FILE", "COCKTAIL_SIGNING_KEY_PEM") if k in os.environ}
    signer = Path(__file__).resolve().with_name("sign-components.mjs")
    def stage_title(message: str) -> None:
        if getattr(args, "tui", False):
            print(f"\n  ▸ {message}", flush=True)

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
            stage_title("检查本地安装包")
            if not archive.is_file() or not archive.name.lower().endswith(f".{extension}"):
                raise InstallError(f"Expected a local .{extension} archive: {archive}")
            if args.sha256:
                verify_sha256(archive, args.sha256)
        elif args.mode != "source":
            stage_title("查询 GitHub 发布版本")
            try:
                release = get_release(args.repo, args.version)
                release_tag = release["tag_name"]
                asset = release_asset(release, system, arch, extension)
            except ReleaseUnavailable as error:
                if args.mode == "download":
                    raise
                raise InstallError(f"{error}. A signed release is required.") from error
            else:
                stage_title("下载并校验安装包")
                archive = download_release(release, asset, temporary)
        if not archive:
            if not args.source_dir or not signing or not os.environ.get("COCKTAIL_SIGNING_PUBLIC_KEY"):
                raise InstallError("Source installs require an explicit trusted --source-dir and signing keys. See docs/signing.md")
            stage_title("准备源码和编译工具")
            root = checkout_source(args, temporary, release_tag)
            ensure_rust(system, arch, temporary)
            ensure_node(system, arch, temporary)
        if args.system:
            if not archive:
                stage_title("编译系统包")
                archive = build_system_package(root, extension, signing)
            stage_title("安装系统包")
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
            stage_title("解压并检查程序文件")
            stage_archive(archive, temporary, stage, system)
        else:
            stage_title("编译 Rust 服务与管理端")
            build_source(root, stage, system)
            run([tool("node"), str(signer), "bundle", str(stage)], env={**os.environ, **signing})
        run([tool("node"), str(signer), "verify", str(stage)])
        stage_title("写入启动脚本并部署程序")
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


def installation_menu(args: argparse.Namespace) -> None:
    system, arch = host_platform()
    modes = {"auto": "自动选择", "download": "下载发布包", "source": "源码编译", "archive": "本地安装包"}
    mode = "archive" if args.archive else args.mode
    color = sys.stdout.isatty() and "NO_COLOR" not in os.environ and os.getenv("TERM") != "dumb"
    if system == "windows" and not os.getenv("WT_SESSION"):
        color = False

    def heading(text: str) -> None:
        print(f"\033[1;36m{text}\033[0m" if color else text)

    def ask(prompt: str) -> str:
        answer = input(prompt).strip()
        if answer.lower() == "q":
            print("已取消安装。")
            raise SystemExit(0)
        return answer

    def path_input(label: str) -> Path | None:
        value = ask(label).strip('"')
        return Path(value).expanduser() if value else None

    message = ""
    while True:
        if color:
            print("\033[2J\033[H", end="")
        heading(f"\n  Cocktail Manager    /    安装向导    /    {system} · {arch}")
        print("  " + "─" * 52)
        print(f"  1   安装方式    {modes[mode]}")
        if mode == "archive":
            print(f"  2   安装包      {args.archive or '请选择文件'}")
            print(f"      SHA-256     {args.sha256 or '未指定'}")
        elif mode == "source":
            print(f"  2   源码目录    {args.source_dir or '请选择可信的本地源码目录'}")
        else:
            print(f"  2   发布版本    {args.version or '最新发布（含预发布）'}")
        if system == "linux":
            print(f"  3   部署类型    {'系统包 · systemd' if args.system else '便携版'}")
        if not args.system:
            prefix = (args.install_dir or default_install_dir(system)).expanduser().resolve()
            print(f"  {'4' if system == 'linux' else '3'}   安装目录    {prefix}")
            if (prefix / 'app').exists():
                print("      检测到已有 app 目录，升级前请先停止服务并备份数据。")
        start_key = "5" if system == "linux" and not args.system else "4"
        print(f"  {start_key}   安装后启动  {'是' if args.start else '否'}")
        print("  " + "─" * 52)
        if mode == "source":
            print("  编译需要签名密钥，详见 docs/signing.md。")
        elif mode == "auto":
            print("  仅下载签名发布包，缺包时停止安装。")
        if args.system:
            print("  系统包安装可能需要 sudo 权限。")
        heading("  [Enter] 确认配置    [数字] 修改    [Q] 退出")
        if message:
            print(f"  ! {message}")
            message = ""
        choice = ask("  选择 > ")
        if choice == "1":
            for index, label in enumerate(modes.values(), 1):
                print(f"  {index}   {label}")
            selected = ask("  安装方式 [1-4]，回车返回 > ")
            if selected in ("1", "2", "3", "4"):
                mode = list(modes)[int(selected) - 1]
                args.mode = "auto" if mode == "archive" else mode
                args.archive = args.sha256 = args.version = args.source_dir = None
        elif choice == "2":
            if mode == "archive":
                archive = path_input("  ZIP / TAR.GZ / 系统包路径 > ")
                if not archive or not archive.is_file():
                    message = "找不到安装包。"
                    continue
                digest = ask("  SHA-256（留空跳过）> ")
                if digest and not re.fullmatch(r"[0-9a-fA-F]{64}", digest):
                    message = "校验值应为 64 位十六进制。"
                    continue
                args.archive, args.sha256 = archive, digest or None
            elif mode == "source":
                source = path_input("  可信的本地源码目录（留空返回）> ")
                if not source:
                    continue
                if not (source / "Cargo.toml").is_file():
                    message = "目录中缺少 Cargo.toml。"
                    continue
                args.source_dir, args.version = source, None
            else:
                tag = ask("  发布标签（留空使用最新发布）> ")
                try:
                    args.version = parse_release_tag(tag) if tag else None
                except ValueError:
                    message = "发布标签格式无效。"
                    continue
        elif choice == "3" and system == "linux":
            args.system = not args.system
        elif choice == start_key:
            args.start = not args.start
        elif choice in ("3", "4") and not args.system:
            args.install_dir = path_input("  安装根目录（留空恢复默认）> ")
        elif not choice:
            if mode == "archive" and not args.archive:
                message = "请先按 2 选择安装包。"
                continue
            if mode == "source" and not args.source_dir:
                message = "请先按 2 选择可信的本地源码目录。"
                continue
            if ask("  开始安装？[y/N] > ").lower() in ("y", "yes"):
                if args.system:
                    args.install_dir = None
                return
        else:
            message = "请选择菜单中显示的数字。"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("auto", "download", "source"), default="auto",
                        help="auto requires a signed release and never falls back to a source build")
    package = parser.add_mutually_exclusive_group()
    package.add_argument("--version", type=parse_release_tag,
                         help="release tag, e.g. v26Q4.08.AT-D.01; default: latest published release")
    package.add_argument("--archive", type=Path, help="install a local release archive/package without downloading")
    parser.add_argument("--repo", default=REPOSITORY, help="GitHub OWNER/REPO (default: %(default)s)")
    parser.add_argument("--source-dir", type=Path, help="trusted local checkout required for source builds along with signing keys")
    parser.add_argument("--sha256", help="verify the SHA-256 of --archive")
    parser.add_argument("--install-dir", type=Path, help="portable installation root (app/ and data/)")
    parser.add_argument("--system", action="store_true", help="Linux: install native deb/rpm package with systemd services")
    parser.add_argument("--start", action="store_true", help="start after installation (portable: foreground; system: services)")
    parser.add_argument("--tui", action="store_true", help="open the interactive installation menu")
    args = parser.parse_args()
    if args.tui and len(sys.argv) > 2:
        parser.error("use --tui alone or pass installation options directly")
    if args.tui or (len(sys.argv) == 1 and sys.stdin.isatty() and sys.stdout.isatty()):
        args.tui = True
        installation_menu(args)
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", args.repo):
        parser.error("--repo must be GitHub OWNER/REPO")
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
    except (KeyboardInterrupt, EOFError):
        raise SystemExit(130)
    except (InstallError, OSError, ValueError, subprocess.CalledProcessError, tarfile.TarError, zipfile.BadZipFile, urllib.error.URLError) as error:
        print(f"Install failed: {error}", file=sys.stderr)
        raise SystemExit(1)
