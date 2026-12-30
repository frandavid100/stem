#!/usr/bin/env bash
# Prueba el DMG en un Mac sin GTK: idiomas, guardado, recuperación, teclas y abrir desde el Finder.
set -euo pipefail
cd "$(dirname "$0")/../dist/macos"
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
done
if grep -h '/opt/homebrew' "$logs"/*.log; then echo 'It looks for Homebrew files'; exit 1; fi
# Como al hacer doble clic en un libro: el sistema se lo pasa a la aplicación.
book="$logs/libro ñ.xlsx"
cp "$logs/es ñ/"*.xlsx "$book"
open --stdout "$logs/open.log" --stderr "$logs/open.log" -a "$app" "$book"
sleep 8
cat "$logs/open.log" || true
if ! pgrep -x stem; then
  echo 'Stem closed by itself'
  screencapture -x "$logs/opened.png" && sips -Z 1400 "$logs/opened.png" >/dev/null || true
  ps ax | grep -i '[s]tem.app' || true
  for report in ~/Library/Logs/DiagnosticReports/stem*; do echo "$report"; head -c 12000 "$report"; done
  exit 1
fi
screencapture -x "$logs/opened.png" || true
before=$(shasum "$book")
osascript -e 'tell application "System Events"' -e 'keystroke "=6*7"' -e 'key code 36' -e 'delay 1' -e 'keystroke "s" using command down' -e 'end tell' && typed=yes || typed=no
sleep 3
screencapture -x "$logs/typed.png" || true
sips -Z 1400 "$logs/opened.png" "$logs/typed.png" >/dev/null || true
echo "typed=$typed"
if [ $typed = yes ] && [ "$(shasum "$book")" = "$before" ]; then echo 'Typing and Command+S did not change the file'; exit 1; fi
osascript -e 'tell application "Stem" to quit' || true
sleep 3
if pgrep -x stem; then echo 'Stem did not quit'; screencapture -x "$logs/not-closed.png" || true; exit 1; fi
echo MACOS_OK
