#!/usr/bin/env bash
# Assembla i pacchetti scaricabili in ../downloads/ a partire dalla release compilata.
# Uso: ./packaging/build_zips.sh   (dalla cartella skola-qyal/)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SITE="$(cd "$ROOT/.." && pwd)"
DIST="$SITE/downloads"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

BIN="$ROOT/target/release/skola-qyal"
if [ ! -f "$BIN" ]; then
  echo "✗ Manca $BIN: esegui prima 'cargo build --release'." >&2
  exit 1
fi

mkdir -p "$DIST"

# ---------- Linux: binario precompilato + installer ----------
L="$STAGE/skola-qyal-linux"
mkdir -p "$L"
cp "$BIN" "$L/skola-qyal"
chmod +x "$L/skola-qyal"
cp "$ROOT/packaging/linux/install.sh" "$L/install.sh"
chmod +x "$L/install.sh"
cp "$ROOT/README.md" "$L/README.md"
cp "$SITE/LICENSE" "$L/LICENSE"

# ---------- macOS: sorgente + installer ----------
M="$STAGE/skola-qyal-macos"
mkdir -p "$M"
cp "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" "$ROOT/README.md" "$M/"
cp -R "$ROOT/src" "$M/src"
cp "$ROOT/packaging/macos/install.command" "$M/install.command"
chmod +x "$M/install.command"
cp "$ROOT/packaging/macos/installa-rust.command" "$M/installa-rust.command"
chmod +x "$M/installa-rust.command"
cp "$ROOT/packaging/macos/README.txt" "$M/README.txt"
cp "$SITE/LICENSE" "$M/LICENSE"

# ---------- Windows: sorgente + installer ----------
W="$STAGE/skola-qyal-windows"
mkdir -p "$W"
cp "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" "$ROOT/README.md" "$W/"
cp -R "$ROOT/src" "$W/src"
cp "$ROOT/packaging/windows/Install.ps1" "$W/Install.ps1"
cp "$ROOT/packaging/windows/install.bat" "$W/install.bat"
cp "$ROOT/packaging/windows/installa-rust.ps1" "$W/installa-rust.ps1"
cp "$ROOT/packaging/windows/installa-rust.bat" "$W/installa-rust.bat"
cp "$ROOT/packaging/windows/README.txt" "$W/README.txt"
cp "$SITE/LICENSE" "$W/LICENSE"

rm -f "$DIST/skola-qyal-linux.zip" "$DIST/skola-qyal-macos.zip" "$DIST/skola-qyal-windows.zip"
( cd "$STAGE" && zip -q -r -X "$DIST/skola-qyal-linux.zip" skola-qyal-linux )
( cd "$STAGE" && zip -q -r -X "$DIST/skola-qyal-macos.zip" skola-qyal-macos )
( cd "$STAGE" && zip -q -r -X "$DIST/skola-qyal-windows.zip" skola-qyal-windows )

echo "✓ Pacchetti creati in $DIST:"
ls -lh "$DIST"/skola-qyal-*.zip
echo
echo "SHA-256:"
( cd "$DIST" && sha256sum skola-qyal-linux.zip skola-qyal-macos.zip skola-qyal-windows.zip )
