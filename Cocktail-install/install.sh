#!/bin/sh
# Pinned to the Linux ARM64 preview and its x86_64 compatibility archive.
set -eu
umask 077

case "$#:${1-}" in
    0:|1:--tui) mode=tui ;;
    1:--auto) mode=auto ;;
    1:--no-start) mode=no-start ;;
    *) echo 'Usage: sh install.sh [--tui | --auto | --no-start]' >&2; exit 2 ;;
esac

release=v26Q4.10.DT.01-arm64
case "$(uname -s)/$(uname -m)" in
    Linux/aarch64|Linux/arm64)
        installer="$release/Cocktail.install.Linux.aarch64"
        installer_sha=c4a9dc6a11a37845c9ae485003dd53c3eb7a11d17ded543ff6400709cbcd1b90
        package="$release/Cocktail.26Q4.10.DT.01%2BB50603379276.Linux.aarch64.tar.gz"
        package_sha=2ffcfb932bd44f2e36a493ffaff2b19197a3befe9e9db440a4a881b5b511bf04
        dest=${COCKTAIL_INSTALL_DIR:-"$HOME/Cocktail-arm64-preview"}
        ;;
    Linux/x86_64|Linux/amd64)
        # The preview carries the original B66 tarball signed for installer r4.
        installer=v26Q4.09.BT-D.02/Cocktail-install-r4
        installer_sha=ba7953d91f6cdd6e64c4ded47b6e36ac22c4dbd7149585df397303b96f7c958c
        package="$release/Cocktail.26Q4.09.BT-D.02%2BB66.Linux.x86_64.tar.gz"
        package_sha=f3ff631eae65b707f4576784f3820b3628f7a8b2c9575935256ab7de7e47bbdd
        dest=${COCKTAIL_INSTALL_DIR:-"$HOME/.local/opt/cocktail"}
        ;;
    *) echo 'Cocktail requires Linux on ARM64 or x86_64.' >&2; exit 1 ;;
esac
case "$dest" in /*) ;; *) echo 'COCKTAIL_INSTALL_DIR must be an absolute path.' >&2; exit 1 ;; esac
if [ "$mode" = tui ]; then
    if ! [ -t 0 ] || ! [ -t 1 ]; then
        echo 'The Go installer needs an interactive terminal. Download the script to a file and run sh on it.' >&2
        exit 1
    fi
elif [ -e "$dest/app" ] || [ -L "$dest/app" ]; then
    echo "Existing installation at $dest/app. Nothing was replaced." >&2
    exit 1
fi

run_installer() (
    tmp=$(mktemp -d)
    trap 'rm -f "$tmp/installer" "$tmp/bundle.tar.gz"; rmdir "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    fetch() {
        url="https://github.com/CocktailMC/Cocktail/releases/download/$1"
        printf 'Downloading %s\n' "${1##*/}" >&2
        for source in "https://gitee.com/cocktailmc/cocktail-panel/releases/download/$1" \
                      "https://v4.gh-proxy.org/$url" "https://gh-proxy.com/$url" "$url"; do
            if [ "${COCKTAIL_GH_PROXY:-1}" = 0 ] && [ "$source" != "$url" ]; then continue; fi
            if curl --proto '=https' --proto-redir '=https' --connect-timeout 12 --max-time 300 -fsSL "$source" -o "$tmp/$2"; then
                (cd "$tmp" && printf '%s  %s\n' "$3" "$2" | sha256sum -c -) || exit 1
                return 0
            fi
        done
        echo "Download failed: $url" >&2
        exit 1
    }
    fetch "$installer" installer "$installer_sha"
    chmod 700 "$tmp/installer"
    if [ "$mode" = tui ]; then
        "$tmp/installer" --tui --install-dir "$dest"
        exit 0
    fi
    fetch "$package" bundle.tar.gz "$package_sha"
    "$tmp/installer" install --yes --install-dir "$dest" --archive "$tmp/bundle.tar.gz" --sha256 "$package_sha"
)
run_installer
if [ "$mode" = auto ]; then
    exec sh "$dest/app/start-cocktail.sh"
fi
