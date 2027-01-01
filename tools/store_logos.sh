#!/usr/bin/env bash
# Dibuja los logotipos de la Microsoft Store y el icono de Windows a partir del icono de Stem. Necesita
# rsvg-convert, ImageMagick y Python.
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
# El de la ficha, que se sube aparte.
rsvg-convert -w 300 -h 300 "$icon" | convert - -strip PNG32:packaging/microsoft-store/icon-300.png
# stem.ico, con cada tamaño en PNG.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sizes=(16 24 32 48 64 128 256)
for size in "${sizes[@]}"; do
  rsvg-convert -w "$size" -h "$size" -o "$work/$size.png" "$icon"
done
python3 - "$work" packaging/windows/stem.ico "${sizes[@]}" <<'PY'
import struct, sys
from pathlib import Path
work, out, *sizes = sys.argv[1:]
images = [(int(size), (Path(work) / f'{size}.png').read_bytes()) for size in sizes]
at = 6 + 16 * len(images)
head = struct.pack('<HHH', 0, 1, len(images))
for size, data in images:
    head += struct.pack('<BBBBHHII', size % 256, size % 256, 0, 0, 1, 32, len(data), at)
    at += len(data)
Path(out).write_bytes(head + b''.join(data for _, data in images))
PY
