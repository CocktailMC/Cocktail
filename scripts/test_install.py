"""Offline regression tests for the installer (including both release layouts)."""

import argparse
import hashlib
import io
import json
import os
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
    binaries = install.REQUIRED_BINARIES + install.OPTIONAL_BINARIES
    if system == "windows":
        with zipfile.ZipFile(path, "w") as archive:
            for binary in binaries:
                archive.writestr(binary + ".exe", content)
            archive.writestr("web/index.html", "<html>test</html>")
    else:
        with tarfile.open(path, "w:gz") as archive:
            root = tarfile.TarInfo(".")
            root.type = tarfile.DIRTYPE
            archive.addfile(root)
            for name, contents in [(f"./usr/bin/{binary}", content) for binary in binaries] + [
                ("./usr/share/cocktail/web/index.html", b"<html>test</html>")
            ]:
                item = tarfile.TarInfo(name)
                item.size = len(contents)
                archive.addfile(item, io.BytesIO(contents))


class InstallerTests(unittest.TestCase):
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

    def test_auto_falls_back_only_when_asset_unavailable(self):
        with tempfile.TemporaryDirectory() as temp:
            prefix = Path(temp) / "installed"
            args = argparse.Namespace(system=False, mode="auto", archive=None, repo=install.REPOSITORY,
                                      version=None, source_dir=None, sha256=None, install_dir=prefix, start=False)

            def build(root, stage, system):
                for binary in install.REQUIRED_BINARIES:
                    (stage / binary).write_bytes(b"compiled")
                (stage / "web").mkdir()
                (stage / "web" / "index.html").write_text("UI")

            with patch.object(install, "host_platform", return_value=("linux", "aarch64")), \
                    patch.object(install, "get_release", return_value=release_fixture()), \
                    patch.object(install, "checkout_source", return_value=Path(temp)) as checkout, \
                    patch.object(install, "build_source", side_effect=build):
                install.install(args)
                self.assertEqual(checkout.call_args.args[2], release_fixture()["tag_name"])
            self.assertTrue((prefix / "app" / "cocktail-control").is_file())
            with patch.object(install, "host_platform", return_value=("linux", "x86_64")), \
                    patch.object(install, "get_release", return_value=release_fixture()), \
                    patch.object(install, "download_release", side_effect=install.InstallError("corrupt")), \
                    patch.object(install, "build_source") as build_source:
                with self.assertRaisesRegex(install.InstallError, "corrupt"):
                    install.install(args)
                build_source.assert_not_called()


if __name__ == "__main__":
    unittest.main()
