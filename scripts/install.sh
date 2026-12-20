#!/bin/sh
set -eu

install_cocktail() {
    if ! python3 -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2>/dev/null; then
        echo 'Cocktail requires Python 3.11+ on PATH as python3.' >&2
        exit 1
    fi

    # With sh -s, $0 identifies the shell. Never run a working-directory install.py.
    case "$0" in
        */install.sh|install.sh)
            script_dir=$(CDPATH= cd "$(dirname "$0")" && pwd)
            if [ -f "$script_dir/install.py" ]; then
                exec python3 "$script_dir/install.py" "$@"
            fi
            ;;
    esac

    tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/cocktail-bootstrap.XXXXXXXX")
    trap 'rm -f "$tmp_dir/install.py" "$tmp_dir/sign-components.mjs"; rmdir "$tmp_dir"' EXIT
    trap 'exit 1' HUP INT TERM
    url=https://raw.githubusercontent.com/CocktailMC/Cocktail/main/scripts/install.py
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --max-time 90 -o "$tmp_dir/install.py" "$url"
    test -s "$tmp_dir/install.py"
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --max-time 90 -o "$tmp_dir/sign-components.mjs" "${url%/*}/sign-components.mjs"
    test -s "$tmp_dir/sign-components.mjs"
    # sh -s reads the script from stdin. Give the wizard its own terminal input.
    if [ -t 1 ] && [ ! -t 0 ] && ( : </dev/tty ) 2>/dev/null; then
        python3 "$tmp_dir/install.py" "$@" </dev/tty
    else
        python3 "$tmp_dir/install.py" "$@"
    fi
}

install_cocktail "$@"
