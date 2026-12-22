#!/usr/bin/env python3
"""规则与版本规划的单元测试。不访问网络。"""

from __future__ import annotations

import contextlib
import io
import json
import shutil
import tempfile
import unittest
import uuid
from datetime import datetime, timezone
from pathlib import Path
from typing import Iterator
from unittest.mock import patch

import cocktail_release as rel
from download_links import download_table


@contextlib.contextmanager
def temp_dir() -> Iterator[Path]:
    """临时目录：不用 tempfile.mkdtemp，因为它在 Windows 上以 0o700 创建，
    受 DSH 沙箱限制时目录内的写入会被拒绝；普通 mkdir 继承可写 ACL。"""
    path = Path(tempfile.gettempdir()) / f"cocktail-release-{uuid.uuid4().hex}"
    path.mkdir(parents=True)
    try:
        yield path
    finally:
        shutil.rmtree(path, ignore_errors=True)

FIXTURES = Path(__file__).with_name("fixtures")
ATD_NOTES = """# Cocktail Manager 26Q4.08.AT-D.01

## Changes
- 进入 AT-D 开发者验收测试。

## Known issues
- 待验收反馈。

## Upgrade notes
- 无数据迁移。

## Approval
2026-12-17 维护者批准功能冻结并进入 AT-D。
"""


def rules() -> rel.Rules:
    return rel.load_rules()


def pr(number: int, files: list[str], labels: list[str] | None = None, when: str = "2026-10-04T00:00:00Z") -> rel.PullRequest:
    return rel.PullRequest(number, f"change {number}", when, tuple(labels or []), tuple(files))


NOW = datetime(2026, 10, 4, tzinfo=timezone.utc)


class RuntimeServiceTests(unittest.TestCase):
    def test_socket_is_one_argument_from_the_shared_environment(self):
        folder = Path(__file__).resolve().parents[2] / "packaging" / "systemd"

        def unit(role):
            lines = (folder / f"cocktail-{role}.service").read_text(encoding="utf-8").splitlines()
            return dict(line.split("=", 1) for line in lines if "=" in line)

        control, runtime = unit("control"), unit("runtime")
        self.assertEqual(control["EnvironmentFile"], runtime["EnvironmentFile"])
        default = "COCKTAIL_RUNTIME_SOCKET=/run/cocktail/runtime.sock"
        self.assertEqual(control["Environment"], default)
        self.assertEqual(runtime["Environment"], default)
        # systemd expands ${VAR} as a single argument, even for paths with spaces.
        for override in (None, "/run/cocktail/alt.sock", "/run/cocktail/alt path.sock", "", "   "):
            with self.subTest(override=override):
                value = default.split("=", 1)[1] if override is None else override
                argv = [arg.replace("${COCKTAIL_RUNTIME_SOCKET}", value)
                        for arg in runtime["ExecStart"].split()]
                self.assertEqual(argv, ["/usr/bin/cocktail-runtime", "--serve", value])


class VersionTests(unittest.TestCase):
    def test_parse_dt_with_build(self) -> None:
        version = rel.parse_version("26Q4.18.AT-D.03+B1842")
        self.assertEqual(version.stage, "AT-D")
        self.assertEqual(version.major, 18)
        self.assertEqual(version.build, "B1842")
        self.assertEqual(version.base(rules()), "26Q4.18.AT-D.03")
        self.assertEqual(version.tag(rules()), "v26Q4.18.AT-D.03")

    def test_reject_cargo_transition_string(self) -> None:
        with self.assertRaises(ValueError):
            rel.parse_version("26.4.11-DP")

    def test_tag_ignores_legacy_and_build_metadata(self) -> None:
        self.assertIsNone(rel.parse_tag("2026Q4"))
        self.assertIsNone(rel.parse_tag("v26Q4.18.DT.01+B12"))
        parsed = rel.parse_tag("v26Q4.18.DT.01")
        self.assertIsNotNone(parsed)
        assert parsed is not None
        self.assertEqual(parsed.major, 18)

    def test_quarter(self) -> None:
        self.assertEqual(rel.quarter_of(datetime(2026, 1, 1, tzinfo=timezone.utc)), (26, 1))
        self.assertEqual(rel.quarter_of(NOW), (26, 4))
        self.assertEqual(rel.quarter_of(datetime(2026, 12, 31, tzinfo=timezone.utc)), (26, 4))


