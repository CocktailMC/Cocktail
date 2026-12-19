#!/bin/sh
set -eu
if [ "$(uname -s)/$(uname -m)" != Linux/x86_64 ]; then
    echo 'Cocktail-install requires Linux x86_64.' >&2
    exit 1
fi
url=https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.08.AT.01/Cocktail-install-r2
expected=bef2fa26d867af7873a53b14c3babbd4b8e738d6ee6eda87cd5796969b31c72b
tmp=$(mktemp -d)
trap 'rm -f "$tmp/Cocktail-install"; rmdir "$tmp"' EXIT
curl --proto '=https' --proto-redir '=https' -fsSL "$url" -o "$tmp/Cocktail-install"
printf '%s  %s\n' "$expected" "$tmp/Cocktail-install" | sha256sum -c - >&2
chmod 700 "$tmp/Cocktail-install"
"$tmp/Cocktail-install" "$@"
