"""Offline regression tests for the installer (including both release layouts)."""

import argparse
import hashlib
import io
import json
import os
import subprocess
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import install


def release_fixture():
    return {
        "tag_name": "v26Q4.08.AT-D.01",
        "assets": [
            {"name": "Cocktail.26Q4.08.AT-D.01+B12.Windows.x86_64.zip"},
            {"name": "Cocktail.26Q4.08.AT-D.01+B12.Linux.x86_64.tar.gz"},
            {"name": "Cocktail.26Q4.08.AT-D.01+B12.Linux.x86_64.deb"},
            {"name": "Cocktail.26Q4.08.AT-D.01+B12.Linux.x86_64.rpm"},
            {"name": "SHA256SUMS"},
        ],
    }


def make_archive(path, system, content=b"test binary"):
    signer = Path(install.__file__).with_name("sign-components.mjs")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        key = root / "ephemeral.pem"
        pub = subprocess.check_output(["node", signer, "keygen", key], text=True).strip()
        stage = root / "stage"
        (stage / "web").mkdir(parents=True)
        (stage / "web/index.html").write_bytes(b"<html>test</html>")
        for name in install.REQUIRED_BINARIES:
            (stage / (name + (".exe" if system == "windows" else ""))).write_bytes(content)
        subprocess.run(["node", signer, "bundle", stage], check=True, env={
            **os.environ, "COCKTAIL_SIGNING_KEY_FILE": str(key), "COCKTAIL_SIGNING_PUBLIC_KEY": pub,
        })
        if system == "windows":
            with zipfile.ZipFile(path, "w") as archive:
                for file in stage.rglob("*"):
                    if file.is_file():
                        archive.write(file, file.relative_to(stage))
        else:
            with tarfile.open(path, "w:gz") as archive:
                for file in stage.iterdir():
                    prefix = "./usr/share/cocktail/" if file.name == "web" else "./usr/bin/"
                    archive.add(file, prefix + file.name)
        return pub


