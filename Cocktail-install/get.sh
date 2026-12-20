#!/bin/sh
set -eu
case "$(uname -s)/$(uname -m)" in
    Linux/x86_64|Linux/amd64) arch=x86_64 ;;
    Linux/aarch64|Linux/arm64) arch=aarch64 ;;
    *) echo 'Cocktail-install requires Linux x86_64 or aarch64.' >&2; exit 1 ;;
esac
tag=${COCKTAIL_RELEASE_TAG:?Set COCKTAIL_RELEASE_TAG to a signed release tag}
expected=${COCKTAIL_INSTALLER_SHA256:?Set COCKTAIL_INSTALLER_SHA256 from a trusted source}
case "$tag" in *[!a-zA-Z0-9.+-]*|'') exit 1 ;; esac
case "$expected" in *[!a-fA-F0-9]*|'') exit 1 ;; esac
[ "${#expected}" = 64 ] || exit 1
url="https://github.com/CocktailMC/Cocktail/releases/download/$tag/Cocktail.install.Linux.$arch"
tmp=$(mktemp -d)
trap 'rm -f "$tmp/Cocktail-install"; rmdir "$tmp"' EXIT
fetch_installer() {
    curl --proto '=https' --proto-redir '=https' --connect-timeout 12 --max-time "$2" -fsSL "$1" -o "$tmp/Cocktail-install"
}
if [ "${COCKTAIL_GH_PROXY:-1}" = 0 ]; then
    fetch_installer "$url" 180
elif ! fetch_installer "https://gitee.com/cocktailmc/cocktail-panel/releases/download/$tag/Cocktail.install.Linux.$arch" 60 &&
     ! fetch_installer "https://gh-proxy.com/$url" 60; then
    echo 'Mirrors unavailable, retrying GitHub directly.' >&2
    fetch_installer "$url" 180
fi
printf '%s  %s\n' "$expected" "$tmp/Cocktail-install" | sha256sum -c - >&2
chmod 700 "$tmp/Cocktail-install"
"$tmp/Cocktail-install" "$@"
