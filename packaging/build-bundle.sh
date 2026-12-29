#!/usr/bin/env bash
# Paquete Flatpak de prueba a partir del ejecutable ya compilado y probado. Como el de Leaf, usa
# el entorno de GNOME 49; aquí no hace falta tenerlo instalado, porque nada se compila dentro.
set -euo pipefail
cd "$(dirname "$0")/.."
id=io.github.frandavid100.stem
binary=${1:-target/release/stem}
out=${2:-dist}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app=$work/app
mkdir -p "$app/files" "$app/var" "$out"
cat > "$app/metadata" <<META
[Application]
name=$id
runtime=org.gnome.Platform/$arch/49
sdk=org.gnome.Platform/$arch/49
META
install -Dm0755 "$binary" "$app/files/bin/stem"
install -Dm0644 data/$id.desktop "$app/files/share/applications/$id.desktop"
install -Dm0644 data/$id.metainfo.xml "$app/files/share/metainfo/$id.metainfo.xml"
install -Dm0644 LICENSE "$app/files/share/licenses/$id/LICENSE"
mkdir -p "$app/files/share/icons"
cp -R data/icons/hicolor "$app/files/share/icons/"
flatpak build-finish --command=stem --filesystem=xdg-templates:ro --share=ipc --socket=wayland --socket=fallback-x11 --device=dri "$app"
flatpak build-export "$work/repo" "$app" alpha
flatpak build-bundle --arch="$arch" --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo "$work/repo" "$out/Stem-$version-$arch.flatpak" "$id" alpha
echo "$out/Stem-$version-$arch.flatpak"
