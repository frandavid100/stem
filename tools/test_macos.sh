#!/usr/bin/env bash
# Prueba el DMG en un Mac sin GTK: idiomas, guardado, recuperación, teclas y abrir desde el Finder.
set -euo pipefail
tools=$(cd "$(dirname "$0")" && pwd)
cd "$tools/../dist/macos"
shasum -a 256 -c SHA256SUMS
if [ -e /opt/homebrew/opt/gtk4 ]; then echo 'GTK is installed here: this would prove nothing'; exit 1; fi
logs=$PWD/logs
mkdir -p "$logs"
volume=$(hdiutil attach -nobrowse -readonly ./*.dmg | sed -n 's|.*\(/Volumes/.*\)|\1|p' | tail -1)
place="$HOME/Aplicaciones ñ"
mkdir -p "$place"
ditto "$volume/Stem.app" "$place/Stem.app"
hdiutil detach "$volume" -quiet
codesign --verify --deep --strict "$place/Stem.app"
app="$place/Stem.app"
for language in en es; do
  if [ $language = es ]; then region=es_ES other='"es-ES","en-US"' expected='español true, región es-ES'; else region=en_US other='"en-US"' expected='español false, región en-US'; fi
  defaults write -g AppleLocale "$region"
  defaults write -g AppleLanguages "($other)"
  folder="$logs/$language ñ"
  mkdir -p "$folder"
  # Sin entorno, como al abrirla desde el Finder.
  env -i HOME="$HOME" TMPDIR="${TMPDIR:-/tmp}" PATH=/usr/bin:/bin STEM_CHECK_PACKAGE="$folder" "$app/Contents/MacOS/stem" > "$logs/$language.log" 2>&1 &
  pid=$!
  for _ in $(seq 120); do kill -0 $pid 2>/dev/null || break; sleep 0.5; done
  if kill -0 $pid 2>/dev/null; then screencapture -x "$logs/$language-stuck.png" || true; cat "$logs/$language.log"; kill $pid; exit 1; fi
  wait $pid || { cat "$logs/$language.log"; exit 1; }
  cat "$logs/$language.log"
  grep -q PAQUETE_BIEN "$logs/$language.log"
  grep -q "$expected" "$logs/$language.log"
  if [ $language = es ]; then paper='papel A4'; else paper='papel Letter'; fi
  grep -q "$paper" "$logs/$language.log" || { echo "Wrong paper in $language"; exit 1; }
done
if grep -h '/opt/homebrew' "$logs"/*.log; then echo 'It looks for Homebrew files'; exit 1; fi
# Como al hacer doble clic en un libro: el sistema se lo pasa a la aplicación. Se prueba con el dibujo
# normal, que en los Mac de GitHub va muy despacio porque no tienen tarjeta gráfica, y con Cairo.
# Espera a que algo de la ventana tenga, para otro programa, un nombre como ese, y lo deja en `found`.
read_screen() {
  local seen=
  for _ in $(seq 20); do
    seen=$(osascript -l JavaScript "$tools/read_screen.js" 2>&1) || true
    found=$(grep -m 1 -E "$2" <<< "$seen") && { echo "$1, screen reader: $(tr '\n' '|' <<< "$seen" | head -c 3000)"; return 0; }
    sleep 1
  done
  echo "$1: a screen reader does not find '$2'. It sees: $seen"
  return 1
}
try_open() {
  local name=$1 book="$logs/libro ñ $1.xlsx"
  shift
  cp "$logs/es ñ/"*.xlsx "$book"
  open "$@" --stdout "$logs/$name.log" --stderr "$logs/$name.log" -a "$app" "$book"
  # Sin tarjeta gráfica, la primera ventana tarda en pintarse.
  if [ "$name" = gpu ]; then sleep 45; else sleep 8; fi
  screencapture -x "$logs/$name-opened.png" || true
  if ! pgrep -x stem; then
    echo 'Stem closed by itself'
    cat "$logs/$name.log"
    for report in ~/Library/Logs/DiagnosticReports/stem*; do echo "$report"; head -c 12000 "$report"; done
    return 1
  fi
  # Con Stem en español, la barra de menús de macOS también.
  local menus
  menus=$(osascript -e 'tell application "System Events" to get name of menu bar items of menu bar 1 of (first process whose name is "stem")')
  echo "Menus: $menus"
  [[ "$menus" == *Ventana* ]] || { echo "$name: the menu bar is not in Spanish"; return 1; }
  local before after
  before=$(shasum "$book")
  # Una a una: GTK reconoce cada tecla por su milisegundo, y de golpe `=6*7` se queda en `=666`.
  osascript -e 'tell application "System Events"' -e 'repeat with letter in characters of "=6*7"' -e 'keystroke letter' -e 'delay 0.2' -e 'end repeat' \
    -e 'key code 36' -e 'delay 1' -e 'key code 19 using option down' -e 'delay 1' -e 'key code 36' -e 'delay 1' \
    -e 'keystroke "s" using command down' -e 'end tell'
  for _ in $(seq 60); do
    sleep 2
    after=$(shasum "$book")
    [ "$before" = "$after" ] || break
  done
  sleep 2
  screencapture -x "$logs/$name-typed.png" || true
  cat "$logs/$name.log"
  if [ "$before" = "$after" ]; then echo "$name: typing and Command+S did not change the file"; sample stem 1 2>/dev/null | head -70; pkill -x stem; sleep 1; return 1; fi
  unzip -p "$book" xl/worksheets/sheet1.xml | grep -q '<f>6\*7</f>' || { echo "$name: the formula is not in the file"; unzip -p "$book" xl/worksheets/sheet1.xml | head -c 3000; return 1; }
  # Lo que dice un lector de pantalla: la celda elegida, también al moverse.
  read_screen "$name" '^A[0-9]+, ' || return 1
  local row=${found%%,*}
  osascript -e 'tell application "System Events" to key code 124'
  read_screen "$name" "^B${row#A}, " || return 1
  # Con otro libro abierto, Comando y 1 abre el formato de número y Mayús, Comando y H reemplaza.
  if [ "$name" = cairo ]; then
    cp "$book" "$logs/otro.xlsx"
    open -a "$app" "$logs/otro.xlsx"
    sleep 4
    osascript -e 'tell application "System Events" to keystroke "1" using command down'
    sleep 2
    screencapture -x "$logs/format.png" || true
    osascript -e 'tell application "System Events" to key code 53'
    sleep 1
    osascript -e 'tell application "System Events" to keystroke "h" using {command down, shift down}'
    sleep 2
    screencapture -x "$logs/replace.png" || true
    osascript -e 'tell application "System Events" to key code 53'
    sleep 1
    # «Acerca de», en el menú de la aplicación: al abrirlo, macOS mira si está activado.
    osascript -e 'tell application "System Events" to tell (first process whose frontmost is true)' \
      -e 'click menu bar item 2 of menu bar 1' -e 'delay 1' \
      -e 'set aboutItem to menu item 1 of menu 1 of menu bar item 2 of menu bar 1' \
      -e 'if not (enabled of aboutItem) then error "About Stem is disabled"' -e 'click aboutItem' -e 'end tell' \
      || { screencapture -x "$logs/about.png"; return 1; }
    sleep 2
    screencapture -x "$logs/about.png" || true
    osascript -e 'tell application "System Events" to key code 53'
    sleep 1
    # Salir desde el Dock («Quit»; el último es «Force Quit») con cambios sin guardar y el Finder delante: tiene que
    # preguntar, recibir el teclado, y al cancelar todo sigue ahí.
    local other
    other=$(shasum "$logs/otro.xlsx")
    osascript -e 'tell application "System Events"' -e 'keystroke "7"' -e 'delay 1' -e 'key code 36' -e 'delay 1' \
      -e 'set frontmost of process "Finder" to true' -e 'delay 2' \
      -e 'tell process "Dock"' -e 'perform action "AXShowMenu" of UI element "Stem" of list 1' -e 'delay 2' \
      -e 'click menu item "Quit" of menu 1 of UI element "Stem" of list 1' -e 'end tell' -e 'end tell' \
      || { screencapture -x "$logs/dock.png"; echo "$name: could not quit from the Dock"; return 1; }
    sleep 5
    screencapture -x "$logs/dock.png" || true
    pgrep -x stem >/dev/null || { echo "$name: quitting from the Dock lost unsaved changes"; return 1; }
    [ "$other" = "$(shasum "$logs/otro.xlsx")" ] || { echo "$name: it saved without asking"; return 1; }
    echo "In front after quitting from the Dock: $(osascript -e 'tell application "System Events" to get name of first process whose frontmost is true')"
    osascript -e 'tell application "System Events"' -e 'key code 53' -e 'delay 1' -e 'keystroke "s" using command down' -e 'end tell'
    sleep 5
    [ "$other" != "$(shasum "$logs/otro.xlsx")" ] || { echo "$name: the change was not there after cancelling"; return 1; }
  fi
  # Opción escribe: con el teclado de Estados Unidos, Opción y 2 es ™, como la arroba en el español.
  unzip -p "$book" 'xl/*.xml' | grep -q '™' || { echo "$name: Option did not write"; return 1; }
  osascript -e 'tell application "Stem" to quit' || true
  for _ in $(seq 30); do pgrep -x stem >/dev/null || break; sleep 1; done
  if pgrep -x stem; then echo "$name: Stem did not quit"; return 1; fi
  echo "$name: opens, writes, saves and quits"
}
try_open gpu
try_open cairo --env GSK_RENDERER=cairo
echo MACOS_OK
