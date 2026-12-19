#!/bin/sh
set -eu
if [ "$(uname -s)/$(uname -m)" != Linux/x86_64 ]; then
    echo 'Cocktail-install requires Linux x86_64.' >&2
    exit 1
fi
url=https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.08.AT.01/Cocktail-install
expected=94098141d5eda37815e0d15ba33363df0143847a3df8b531166ad744d666542a
tmp=$(mktemp -d)
trap 'rm -f "$tmp/Cocktail-install"; rmdir "$tmp"' EXIT
curl --proto '=https' --proto-redir '=https' -fsSL "$url" -o "$tmp/Cocktail-install"
printf '%s  %s\n' "$expected" "$tmp/Cocktail-install" | sha256sum -c - >&2
chmod 700 "$tmp/Cocktail-install"
"$tmp/Cocktail-install" "$@"
