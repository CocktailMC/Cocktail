#!/usr/bin/env bash
set -euo pipefail
export PATH="${HOME}/.cargo/bin:/usr/bin:/bin:${PATH}"
SRC=/mnt/d/Cocktail
BUILD="${HOME}/cocktail-linux-build"
export CARGO_TARGET_DIR="${HOME}/cocktail-linux-target"
mkdir -p "${BUILD}" "${CARGO_TARGET_DIR}"
echo "host=$(uname -m) rustc=$(rustc -V) cargo=$(command -v cargo)"
echo "syncing sources to ${BUILD}"
if command -v rsync >/dev/null 2>&1; then
  rsync -a --delete \
    --exclude target/ \
    --exclude admin/node_modules/ \
    --exclude admin/dist/ \
    --exclude data/ \
    --exclude .git/ \
    --exclude dist/ \
    "${SRC}/" "${BUILD}/"
else
  tar -C "${SRC}" --exclude=target --exclude=admin/node_modules --exclude=admin/dist --exclude=data --exclude=.git --exclude=dist -cf - . \
    | tar -C "${BUILD}" -xf -
fi
cd "${BUILD}"
echo "building in $(pwd) target=${CARGO_TARGET_DIR}"
private_key="${COCKTAIL_SIGNING_KEY_FILE:?set COCKTAIL_SIGNING_KEY_FILE}"
unset COCKTAIL_SIGNING_KEY_FILE COCKTAIL_SIGNING_KEY_PEM
cargo build --locked --release -p cocktail-control -p cocktail-init --bins
(cd admin && npm ci && npm run build)
OUT="${SRC}/dist/linux-x64"
mkdir -p "${SRC}/dist"
mkdir "${OUT}"
for role in control agent init runtime; do
  install -m 755 "${CARGO_TARGET_DIR}/release/cocktail-$role" "${OUT}/"
done
cp -R admin/dist "${OUT}/web"
COCKTAIL_SIGNING_KEY_FILE="$private_key" node scripts/sign-components.mjs bundle "${OUT}"
