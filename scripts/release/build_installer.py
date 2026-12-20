"""Build the matching installer and exercise the signed archive on its native runner."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arch", required=True, choices=["x86_64", "aarch64"])
    args = parser.parse_args()
    system, extension, archive_type = ("Windows", ".exe", "zip") if os.name == "nt" else ("Linux", "", "tar.gz")
    dist = ROOT / "dist"
    archive, = dist.glob(f"Cocktail.*.{system}.{args.arch}.{archive_type}")
    installer = dist / f"Cocktail.install.{system}.{args.arch}{extension}"
    env = os.environ.copy()
    key = env["COCKTAIL_SIGNING_PUBLIC_KEY"]
    if not re.fullmatch("[a-f0-9]{64}", key):
        raise ValueError("Invalid signing public key")
    for name in ("COCKTAIL_SIGNING_KEY_FILE", "COCKTAIL_SIGNING_KEY_PEM"):
        env.pop(name, None)
    env.update(CGO_ENABLED="0", GOOS=system.lower(), GOARCH={"aarch64": "arm64", "x86_64": "amd64"}[args.arch])
    subprocess.run(["go", "build", "-trimpath", "-buildvcs=false", "-ldflags",
                    f"-s -w -X main.signingPublicKey={key}", "-o", installer, "."],
                   cwd=ROOT / "Cocktail-install", env=env, check=True)
    subprocess.run(["node", "scripts/sign-components.mjs", "installer", installer], cwd=ROOT, check=True)
    with archive.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    with tempfile.TemporaryDirectory(prefix="cocktail-smoke-") as tmp:
        install = Path(tmp) / "portable"
        subprocess.run([installer, "install", "--yes", "--archive", archive, "--sha256", digest,
                        "--install-dir", install], cwd=tmp, env=env, check=True)
        for role in ("control", "init", "agent", "runtime"):
            binary = install / "app" / f"cocktail-{role}{extension}"
            subprocess.run([binary, "--verify-components"], cwd=tmp, env=env, check=True)


if __name__ == "__main__":
    main()
