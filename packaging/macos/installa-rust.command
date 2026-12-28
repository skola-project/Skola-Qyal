#!/usr/bin/env bash
# Skola Qyal — installa Rust (rustup) su macOS
set -euo pipefail

cd "$(dirname "$0")"

if [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1090
  . "$HOME/.cargo/env"
fi

if command -v cargo >/dev/null 2>&1; then
  echo "✓ Rust è già installato: $(cargo --version)"
  exit 0
fi

if command -v xcode-select >/dev/null 2>&1 && ! xcode-select -p >/dev/null 2>&1; then
  echo "→ Installo Xcode Command Line Tools (servono per il linker)…"
  xcode-select --install || true
  echo "Completa l'installazione delle Command Line Tools, poi rilancia: ./installa-rust.command"
  exit 1
fi

echo "→ Installo Rust con rustup (toolchain stabile)…"
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal

if [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1090
  . "$HOME/.cargo/env"
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "✗ Rust installato ma cargo non è nel PATH. Riapri Terminale e riprova." >&2
  exit 1
fi

echo "✓ Rust installato: $(cargo --version)"
echo "Ora esegui ./install.command per compilare e installare Skola Qyal."
