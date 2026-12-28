#!/usr/bin/env bash
# Skola Qyal — installer per macOS (compila il sorgente incluso con Rust)
set -euo pipefail

cd "$(dirname "$0")"

if [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1090
  . "$HOME/.cargo/env"
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "✗ Rust/Cargo non trovato."
  echo "  Esegui prima ./installa-rust.command (oppure leggi README.txt)."
  echo "  In alternativa installa Rust da https://rustup.rs (oppure: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh)"
  echo "  Riapri il terminale e lancia di nuovo: ./install.command"
  exit 1
fi

echo "→ Compilazione di Skola Qyal (release)…"
if ! cargo build --release --locked; then
  cargo build --release
fi

BIN="target/release/skola-qyal"
if [ ! -f "$BIN" ]; then
  echo "✗ Compilazione non riuscita: $BIN non trovato." >&2
  exit 1
fi

PREFIX="${SKOLA_QYAL_PREFIX:-$HOME/.local/bin}"
mkdir -p "$PREFIX"
install -m 755 "$BIN" "$PREFIX/skola-qyal"

# Rimuove l'eventuale quarantena di Gatekeeper dal binario appena compilato.
if command -v xattr >/dev/null 2>&1; then
  xattr -d com.apple.quarantine "$PREFIX/skola-qyal" 2>/dev/null || true
fi

echo "✓ Skola Qyal installato in $PREFIX/skola-qyal"

case ":$PATH:" in
  *":$PREFIX:"*)
    ;;
  *)
    echo
    echo "La cartella $PREFIX non è nel PATH. Aggiungi questa riga al tuo ~/.zshrc:"
    echo "  export PATH=\"$PREFIX:\$PATH\""
    echo "Poi riapri il terminale."
    ;;
esac

echo "Verifica l'installazione con: skola-qyal doctor"
echo "Per iniziare: skola-qyal"
