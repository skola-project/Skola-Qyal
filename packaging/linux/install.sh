#!/usr/bin/env bash
# Skola Qyal — installer per Linux (pacchetto con binario precompilato x86_64)
set -euo pipefail

cd "$(dirname "$0")"

BIN="skola-qyal"
if [ ! -f "$BIN" ]; then
  echo "✗ Binario '$BIN' non trovato nella cartella del pacchetto." >&2
  exit 1
fi
chmod +x "$BIN"

PREFIX="${SKOLA_QYAL_PREFIX:-$HOME/.local/bin}"
mkdir -p "$PREFIX"
install -m 755 "$BIN" "$PREFIX/skola-qyal"

echo "✓ Skola Qyal installato in $PREFIX/skola-qyal"

case ":$PATH:" in
  *":$PREFIX:"*)
    ;;
  *)
    echo
    echo "La cartella $PREFIX non è nel PATH. Aggiungi questa riga al tuo ~/.bashrc o ~/.zshrc:"
    echo "  export PATH=\"$PREFIX:\$PATH\""
    echo "Poi riapri il terminale."
    ;;
esac

echo "Verifica l'installazione con: skola-qyal doctor"
echo "Per iniziare: skola-qyal"