class CountingTests(unittest.TestCase):
    def test_docs_only_do_not_count(self) -> None:
        sample = pr(1, ["README.md", "design/webui/home.png", ".github/workflows/ci.yml"])
        self.assertFalse(rel.is_counting(sample, rules()))

    def test_code_change_counts(self) -> None:
        sample = pr(2, ["README.md", "crates/cocktail-control/src/main.rs"])
        self.assertTrue(rel.is_counting(sample, rules()))

    def test_skip_label(self) -> None:
        sample = pr(3, ["crates/cocktail-control/src/lib.rs"], ["dt:skip"])
        self.assertFalse(rel.is_counting(sample, rules()))

    def test_empty_files_do_not_count(self) -> None:
        self.assertFalse(rel.is_counting(pr(4, []), rules()))

    def test_since_excludes_already_shipped(self) -> None:
        older = pr(1, ["crates/a.rs"], when="2026-10-01T00:00:00Z")
        newer = pr(2, ["crates/b.rs"], when="2026-10-05T00:00:00Z")
        counted = rel.counting_since([older, newer], "2026-10-03T00:00:00Z", rules())
        self.assertEqual([item.number for item in counted], [2])


class DecisionTests(unittest.TestCase):
    def test_auto_counts_only_merges_in_the_target_history(self) -> None:
        # GitHub may already list C while the workflow for A is still queued.
        # Use the same timestamp for all merges, including the release boundary.
        a, b, c, docs = (ch * 40 for ch in "abcd")
        when = "2026-10-04T00:00:00Z"
        pulls = [
            dict(number=i, merged_at=when, merge_commit_sha=sha, url=f"mock/{i}")
            for i, sha in enumerate((a, b, c, docs), 1)
        ]
        tags = []

        def request(url, token):
            if "/pulls?" in url:
                return pulls, ""
            if "/files?" in url:
                return [{"filename": "README.md" if url.startswith("mock/4/") else "scripts/install.py"}], ""
            if "/tags?" in url:
                return tags, ""
            if url == "mock/tag":
                return {"commit": {"committer": {"date": when}}, "sha": b}, ""
            self.fail(url)

        def plan(target, expected):
            args = rel.build_parser().parse_args(["plan", "--build-id", "12", "--commit", target,
                                                   "--now", when])
            with patch.object(rel.os, "environ", {"GITHUB_TOKEN": "offline"}), \
                    patch.object(rel, "_request", side_effect=request), \
                    patch("subprocess.check_output", side_effect=git):
                result = rel.plan_from_args(args, rules())
            self.assertEqual([item.number for item in result.counted], expected)
            self.assertEqual(result.release, len(expected) >= 2)
            return result

        def git(command, **kwargs):
            if command == ["git", "rev-parse", "--is-shallow-repository"]:
                return "false\n"
            self.assertEqual(command[:2], ["git", "rev-list"])
            self.assertEqual(command[3:], ["^" + b] if tags else [])
            history = [a, docs, b, c]
            return "\n".join(history[3 if tags else 0:history.index(command[2]) + 1])

        plan(a, [1])
        pulls.append(pulls[0])
        result = plan(b, [1, 2])
        notes = rel.release_notes(result, rules(), b)
        self.assertIn(b, notes)
        self.assertIn("#2", notes)
        self.assertNotIn("#3", notes)
        tags.append({"name": "v26Q4.01.DT.01", "commit": {"url": "mock/tag", "sha": b}})
        plan(c, [3])
        plan(a, [])
        plan(b, [])
        pulls[2]["merge_commit_sha"] = None
        with self.assertRaisesRegex(RuntimeError, "#3"):
            plan(c, [])

    def test_auto_rejects_incomplete_history(self) -> None:
        with patch("subprocess.check_output", return_value="true\n") as git:
            with self.assertRaisesRegex(RuntimeError, "Git"):
                rel.unshipped_commits(Path("."), "a" * 40, [])
            git.assert_called_once()
        with self.assertRaises(ValueError):
            rel.unshipped_commits(Path("."), "", [])

    def test_one_pr_does_not_release(self) -> None:
        decision = rel.decide_auto(
            [pr(1, ["crates/a.rs"])],
            ["2026Q4"],
            None,
            NOW,
            "B12",
            rules(),
        )
        self.assertFalse(decision.release)
        self.assertIn("1/2", decision.reason)

    def test_two_prs_cut_first_dt_of_quarter(self) -> None:
        decision = rel.decide_auto(
            [pr(1, ["crates/a.rs"]), pr(2, ["admin/src/App.tsx"])],
            ["2026Q4", "v26Q3.04.GA.01"],
            None,
            NOW,
            "B12",
            rules(),
        )
        self.assertTrue(decision.release)
        assert decision.version is not None
        self.assertEqual(decision.version.base(rules()), "26Q4.01.DT.01")
        self.assertEqual(decision.version.tag(rules()), "v26Q4.01.DT.01")
        self.assertNotIn("+", decision.version.tag(rules()))

    def test_existing_major_increments(self) -> None:
        decision = rel.decide_auto(
            [pr(8, ["crates/a.rs"]), pr(9, ["crates/b.rs"])],
            ["v26Q4.18.DT.01", "v26Q4.20.DP.01"],
            None,
            NOW,
            "B99",
            rules(),
        )
        assert decision.version is not None
        self.assertEqual(decision.version.major, 21)
        self.assertEqual(decision.version.stage, "DT")

    def test_manual_minor_bump_stays_on_same_major(self) -> None:
        decision = rel.decide_manual(
            ["v26Q4.23.RC.01"],
            NOW,
            "B3",
            rules(),
            "RC",
            "minor",
            1,
        )
        assert decision.version is not None
        self.assertEqual(decision.version.base(rules()), "26Q4.23.RC.02")
        self.assertFalse(decision.version.stage in rules().prerelease and decision.version.stage == "GA")
        self.assertIn("RC", rules().prerelease)

    def test_manual_minor_without_history_fails(self) -> None:
        with self.assertRaises(ValueError):
            rel.decide_manual([], NOW, "B3", rules(), "GA", "minor", 1)

    def test_manual_atd_major_bump(self) -> None:
        decision = rel.decide_manual(
            ["v26Q4.07.DT.01"], NOW, "B1842", rules(), "AT-D", "major", 1
        )
        assert decision.version is not None
        self.assertEqual(decision.version.base(rules()), "26Q4.08.AT-D.01")
        self.assertEqual(decision.version.tag(rules()), "v26Q4.08.AT-D.01")

    def test_manual_atd_minor_bump_keeps_stage_and_major(self) -> None:
        decision = rel.decide_manual(
            ["v26Q4.08.AT-D.01"], NOW, "B3", rules(), "AT-D", "minor", 1
        )
        assert decision.version is not None
        self.assertEqual(decision.version.base(rules()), "26Q4.08.AT-D.02")

    def test_asset_name(self) -> None:
        version = rel.parse_version("26Q4.01.DT.01")
        version = rel.Version(version.yy, version.quarter, version.major, version.stage, version.minor, "B12")
        self.assertEqual(
            rel.asset_name(version, "deb", rules()),
            "Cocktail.26Q4.01.DT.01+B12.Linux.x86_64.deb",
        )

    def test_published_download_links(self):
        with temp_dir() as dist:
            names = ["Cocktail.26Q4.01.DT.01+B12.Linux.aarch64.tar.gz",
                     "Cocktail.install.Windows.x86_64.exe"]
            for name in names + ["notes.md", "SHA256SUMS"]:
                (dist / name).touch()
            table = download_table(dist, "v26Q4.01.DT.01")
            for name in names:
                url = "https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.01.DT.01/" + name.replace("+", "%2B")
                self.assertIn(f"](https://gh-proxy.com/{url})", table)
                self.assertIn(f"](https://v4.gh-proxy.org/{url})", table)
                self.assertIn(f"]({url})", table)
            self.assertNotIn("notes.md", table)
            with self.assertRaises(ValueError):
                download_table(dist, "../bad")

    def test_aarch64_release_assets(self) -> None:
        version = rel.parse_version("26Q4.01.DT.01+B12")
        for kind in ("deb", "rpm", "tar.gz", "zip"):
            system = "Windows" if kind == "zip" else "Linux"
            self.assertEqual(rel.asset_name(version, kind, rules(), "aarch64"),
                             f"Cocktail.26Q4.01.DT.01+B12.{system}.aarch64.{kind}")
        with self.assertRaises(ValueError):
            rel.asset_name(version, "zip", rules(), "unknown")

    def test_rename_dist(self) -> None:
        version = rel.Version(26, 4, 1, "DT", 1, "B12")
        with temp_dir() as tmp:
            dist = Path(tmp)
            (dist / "cocktail_26Q4.01.DT.01_amd64.deb").write_text("deb", encoding="utf-8")
            (dist / "cocktail.rpm").write_text("rpm", encoding="utf-8")
            (dist / "linux.tar.gz").write_text("tar", encoding="utf-8")
            renamed = rel.rename_dist(dist, version, rules(), ["deb", "rpm", "tar.gz"])
            names = sorted(path.name for path in renamed)
            self.assertEqual(
                names,
                [
                    "Cocktail.26Q4.01.DT.01+B12.Linux.x86_64.deb",
                    "Cocktail.26Q4.01.DT.01+B12.Linux.x86_64.rpm",
                    "Cocktail.26Q4.01.DT.01+B12.Linux.x86_64.tar.gz",
                ],
            )