class InstallerTests(unittest.TestCase):
    def test_explicit_release_tags_in_cli_and_menu(self):
        for tag, expected in (("V1.2", "V1.2"), ("v1.2", "v1.2"), ("1.2", "v1.2")):
            for menu in (False, True):
                argv = ["install.py", "--tui"] if menu else ["install.py", "--version", tag]
                with self.subTest(tag=tag, menu=menu), patch.object(install.sys, "argv", argv), \
                        patch.object(install, "host_platform", return_value=("windows", "x86_64")), \
                        patch("builtins.input", side_effect=["2", tag, "", "y"]), patch("builtins.print"):
                    args = install.parse_args()
                    self.assertEqual(args.version, expected)
                    payload = json.dumps({"tag_name": expected}).encode()
                    with patch.object(install, "request", return_value=io.BytesIO(payload)) as fetch:
                        install.get_release(args.repo, args.version)
                    fetch.assert_called_once_with(f"https://api.github.com/repos/{args.repo}/releases/tags/{expected}")

    def test_archive_cannot_claim_a_release_version(self):
        argv = ["install.py", "--archive", "local.zip", "--version", "v999"]
        with patch.object(install.sys, "argv", argv), patch.object(install.sys, "stderr", io.StringIO()), \
                self.assertRaises(SystemExit) as error:
            install.parse_args()
        self.assertEqual(error.exception.code, 2)

    def test_wrong_or_missing_tag_stops_before_download(self):
        for mode in ("auto", "download"):
            for response in ({}, {"tag_name": "vother"}):
                argv = ["install.py", "--mode", mode, "--version", "V1.2"]
                payload = json.dumps(response).encode()
                with self.subTest(mode=mode, response=response), patch.object(install.sys, "argv", argv), \
                        patch.object(install, "request", return_value=io.BytesIO(payload)) as fetch, \
                        patch.object(install, "release_asset") as select, patch("builtins.print"), \
                        patch.object(install, "download_release") as download, \
                        patch.object(install, "install_portable") as deploy:
                    with self.assertRaisesRegex(install.InstallError, "V1.2"):
                        install.install(install.parse_args())
                    fetch.assert_called_once()
                    select.assert_not_called()
                    download.assert_not_called()
                    deploy.assert_not_called()

    def test_menu_requires_explicit_source_directory(self):
        with patch.object(install.sys, "argv", ["install.py", "--tui"]), patch("builtins.print"), \
                patch("builtins.input", side_effect=["1", "3", "", "q"]) as answer, \
                self.assertRaises(SystemExit):
            install.parse_args()
        self.assertIn("选择", answer.call_args.args[0])

    def test_tui_linux_package_and_version(self):
        responses = ["1", "2", "2", "1.2.3", "3", "4", "", "y"]
        with patch.object(install.sys, "argv", ["install.py", "--tui"]), \
                patch.object(install, "host_platform", return_value=("linux", "x86_64")), \
                patch("builtins.input", side_effect=responses), patch("builtins.print"):
            args = install.parse_args()
        self.assertEqual((args.mode, args.version), ("download", "v1.2.3"))
        self.assertTrue(args.system and args.start)
        self.assertIsNone(args.install_dir)

    def test_tui_windows_archive_and_confirmation(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            archive = root / "test package.zip"
            pub = make_archive(archive, "windows")
            prefix = root / "install path"
            responses = ["1", "4", "2", str(archive), install.sha256_file(archive),
                         "3", str(prefix), "", "n", "", "y"]
            with patch.object(install.sys, "argv", ["install.py", "--tui"]), \
                    patch.object(install, "host_platform", return_value=("windows", "x86_64")), \
                    patch("builtins.input", side_effect=responses), patch("builtins.print"):
                with patch.dict(os.environ, {"COCKTAIL_SIGNING_PUBLIC_KEY": pub}):
                    install.install(install.parse_args())
            self.assertTrue((prefix / "app" / "Start-Cocktail.cmd").is_file())

    def test_tui_cancel_before_install(self):
        with patch.object(install.sys, "argv", ["install.py", "--tui"]), \
                patch("builtins.input", return_value="q"), patch("builtins.print"), \
                self.assertRaises(SystemExit) as result:
            install.parse_args()
        self.assertEqual(result.exception.code, 0)

    @unittest.skipUnless(os.name == "nt", "requires cmd.exe")
    def test_windows_zip_launcher_uses_extracted_root(self):
        scripts = Path(__file__).resolve().parents[1] / "packaging/windows"
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            app = root / "zip root"
            shared = root / "program data" / "Cocktail"
            (app / "data").mkdir(parents=True)
            (app / "data/store").write_bytes(b"portable")
            env = dict(os.environ, ProgramData=str(shared.parent))
            env.pop("COCKTAIL_DATA_DIR", None)

            def launch(name, broken=False):
                text = (scripts / name).read_text(encoding="ascii")
                if broken:
                    text = text.replace('set "ROOT=%~dp0"', 'set "ROOT=%~dp0missing\\"')
                # Stop at the control executable and report its working directory and override.
                preamble, command, _ = text.partition('"%ROOT%cocktail-control.exe"')
                self.assertTrue(command)
                (app / "probe.cmd").write_text(preamble + 'cd\necho "%COCKTAIL_DATA_DIR%"\n', encoding="ascii")
                return subprocess.run(["cmd.exe", "/d", "/u", "/c", r"zip root\probe.cmd"],
                                      cwd=root, env=env, capture_output=True, timeout=10)

            def check(name, expected):
                result = launch(name)
                self.assertEqual(result.returncode, 0, result.stderr)
                cwd, override = result.stdout.decode("utf-16-le").splitlines()[-2:]
                self.assertEqual(Path(cwd), expected)
                self.assertEqual(override, f'"{env.get("COCKTAIL_DATA_DIR", "")}"')

            check("Start-Cocktail.cmd", app)
            (shared / "data").mkdir(parents=True)
            (shared / "data/store").write_bytes(b"shared")
            check("Start-Cocktail.cmd", app)
            env["COCKTAIL_DATA_DIR"] = str(root / "custom data")
            check("Start-Cocktail.cmd", app)
            self.assertNotEqual(launch("Start-Cocktail.cmd", broken=True).returncode, 0)
            check("Start-Cocktail-MSI.cmd", shared)
            self.assertEqual((app / "data/store").read_bytes(), b"portable")
            self.assertEqual((shared / "data/store").read_bytes(), b"shared")

    def test_archive_limits_are_cumulative(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for system, suffix in (("windows", "zip"), ("linux", "tar.gz")):
                archive = root / f"release.{suffix}"
                make_archive(archive, system, b"x" * 32)
                for setting, limit in (("MAX_ARCHIVE_ENTRIES", 1), ("MAX_EXTRACTED_BYTES", 32)):
                    with self.subTest(system=system, setting=setting), patch.object(install, setting, limit):
                        with self.assertRaisesRegex(install.InstallError, "exceeds installation limits"):
                            install.extract_archive(archive, root / f"{system}-{setting}")

    def test_selects_actual_release_assets(self):
        release = release_fixture()
        self.assertTrue(install.release_asset(release, "windows", "x86_64", "zip")["name"].endswith("Windows.x86_64.zip"))
        self.assertTrue(install.release_asset(release, "linux", "x86_64", "deb")["name"].endswith("Linux.x86_64.deb"))
        self.assertTrue(install.release_asset(release, "linux", "x86_64", "rpm")["name"].endswith("Linux.x86_64.rpm"))
        self.assertTrue(install.release_asset(release, "linux", "x86_64", "tar.gz")["name"].endswith("Linux.x86_64.tar.gz"))
        with self.assertRaises(install.ReleaseUnavailable):
            install.release_asset(release, "linux", "aarch64", "tar.gz")
        with self.assertRaises(install.ReleaseUnavailable):
            install.release_asset(release, "darwin", "aarch64", "tar.gz")

    def test_latest_includes_prereleases_and_excludes_drafts(self):
        published = [
            {"tag_name": "vold", "draft": False, "published_at": "2026-10-01T00:00:00Z"},
            {"tag_name": "vdraft", "draft": True, "published_at": "2026-12-01T00:00:00Z"},
            {"tag_name": "vnew", "draft": False, "prerelease": True, "published_at": "2026-11-01T00:00:00Z"},
        ]
        with patch.object(install, "request", return_value=io.BytesIO(json.dumps(published).encode())):
            self.assertEqual(install.get_release(install.REPOSITORY, None)["tag_name"], "vnew")

    def test_public_asset_proxy_and_partial_retry(self):
        url = "https://github.com/CocktailMC/Cocktail/releases/download/v1/app%2BB1.zip"
        with patch.dict(os.environ, {"COCKTAIL_GH_PROXY": "1"}):
            self.assertEqual(install.asset_urls(url), ["https://v4.gh-proxy.org/" + url, "https://gh-proxy.com/" + url, url])
            for direct in [url + "?query=1", url.replace("CocktailMC", "other"),
                           "https://api.github.com/repos/CocktailMC/Cocktail/releases"]:
                self.assertEqual(install.asset_urls(direct), [direct])
            responses = [io.BytesIO(b"partial-long"), OSError("unavailable"), io.BytesIO(b"ok")]
            with tempfile.TemporaryDirectory() as folder, patch.object(install, "request", side_effect=responses) as fetch:
                dest = Path(folder) / "app.zip"
                install.download_asset({"browser_download_url": url, "size": 2, "name": "app.zip"}, dest)
                self.assertEqual(dest.read_bytes(), b"ok")
                self.assertEqual([c.args[0] for c in fetch.call_args_list], install.asset_urls(url))
        with patch.dict(os.environ, {"COCKTAIL_GH_PROXY": "0"}):
            self.assertEqual(install.asset_urls(url), [url])

    def test_local_write_failure_does_not_retry_download(self):
        url = "https://github.com/CocktailMC/Cocktail/releases/download/v1/app.zip"
        asset = {"browser_download_url": url, "size": 4, "name": "app.zip"}
        for failure, message in [(OSError("disk full"), "disk full"), (2, "short write")]:
            with self.subTest(message), patch.dict(os.environ, {"COCKTAIL_GH_PROXY": "1"}), \
                    patch.object(install, "request", side_effect=lambda _: io.BytesIO(b"data")) as fetch, \
                    patch.object(Path, "open") as opened:
                output = opened.return_value.__enter__.return_value
                output.write.side_effect = [failure] * 3
                with self.assertRaisesRegex(install.InstallError, message):
                    install.download_asset(asset, Path("app.zip"))
                fetch.assert_called_once_with(install.asset_urls(url)[0])
                output.truncate.assert_not_called()

    def test_network_read_failure_retries_from_the_start(self):
        url = "https://github.com/CocktailMC/Cocktail/releases/download/v1/app.zip"
        interrupted = io.BytesIO()
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, {"COCKTAIL_GH_PROXY": "1"}), \
                patch.object(interrupted, "read", side_effect=[b"partial", OSError("connection reset")]), \
                patch.object(install, "request", side_effect=[interrupted, io.BytesIO(b"ok")]) as fetch:
            dest = Path(folder) / "app.zip"
            install.download_asset({"browser_download_url": url, "size": 2, "name": "app.zip"}, dest)
            self.assertEqual(dest.read_bytes(), b"ok")
            self.assertEqual([c.args[0] for c in fetch.call_args_list], install.asset_urls(url)[:2])

    def test_reject_disagreeing_github_and_proxy_digests(self):
        release = release_fixture()
        asset = release["assets"][0]
        asset["digest"] = "sha256:" + "0" * 64

        def download(item, target):
            self.assertEqual(item["name"], "SHA256SUMS")
            self.assertTrue(item["allow_proxy"])
            target.write_text("1" * 64 + "  " + asset["name"])

        with tempfile.TemporaryDirectory() as temp, patch.object(install, "download_asset", side_effect=download):
            with self.assertRaisesRegex(install.InstallError, "disagree"):
                install.download_release(release, asset, Path(temp))

    def test_download_rejects_checksum_mismatch(self):
        release = release_fixture()
        asset = release["assets"][0]
        good = b"verified bytes"
        expected = hashlib.sha256(good).hexdigest()

        def download(item, target):
            if item["name"] == "SHA256SUMS":
                target.write_text(f"{expected}  {asset['name']}\n")
            else:
                target.write_bytes(b"corrupt bytes")

        with tempfile.TemporaryDirectory() as temp, patch.object(install, "download_asset", side_effect=download):
            with self.assertRaisesRegex(install.InstallError, "SHA-256 verification failed"):
                install.download_release(release, asset, Path(temp))

    def test_both_archive_layouts_and_data_survive_upgrade(self):
        for system, extension in [("windows", "zip"), ("linux", "tar.gz")]:
            with self.subTest(system=system), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                prefix = root / "installation with spaces"
                archive = root / f"first.{extension}"
                make_archive(archive, system, b"old")
                first = root / "first"
                first.mkdir()
                stage = first / "app"
                stage.mkdir()
                install.stage_archive(archive, first, stage, system)
                install.write_launcher(stage, system)
                (stage / install.INSTALL_MARKER).write_text("{}")
                app = install.install_portable(stage, prefix)
                data = prefix / "data"
                data.mkdir()
                (data / "cocktail.db").write_bytes(b"keep")
                (prefix / "user.conf").write_text("keep")
                second = root / "second"
                second.mkdir()
                stage2 = second / "app"
                stage2.mkdir()
                archive2 = root / f"second.{extension}"
                make_archive(archive2, system, b"new")
                install.stage_archive(archive2, second, stage2, system)
                install.write_launcher(stage2, system)
                (stage2 / install.INSTALL_MARKER).write_text("{}")
                install.install_portable(stage2, prefix)
                self.assertEqual((data / "cocktail.db").read_bytes(), b"keep")
                self.assertEqual((prefix / "user.conf").read_text(), "keep")
                binary = app / ("cocktail-control.exe" if system == "windows" else "cocktail-control")
                self.assertEqual(binary.read_bytes(), b"new")
                self.assertTrue((app / "web" / "index.html").is_file())
                launcher = app / ("Start-Cocktail.cmd" if system == "windows" else "start-cocktail.sh")
                self.assertTrue(launcher.is_file())
                if system == "linux":
                    self.assertTrue(os.access(binary, os.X_OK))

    def test_archive_rejects_traversal_and_symlinks(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            bad = root / "bad.zip"
            with zipfile.ZipFile(bad, "w") as archive:
                archive.writestr("../outside.txt", "escape")
            with self.assertRaises(install.InstallError):
                install.extract_archive(bad, root / "zip-out")
            self.assertFalse((root / "outside.txt").exists())
            bad_tar = root / "bad.tar.gz"
            with tarfile.open(bad_tar, "w:gz") as archive:
                item = tarfile.TarInfo("link")
                item.type = tarfile.SYMTYPE
                item.linkname = "/tmp"
                archive.addfile(item)
            with self.assertRaises(install.InstallError):
                install.extract_archive(bad_tar, root / "tar-out")

    def test_unmanaged_directory_and_data_inside_app_are_protected(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            stage = root / "staged"
            stage.mkdir()
            (stage / install.INSTALL_MARKER).write_text("{}")
            prefix = root / "prefix"
            app = prefix / "app"
            app.mkdir(parents=True)
            (app / "important.txt").write_text("keep")
            with self.assertRaisesRegex(install.InstallError, "unmanaged"):
                install.install_portable(stage, prefix)
            self.assertEqual((app / "important.txt").read_text(), "keep")
            (app / install.INSTALL_MARKER).write_text("{}")
            with patch.dict(os.environ, {"COCKTAIL_DATA_DIR": "app/custom-data"}):
                with self.assertRaisesRegex(install.InstallError, "inside the managed"):
                    install.install_portable(stage, prefix)

    def test_portable_refuses_go_installations_before_recovery_or_cleanup(self):
        for host in ("cocktail-host", "cocktail-host.exe"):
            for state in ("registered", "unregistered", "interrupted", "previous", "flag-only"):
                with self.subTest(host=host, state=state), tempfile.TemporaryDirectory() as temp:
                    prefix = Path(temp) / "installation"
                    stage = Path(temp) / "stage"
                    stage.mkdir()
                    (stage / install.INSTALL_MARKER).write_text("{}")
                    (prefix / "data").mkdir(parents=True)
                    (prefix / "data/store").write_bytes(b"data")
                    app, old = prefix / "app", prefix / ".app-previous"
                    for directory in ((old,) if state == "interrupted" else (app, old)):
                        directory.mkdir()
                        (directory / install.INSTALL_MARKER).write_text("{}")
                        (directory / "custom").write_text(directory.name)
                    if state in ("registered", "flag-only"):
                        (prefix / ".cocktail-service").touch()
                    if state != "flag-only":
                        owner = old if state in ("interrupted", "previous") else app
                        (owner / host).write_bytes(b"host")

                    def snapshot():
                        return {p.relative_to(prefix): p.read_bytes() if p.is_file() else None
                                for p in prefix.rglob("*")}

                    before = snapshot()
                    with self.assertRaisesRegex(install.InstallError, "Go installer"):
                        install.install_portable(stage, prefix)
                    self.assertEqual(snapshot(), before)
                    self.assertFalse((prefix / ".cocktail-install.lock").exists())

    def test_failed_replacement_restores_previous_application(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            stage = root / "stage"
            stage.mkdir()
            (stage / install.INSTALL_MARKER).write_text("{}")
            (stage / "cocktail-control").write_bytes(b"old")
            prefix = root / "prefix"
            app = install.install_portable(stage, prefix)
            (stage / "cocktail-control").write_bytes(b"new")
            rename = Path.rename

            def fail_replacement(path, target):
                if path.parent.name.startswith(".cocktail-stage-"):
                    raise PermissionError("simulated replacement failure")
                return rename(path, target)

            with patch.object(Path, "rename", fail_replacement):
                with self.assertRaises(PermissionError):
                    install.install_portable(stage, prefix)
            self.assertEqual((app / "cocktail-control").read_bytes(), b"old")
            self.assertFalse((prefix / ".cocktail-install.lock").exists())
            install.install_portable(stage, prefix)
            self.assertEqual((app / "cocktail-control").read_bytes(), b"new")

    def test_source_build_uses_native_target_and_web_build(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            native = "x86_64-unknown-linux-gnu"
            build = root / "custom-target" / native / "release"
            build.mkdir(parents=True)
            for binary in install.REQUIRED_BINARIES:
                (build / binary).write_bytes(b"native")
            web = root / "admin" / "dist"
            web.mkdir(parents=True)
            (web / "index.html").write_text("UI")
            stage = root / "staged"
            stage.mkdir()
            outputs = [f"host: {native}\n", json.dumps({"target_directory": str(root / 'custom-target')})]
            with patch.object(install, "tool", side_effect=lambda name: name), \
                    patch.object(install.subprocess, "check_output", side_effect=outputs), \
                    patch.object(install, "run") as run:
                install.build_source(root, stage, "linux")
            cargo = run.call_args_list[0].args[0]
            self.assertIn("--locked", cargo)
            self.assertEqual(cargo[cargo.index("--target") + 1], native)
            self.assertEqual(run.call_args_list[1].args[0], ["npm", "ci"])
            self.assertEqual(run.call_args_list[2].args[0], ["npm", "run", "build"])
            self.assertTrue((stage / "cocktail-control").is_file())
            self.assertTrue((stage / "web" / "index.html").is_file())

    def test_windows_rust_downloads_verified_native_installer(self):
        for arch in ("x86_64", "aarch64"):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as temp, \
                    patch.object(install, "rust_ready", side_effect=[False, False, True]), \
                    patch.object(install.shutil, "which", return_value=None), \
                    patch.object(install, "add_tool_dir"), patch.object(install, "run") as run, \
                    patch.object(install, "request", side_effect=[
                        io.BytesIO(b"installer"), io.BytesIO(hashlib.sha256(b"installer").hexdigest().encode())
                    ]) as request:
                install.ensure_rust("windows", arch, Path(temp))
                url = f"https://static.rust-lang.org/rustup/dist/{arch}-pc-windows-msvc/rustup-init.exe"
                self.assertEqual([call.args[0] for call in request.call_args_list], [url, url + ".sha256"])
                self.assertEqual(run.call_args.args[0][0], str(Path(temp) / "rustup-init.exe"))

    def test_unix_node_pins_version_and_rejects_corrupt_archive(self):
        filename = "node-v22.12.0-darwin-arm64.tar.gz"
        sums = f"{'0' * 64}  {filename}\n".encode()

        def download(command):
            self.assertEqual(command[-1], f"https://nodejs.org/dist/v22.12.0/{filename}")
            Path(command[-2]).write_bytes(b"partial download")

        with tempfile.TemporaryDirectory() as temp, patch.object(install, "node_ready", return_value=False), \
                patch.object(install, "request", return_value=io.BytesIO(sums)), \
                patch.object(install, "tool", return_value="curl"), patch.object(install, "run", side_effect=download):
            with self.assertRaisesRegex(install.InstallError, "SHA-256 verification failed"):
                install.ensure_node("darwin", "aarch64", Path(temp))

    def test_windows_node_uses_winget_and_checks_result(self):
        with patch.object(install, "node_ready", side_effect=[False, False, False]), \
                patch.object(install, "add_tool_dir"), patch.object(install, "tool", return_value="winget"), \
                patch.object(install, "run") as run:
            with self.assertRaisesRegex(install.InstallError, "Node.js installation incomplete"):
                install.ensure_node("windows", "x86_64", Path("."))
            self.assertEqual(run.call_args.args[0][:4], ["winget", "install", "--id", "OpenJS.NodeJS.LTS"])

    def test_available_tools_skip_installers(self):
        with patch.object(install, "tool_version", return_value=(22, 12, 0)), \
                patch.object(install, "run") as run, patch.object(install, "request") as request:
            install.ensure_rust("windows", "aarch64", Path("."))
            install.ensure_node("linux", "x86_64", Path("."))
            run.assert_not_called()
            request.assert_not_called()

    def test_unix_rust_uses_https_and_noninteractive_setup(self):
        with patch.object(install, "rust_ready", side_effect=[False, False, True]), \
                patch.object(install.shutil, "which", return_value=None), \
                patch.object(install, "tool", side_effect=lambda name: name), \
                patch.object(install, "add_tool_dir"), patch.object(install, "run") as run:
            install.ensure_rust("linux", "x86_64", Path("."))
            self.assertEqual(run.call_args_list[0].args[0][:6],
                             ["curl", "--proto", "=https", "--tlsv1.2", "-sSf", "https://sh.rustup.rs"])
            self.assertIn("-y", run.call_args_list[1].args[0])

    def test_auto_rejects_unsigned_source_fallback(self):
        with tempfile.TemporaryDirectory() as temp:
            prefix = Path(temp) / "installed"
            args = argparse.Namespace(system=False, mode="auto", archive=None, repo=install.REPOSITORY,
                                      version=None, source_dir=None, sha256=None, install_dir=prefix, start=False)

            with patch.object(install, "host_platform", return_value=("linux", "aarch64")), \
                    patch.object(install, "get_release", return_value=release_fixture()), \
                    patch.object(install, "checkout_source") as checkout:
                with self.assertRaisesRegex(install.InstallError, "signed release"):
                    install.install(args)
                checkout.assert_not_called()
            self.assertFalse(prefix.exists())
            with patch.object(install, "host_platform", return_value=("linux", "x86_64")), \
                    patch.object(install, "get_release", return_value=release_fixture()), \
                    patch.object(install, "download_release", side_effect=install.InstallError("corrupt")), \
                    patch.object(install, "ensure_rust") as rust, patch.object(install, "ensure_node") as node, \
                    patch.object(install, "build_source") as build_source:
                with self.assertRaisesRegex(install.InstallError, "corrupt"):
                    install.install(args)
                build_source.assert_not_called()
                rust.assert_not_called()
                node.assert_not_called()


if __name__ == "__main__":
    unittest.main()
