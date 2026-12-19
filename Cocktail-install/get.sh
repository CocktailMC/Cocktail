#!/bin/sh
set -eu
if [ "$(uname -s)/$(uname -m)" != Linux/x86_64 ]; then
    echo 'Cocktail-install requires Linux x86_64.' >&2
    exit 1
fi
url=https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.08.AT.01/Cocktail-install-r3
expected=1df8df84d0a321760f0fc6353a54bb969d3457df9d249fc0f389ccd0bfc916b7
tmp=$(mktemp -d)
trap 'rm -f "$tmp/Cocktail-install"; rmdir "$tmp"' EXIT
curl --proto '=https' --proto-redir '=https' -fsSL "$url" -o "$tmp/Cocktail-install"
printf '%s  %s\n' "$expected" "$tmp/Cocktail-install" | sha256sum -c - >&2
chmod 700 "$tmp/Cocktail-install"
"$tmp/Cocktail-install" "$@"