def make_version_root(root: Path) -> None:
    """最小的版本源夹具：Cargo.toml、Cargo.lock、admin/package*.json。"""
    (root / "Cargo.toml").write_text(
        """[workspace]
members = ["crates/cocktail-control", "crates/cocktail-unit"]

[workspace.package]
version = "26.4.11-DP"
edition = "2024"

[workspace.dependencies]
serde = { version = "1.0", features = ["derive"] }
""",
        encoding="utf-8",
    )
    (root / "Cargo.lock").write_text(
        """version = 4

[[package]]
name = "cocktail-control"
version = "26.4.11-DP"
dependencies = [
 "serde",
]

[[package]]
name = "cocktail-unit"
version = "26.4.11-DP"

[[package]]
name = "serde"
version = "1.0.228"
source = "registry+https://github.com/rust-lang/crates.io-index"
""",
        encoding="utf-8",
    )
    admin = root / "admin"
    admin.mkdir()
    (admin / "package.json").write_text(
        """{
  "name": "cocktail-admin",
  "private": true,
  "version": "26.4.11-DP",
  "license": "Apache-2.0"
}
""",
        encoding="utf-8",
    )
    (admin / "package-lock.json").write_text(
        """{
  "name": "cocktail-admin",
  "version": "26.4.11-DP",
  "lockfileVersion": 3,
  "packages": {
    "": {
      "name": "cocktail-admin",
      "version": "26.4.11-DP"
    },
    "node_modules/react": {
      "version": "19.2.8"
    }
  }
}
""",
        encoding="utf-8",
    )


