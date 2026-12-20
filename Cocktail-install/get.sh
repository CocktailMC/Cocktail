#!/bin/sh
set -eu
if [ "$(uname -s)/$(uname -m)" != Linux/x86_64 ]; then
    echo 'Cocktail-install requires Linux x86_64.' >&2
    exit 1
fi
url=https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.09.BT-D.02/Cocktail-install-r4
expected=ba7953d91f6cdd6e64c4ded47b6e36ac22c4dbd7149585df397303b96f7c958c
tmp=$(mktemp -d)
trap 'rm -f "$tmp/Cocktail-install"; rmdir "$tmp"' EXIT
curl --proto '=https' --proto-redir '=https' -fsSL "$url" -o "$tmp/Cocktail-install"
printf '%s  %s\n' "$expected" "$tmp/Cocktail-install" | sha256sum -c - >&2
chmod 700 "$tmp/Cocktail-install"
"$tmp/Cocktail-install" "$@"
