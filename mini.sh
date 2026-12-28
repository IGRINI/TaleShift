#!/bin/bash
set -euo pipefail

if [[ $(uname -s) != Darwin ]]; then
    echo "TaleShift Mini requires macOS for this launcher." >&2
    exit 1
fi
if [[ $# -gt 1 || ( $# -eq 1 && $1 != --build-only ) ]]; then
    echo "Usage: ./mini.sh [--build-only]" >&2
    exit 2
fi

cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
if [[ $CARGO_TARGET_DIR != /* ]]; then
    CARGO_TARGET_DIR="$PWD/$CARGO_TARGET_DIR"
fi
app="$CARGO_TARGET_DIR/fast/bundle/macos/TaleShift Mini.app"

if [[ $# -eq 1 || ! -x "$app/Contents/MacOS/gml-mini" ]]; then
    cd crates/gml-mini
    cli=(cargo tauri)
    if command -v tauri >/dev/null; then
        cli=(tauri)
    fi
    APPLE_SIGNING_IDENTITY=- "${cli[@]}" build --ci --bundles app -- --locked --profile fast
    codesign --verify --strict "$app"
fi

if [[ $# -eq 0 ]]; then
    open "$app"
fi