class SetVersionTests(unittest.TestCase):
    def test_to_semver_keeps_stage_and_minor(self) -> None:
        version = rel.parse_version("26Q4.08.AT-D.01")
        self.assertEqual(rel.to_semver(version), "26.4.8-AT-D-01")
        self.assertEqual(rel.to_semver(version, "B1842"), "26.4.8-AT-D-01+B1842")
        dp = rel.parse_version("26Q4.11.DP.01")
        self.assertEqual(rel.to_semver(dp), "26.4.11-DP-01")

    def test_set_version_updates_all_version_sources(self) -> None:
        with temp_dir() as tmp:
            root = Path(tmp)
            make_version_root(root)
            rel.set_version(root, rel.parse_version("26Q4.08.AT-D.01"), "B1842")
            semver = "26.4.8-AT-D-01+B1842"

            cargo = (root / "Cargo.toml").read_text(encoding="utf-8")
            self.assertIn(f'version = "{semver}"', cargo)
            self.assertIn('serde = { version = "1.0"', cargo)

            lock = (root / "Cargo.lock").read_text(encoding="utf-8")
            self.assertIn(
                f'name = "cocktail-control"\nversion = "{semver}"', lock
            )
            self.assertIn(f'name = "cocktail-unit"\nversion = "{semver}"', lock)
            self.assertIn('name = "serde"\nversion = "1.0.228"', lock)

            admin = root / "admin"
            package = json.loads((admin / "package.json").read_text(encoding="utf-8"))
            self.assertEqual(package["version"], semver)
            package_lock = json.loads(
                (admin / "package-lock.json").read_text(encoding="utf-8")
            )
            self.assertEqual(package_lock["version"], semver)
            self.assertEqual(package_lock["packages"][""]["version"], semver)
            self.assertEqual(package_lock["packages"]["node_modules/react"]["version"], "19.2.8")

    def test_set_version_cli_outputs_semver(self) -> None:
        with temp_dir() as tmp:
            root = Path(tmp)
            make_version_root(root)
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                code = rel.main(
                    [
                        "set-version",
                        "--version",
                        "26Q4.08.AT-D.01",
                        "--build",
                        "1842",
                        "--root",
                        str(root),
                    ]
                )
            self.assertEqual(code, 0)
            self.assertIn("set-version: 26.4.8-AT-D-01+B1842", stdout.getvalue())
            cargo = (root / "Cargo.toml").read_text(encoding="utf-8")
            self.assertIn('version = "26.4.8-AT-D-01+B1842"', cargo)


