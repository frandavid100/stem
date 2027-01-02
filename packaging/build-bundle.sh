#!/usr/bin/env bash
# Paquete Flatpak de prueba a partir del ejecutable ya compilado y probado. Como el de Leaf, usa
# el entorno de GNOME 51; aquí no hace falta tenerlo instalado, porque nada se compila dentro.
#
#   packaging/build-bundle.sh [--test] [EJECUTABLE] [CARPETA]
#
# Con --test hace «Stem Prueba», que se instala junto al publicado: tiene su propio identificador, y por
# eso sus propios ajustes y copias de recuperación. No se adjunta a ninguna versión.
set -euo pipefail
cd "$(dirname "$0")/.."
published=io.github.frandavid100.stem
id=$published name=Stem branch=alpha
if [ "${1:-}" = --test ]; then
  shift
  id=$published.Devel name=Stem-test branch=test
fi
binary=${1:-target/release/stem}
out=${2:-dist}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Las versiones anteriores a esta comprobación, que `arm64.yml` también puede empaquetar, no la traen.
[ ! -f tools/release_versions.py ] || python3 tools/release_versions.py --check
arch=$(uname -m)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app=$work/app
if [ "$id" != "$published" ] && ! grep -aqF "$id" "$binary"; then
  echo "Este ejecutable es anterior al paquete de prueba: Flatpak no le daría su nombre en el bus." >&2
  exit 1
fi
mkdir -p "$app/files" "$app/var" "$out"
cat > "$app/metadata" <<META
[Application]
name=$id
runtime=org.gnome.Platform/$arch/51
sdk=org.gnome.Platform/$arch/51
META
install -Dm0755 "$binary" "$app/files/bin/stem"
install -Dm0644 data/$published.desktop "$app/files/share/applications/$id.desktop"
install -Dm0644 data/$published.metainfo.xml "$app/files/share/metainfo/$id.metainfo.xml"
install -Dm0644 LICENSE "$app/files/share/licenses/$id/LICENSE"
# The workflow for ARM packages other versions with this script: not all of them carry dictionaries.
if [ -d data/dictionaries ]; then
  install -Dm0644 -t "$app/files/share/licenses/$id/dictionaries" data/dictionaries/*.md data/dictionaries/README*
fi
mkdir -p "$app/files/share/icons"
cp -R data/icons/hicolor "$app/files/share/icons/"
if [ "$id" != "$published" ]; then
  share=$app/files/share
  # Sin tipos de archivo no puede quedar como la aplicación predeterminada; sigue saliendo en «Abrir con».
  sed -i -e "s/^Icon=.*/Icon=$id/" -e 's/^Name=Stem$/Name=Stem Test\nName[es]=Stem Prueba/' -e '/^MimeType=/d' "$share/applications/$id.desktop"
  sed -i -e "s|<id>$published</id>|<id>$id</id>|" -e "s|$published.desktop|$id.desktop|" \
    -e 's|^  <name>Stem</name>|  <name>Stem Test</name>\n  <name xml:lang="es">Stem Prueba</name>|' "$share/metainfo/$id.metainfo.xml"
  grep -Fxq 'Name[es]=Stem Prueba' "$share/applications/$id.desktop"
  grep -Fq '>Stem Prueba</name>' "$share/metainfo/$id.metainfo.xml"
  test "$(grep -c "$id" "$share/metainfo/$id.metainfo.xml")" = 2
  icons=$share/icons/hicolor
  rm "$icons/scalable/apps/$published.svg"
  cp "data/icons/devel/$id.svg" "$icons/scalable/apps/"
  mv "$icons/symbolic/apps/$published-symbolic.svg" "$icons/symbolic/apps/$id-symbolic.svg"
fi
flatpak build-finish --command=stem --filesystem=xdg-templates:ro --share=ipc --socket=wayland --socket=fallback-x11 --device=dri "$app"
flatpak build-export "$work/repo" "$app" "$branch"
flatpak build-bundle --arch="$arch" --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo "$work/repo" "$out/$name-$version-$arch.flatpak" "$id" "$branch"
echo "$out/$name-$version-$arch.flatpak"
