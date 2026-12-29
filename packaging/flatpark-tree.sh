#!/usr/bin/env bash
# Saca del paquete .flatpak ya probado el árbol que instala FlatPark, sin compilar nada.
# La raíz del archivo tiene que quedar en bin/ y share/: Stem busca sus iconos junto al ejecutable.
set -euo pipefail
bundle=$(realpath "${1:?Uso: flatpark-tree.sh Stem-VERSIÓN-x86_64.flatpak [carpeta]}")
out=$(realpath "${2:-dist}")
name=$(basename "$bundle" .flatpak)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
ostree init --repo="$work/repo" --mode=bare-user
ostree --repo="$work/repo" static-delta apply-offline "$bundle"
commit=$(cd "$work/repo/objects" && ls */*.commit | tr -d / | sed 's/\.commit$//')
ostree --repo="$work/repo" checkout --user-mode "$commit" "$work/tree"
test -x "$work/tree/files/bin/stem"
# Fecha, orden y dueño fijos: el mismo paquete da siempre el mismo archivo.
tar -C "$work/tree/files" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
  -cJf "$out/${name%-x86_64}-flatpark-x86_64.tar.xz" bin share
echo "$out/${name%-x86_64}-flatpark-x86_64.tar.xz"
