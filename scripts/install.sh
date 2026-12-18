#!/bin/sh
# Unix entry point for the cross-platform installer.
set -eu
SCRIPT_DIR=$(CDPATH= cd "$(dirname "$0")" && pwd)
if ! command -v python3 >/dev/null 2>&1; then
    echo 'Python 3.11+ is required. Install python3 using your system package manager.' >&2
    exit 1
fi
exec python3 "$SCRIPT_DIR/install.py" "$@"
