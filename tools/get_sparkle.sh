#!/usr/bin/env bash
# Deja en la carpeta indicada Sparkle, con el que Stem se actualiza en Mac, y sus herramientas.
set -euo pipefail
version=2.11.2
file=$(mktemp)
curl -fsSL -o "$file" "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz"
echo "5bf1bedbee125ed4de7fa2499969976ba5bd8e2a5bd0c2e3a6ad8757178ac528  $file" | shasum -a 256 -c -
mkdir -p "$1"
tar -xJf "$file" -C "$1"