class ReleaseNotesTests(unittest.TestCase):
    def run_atd_plan(
        self, root: Path, *extra: str
    ) -> tuple[int, str, str]:
        stdout, stderr = io.StringIO(), io.StringIO()
        argv = [
            "plan",
            "--mode",
            "manual",
            "--stage",
            "AT-D",
            "--bump",
            "major",
            "--minor",
            "01",
            "--build-id",
            "1842",
            "--now",
            "2026-12-17T00:00:00Z",
            "--fixture",
            str(FIXTURES / "at-d-manual.json"),
            "--root",
            str(root),
            *extra,
        ]
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = rel.main(argv)
        return code, stdout.getvalue(), stderr.getvalue()

    def test_validate_accepts_contract_and_chinese_aliases(self) -> None:
        rel.validate_release_notes(ATD_NOTES, "notes.md")
        aliases = (
            "# Cocktail Manager 26Q4.08.AT-D.01\n\n"
            "## 变更\n- a\n\n## 已知问题\n- b\n\n## 升级注意\n- c\n"
        )
        rel.validate_release_notes(aliases, "notes.md")

    def test_validate_rejects_missing_headings(self) -> None:
        with self.assertRaisesRegex(ValueError, "Known issues"):
            rel.validate_release_notes(
                "# Cocktail Manager 26Q4.08.AT-D.01\n\n## Changes\n- a\n\n## Upgrade notes\n- c\n",
                "notes.md",
            )
        with self.assertRaisesRegex(ValueError, "一级标题"):
            rel.validate_release_notes("## Changes\n- a\n", "notes.md")
        with self.assertRaisesRegex(ValueError, "一级标题"):
            rel.validate_release_notes("", "notes.md")
        with self.assertRaisesRegex(ValueError, "Changes"):
            rel.validate_release_notes(
                "# Cocktail Manager 26Q4.08.AT-D.01\n\n## Known issues\n- b\n\n## Upgrade notes\n- c\n",
                "notes.md",
            )

    def test_atd_manual_plan_uses_checked_in_notes(self) -> None:
        with temp_dir() as tmp:
            root = Path(tmp)
            notes = root / "docs" / "releases" / "26Q4.08.AT-D.01.md"
            notes.parent.mkdir(parents=True)
            notes.write_text(ATD_NOTES, encoding="utf-8")
            output = root / "dist" / "notes.md"
            code, stdout, stderr = self.run_atd_plan(root, "--notes-file", str(output))
            self.assertEqual(code, 0, stderr)
            payload = json.loads(stdout)
            self.assertEqual(payload["version"], "26Q4.08.AT-D.01")
            self.assertEqual(payload["full"], "26Q4.08.AT-D.01+B1842")
            self.assertEqual(payload["tag"], "v26Q4.08.AT-D.01")
            self.assertEqual(payload["build"], "B1842")
            self.assertEqual(payload["prerelease"], "true")
            self.assertEqual(payload["title"], "Cocktail Manager 26Q4.08.AT-D.01")
            self.assertEqual(payload["notes_source"], "docs/releases/26Q4.08.AT-D.01.md")
            self.assertEqual(output.read_text(encoding="utf-8"), ATD_NOTES)

    def test_non_dt_plan_without_notes_fails(self) -> None:
        with temp_dir() as tmp:
            code, stdout, stderr = self.run_atd_plan(Path(tmp))
            self.assertEqual(code, 1)
            self.assertEqual(stdout, "")
            self.assertIn("docs/releases/26Q4.08.AT-D.01.md", stderr)
            self.assertIn("AT-D", stderr)

    def test_non_dt_plan_with_incomplete_notes_fails(self) -> None:
        with temp_dir() as tmp:
            root = Path(tmp)
            notes = root / "docs" / "releases" / "26Q4.08.AT-D.01.md"
            notes.parent.mkdir(parents=True)
            notes.write_text(
                "# Cocktail Manager 26Q4.08.AT-D.01\n\n## Changes\n- a\n\n## Upgrade notes\n- c\n",
                encoding="utf-8",
            )
            code, _, stderr = self.run_atd_plan(root)
            self.assertEqual(code, 1)
            self.assertIn("Known issues", stderr)
            self.assertIn("docs/releases/26Q4.08.AT-D.01.md", stderr)

    def test_auto_dt_without_notes_keeps_generated_notes(self) -> None:
        with temp_dir() as tmp:
            root = Path(tmp)
            fixture = root / "auto.json"
            fixture.write_text(
                json.dumps(
                    {
                        "since": None,
                        "tags": [
                            {
                                "name": "v26Q4.07.DT.01",
                                "committed_at": "2026-12-01T00:00:00Z",
                            }
                        ],
                        "prs": [
                            {
                                "number": 101,
                                "title": "fix control",
                                "merged_at": "2026-12-02T00:00:00Z",
                                "labels": [],
                                "files": ["crates/cocktail-control/src/lib.rs"],
                            },
                            {
                                "number": 102,
                                "title": "fix admin",
                                "merged_at": "2026-12-03T00:00:00Z",
                                "labels": [],
                                "files": ["admin/src/App.tsx"],
                            },
                        ],
                    }
                ),
                encoding="utf-8",
            )
            output = root / "dist" / "notes.md"
            stdout, stderr = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                code = rel.main(
                    [
                        "plan",
                        "--mode",
                        "auto",
                        "--build-id",
                        "1842",
                        "--now",
                        "2026-12-17T00:00:00Z",
                        "--fixture",
                        str(fixture),
                        "--root",
                        str(root),
                        "--notes-file",
                        str(output),
                    ]
                )
            self.assertEqual(code, 0, stderr.getvalue())
            payload = json.loads(stdout.getvalue())
            self.assertEqual(payload["release"], "true")
            self.assertEqual(payload["version"], "26Q4.08.DT.01")
            self.assertEqual(payload["tag"], "v26Q4.08.DT.01")
            self.assertEqual(payload["notes_source"], "generated")
            body = output.read_text(encoding="utf-8")
            self.assertIn("版本 `26Q4.08.DT.01`", body)
            self.assertIn("#101", body)
            self.assertIn("#102", body)

    def test_dt_uses_checked_in_notes_when_present(self) -> None:
        decision = rel.Decision(True, "人工发布 DT", rel.Version(26, 4, 8, "DT", 1, "B1842"))
        with temp_dir() as tmp:
            root = Path(tmp)
            notes = root / "docs" / "releases" / "26Q4.08.DT.01.md"
            notes.parent.mkdir(parents=True)
            notes.write_text(
                ATD_NOTES.replace("26Q4.08.AT-D.01", "26Q4.08.DT.01"), encoding="utf-8"
            )
            body, source = rel.resolve_release_notes(decision, rules(), "abc123", root)
            self.assertEqual(source, "docs/releases/26Q4.08.DT.01.md")
            self.assertTrue(body.startswith("# Cocktail Manager 26Q4.08.DT.01"))


if __name__ == "__main__":
    unittest.main()
