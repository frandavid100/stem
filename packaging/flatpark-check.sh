#!/usr/bin/env bash
# Construye e instala el paquete de FlatPark con un archivo local, todavía sin publicar.
# Usa la arquitectura de esta máquina. Necesita flatpak-builder, Node y los repositorios de Flathub.
set -euo pipefail
archive=$(realpath "${1:?Uso: flatpark-check.sh Stem-VERSIÓN-flatpark-ARQUITECTURA.tar.xz}")
here=$(cd "$(dirname "$0")" && pwd)
id=io.github.frandavid100.stem
work=$HOME/flatpark-check
rm -rf "$work"; mkdir -p "$work"
git clone -q --depth 1 https://github.com/flatpark/flatpark "$work/flatpark"
app=$work/flatpark/registry/$id
rm -rf "$app"; cp -R "$here/flatpark" "$app"
appstreamcli validate --no-net "$app/$id.metainfo.xml"
(cd "$work/flatpark" && npm ci --silent --prefix site && node scripts/audit-descriptor.mjs "registry/$id/flatpark.yml")
python3 -m http.server 8099 --bind 127.0.0.1 --directory "$(dirname "$archive")" >/dev/null 2>&1 &
trap "kill $!" EXIT
sleep 1
python3 - "$app/$id.yml" "$archive" "$(uname -m)" <<'P'
import hashlib, pathlib, re, sys
manifest, archive, arch = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3]
data = archive.read_bytes()
source = f"""# BEGIN MANAGED EXTRA-DATA
      - type: extra-data
        filename: stem-app.tar.xz
        only-arches: [{arch}]
        url: http://127.0.0.1:8099/{archive.name}
        sha256: {hashlib.sha256(data).hexdigest()}
        size: {len(data)}
      # END MANAGED EXTRA-DATA"""
text, found = re.subn(r"# BEGIN MANAGED EXTRA-DATA.*?# END MANAGED EXTRA-DATA", lambda _: source, manifest.read_text(), flags=re.S)
assert found == 1
manifest.write_text(text)
P
cd "$work"
flatpak-builder --user --disable-rofiles-fuse --repo=repo --force-clean build "$app/$id.yml"
flatpak --user remote-add --if-not-exists --no-gpg-verify stem-check "file://$work/repo"
flatpak --user install -y --noninteractive --reinstall stem-check "$id"
