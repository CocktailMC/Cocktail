import hashlib
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import sync_gitee as mirror


class Download(io.BytesIO):
    def geturl(self):
        return "https://github.com/CocktailMC/Cocktail/releases/download/v1/app"


class MirrorTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.asset = dict(name="Cocktail.1+B2.Linux.aarch64.tar.gz", size=3,
                          digest="sha256:" + hashlib.sha256(b"abc").hexdigest())
        self.release = dict(tag_name="v1", name="Preview", draft=False, body="Test",
                            prerelease=True, assets=[self.asset])

    def test_only_public_refs_no_force_no_local_state(self):
        calls = []

        def fake_git(*args, **kwargs):
            calls.append(args)
            if args[0] == "ls-remote":
                return "\n".join("abc " + r for r in [
                    "refs/heads/main", "refs/heads/codex/strict-component-signing",
                    "refs/heads/backup", "refs/tags/v1", "refs/tags/private"])
            return "abc"

        with patch.object(mirror, "git", fake_git):
            result = mirror.sync_refs(self.root, ssh=True)
        self.assertEqual(set(result), {"refs/heads/main", "refs/heads/codex/strict-component-signing",
                                       "refs/tags/v1"})
        push, = (call for call in calls if "push" in call)
        self.assertFalse(any(s.startswith(("+", "--force", "--mirror", "--delete")) for s in push))
        self.assertIn("git@gitee.com:cocktailmc/cocktail-panel.git", push)
        self.assertIn("refs/heads/main:refs/heads/main", push)

    def test_create_upload_verify_then_repeat(self):
        existing = dict(tag_name="v1", id=42, assets=[])
        with patch.object(mirror, "read_json", side_effect=[self.release, None]), \
                patch.object(mirror, "post", return_value=existing) as post, \
                patch.object(mirror, "urlopen", side_effect=[Download(b"abc"), Download(b"abc")]) as get:
            mirror.sync_release("v1", "abc", self.root)
            self.assertEqual(post.call_args_list[0].args[1]["target_commitish"], "abc")
            self.assertEqual(post.call_args.args[0], "/42/attach_files")
            self.assertIn("1%2BB2", get.call_args.args[0])
            self.assertTrue(get.call_args.args[0].startswith("https://gitee.com/"))
        existing["assets"] = [self.asset]
        with patch.object(mirror, "read_json", side_effect=[self.release, existing]), \
                patch.object(mirror, "post") as post, patch.object(mirror, "urlopen", return_value=Download(b"abc")):
            mirror.sync_release("v1", "abc", self.root)
            post.assert_not_called()

    def test_never_upload_bad_bytes_or_replace_existing_assets(self):
        for assets in ([], [self.asset]):
            existing = dict(tag_name="v1", id=42, assets=assets)
            with patch.object(mirror, "read_json", side_effect=[self.release, existing]), \
                    patch.object(mirror, "post") as post, patch.object(mirror, "urlopen", return_value=Download(b"bad")):
                with self.assertRaisesRegex(RuntimeError, "Digest mismatch"):
                    mirror.sync_release("v1", "abc", self.root)
                post.assert_not_called()

    def test_reject_draft_invalid_tag_or_path(self):
        with self.assertRaises(ValueError):
            mirror.sync_release("../v1", "abc", self.root)
        with patch.object(mirror, "read_json", return_value=dict(self.release, draft=True)):
            with self.assertRaises(ValueError):
                mirror.sync_release("v1", "abc", self.root)
        self.asset["name"] = "../outside"
        with patch.object(mirror, "read_json", side_effect=[self.release, None]):
            with self.assertRaises(ValueError):
                mirror.sync_release("v1", "abc", self.root, dry_run=True)


if __name__ == "__main__":
    unittest.main()
