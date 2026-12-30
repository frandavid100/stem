#!/usr/bin/env bash
# Abre un libro con el Stem ya instalado como Flatpak, escribe una fórmula, guarda y comprueba el
# archivo. Deja capturas en la carpeta indicada y una copia pequeña de cada una en el registro
# (líneas SHOT), para quien puede leer el registro pero no descargar los archivos.
set -euo pipefail
shots=$(mkdir -p "${1:?Uso: flatpak-smoke.sh CARPETA}" && realpath "$1")
export ID=io.github.frandavid100.stem SHOTS=$shots BOOK=$HOME/Bookshop.xlsx
cp "$(dirname "$0")/../docs/screenshots/bookshop.xlsx" "$BOOK"
flatpak info "$ID"
# Una sesión anterior puede dejar montado su portal de documentos, y entonces la siguiente no arranca.
fusermount3 -uz "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/doc" 2>/dev/null || true
cat > "$shots/session.sh" <<'S'
set -e
openbox 2>/dev/null & sleep 1
flatpak run --file-forwarding --env=GSK_RENDERER=cairo "$ID" @@u "file://$BOOK" @@ >"$SHOTS/stem.log" 2>&1 &
for i in $(seq 60); do sleep 1; w=$(xdotool search --name Bookshop | tail -1) || true; test -z "$w" || break; done
test -n "$w" || { import -window root "$SHOTS/failed.png"; exit 1; }
sleep 4
eval "$(xdotool getwindowgeometry --shell "$w")"
at() { xdotool mousemove $((X + $1)) $((Y + $2)) click 1; sleep 1.5; }
shot() { xdotool mousemove 1390 990; sleep 1; import -window root "$SHOTS/$1.png"; }
shot open
at 305 750; shot menu; xdotool key Escape; sleep 1
at 214 22; shot app-menu; xdotool key Escape; sleep 1
at 720 362; xdotool type --delay 80 '=2+3'; xdotool key Return; sleep 1; xdotool key ctrl+s; sleep 4
shot saved
flatpak run --command=fc-list "$ID" : family | sort -u >"$SHOTS/fonts.txt"
flatpak kill "$ID"
S
xvfb-run -a -s '-screen 0 1400x1000x24' dbus-run-session -- bash "$shots/session.sh" || failed=1
cat "$shots/stem.log"
for image in "$shots"/*.png; do
  convert "$image" -colors 48 png8:"$shots/small"
  echo "SHOT $(basename "$image") $(base64 -w0 "$shots/small")"
done
rm "$shots/small"
test -z "${failed:-}"
unzip -p "$BOOK" xl/worksheets/sheet1.xml | grep -o '<f>2+3</f>'
# Stem cuenta con estas letras para los anchos y el PDF.
cat "$shots/fonts.txt"
for font in Carlito Caladea "Liberation Sans"; do grep -q "$font" "$shots/fonts.txt" || { echo "Falta $font" >&2; exit 1; }; done
