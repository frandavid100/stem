#!/usr/bin/env bash
# Dibuja los logotipos de la Microsoft Store a partir del icono de Stem. Necesita rsvg-convert e ImageMagick.
set -euo pipefail
cd "$(dirname "$0")/.."
icon=data/icons/hicolor/scalable/apps/io.github.frandavid100.stem.svg
to=packaging/microsoft-store/Assets
logo() { # nombre, ancho, alto y tamaño del icono
  rsvg-convert -w "$4" -h "$4" "$icon" | convert - -background none -gravity center -extent "$2x$3" -strip "PNG32:$to/$1.png"
}
for scale in 1 2; do
  logo "Square150x150Logo.scale-${scale}00" $((150 * scale)) $((150 * scale)) $((96 * scale))
  logo "Square44x44Logo.scale-${scale}00" $((44 * scale)) $((44 * scale)) $((44 * scale))
  logo "Wide310x150Logo.scale-${scale}00" $((310 * scale)) $((150 * scale)) $((96 * scale))
  logo "StoreLogo.scale-${scale}00" $((50 * scale)) $((50 * scale)) $((50 * scale))
done
for size in 16 24 32 48 256; do
  for form in '' _altform-unplated _altform-lightunplated; do
    logo "Square44x44Logo.targetsize-$size$form" $size $size $size
  done
done
