#!/usr/bin/env python3
"""Actualiza Stem en un Mac de la versión 0.0.1 a la del paquete, como lo haría una persona.

Uso: test_mac_update.py CARPETA/Stem.app [SPARKLE] (con openpyxl y cryptography)
Usa una clave de usar y tirar y sirve la lista desde el propio Mac. Sin SPARKLE, se actualiza desde
GitHub, con la clave de verdad: es para lo ya publicado. Pone Stem en /Applications.
"""
import base64
import os
import pathlib
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
import openpyxl

SOURCE = pathlib.Path(sys.argv[1]).resolve()
SPARKLE = pathlib.Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else None
HERE = pathlib.Path(__file__).resolve().parent
APP = pathlib.Path("/Applications/Stem.app")
ID, SITE = "io.github.frandavid100.stem", "http://localhost:8123"
work = pathlib.Path(tempfile.mkdtemp(prefix="actualizar-")).resolve()
site = work / "sitio"
site.mkdir()
failed = False


def run(*command, **options):
    done = subprocess.run([str(c) for c in command], capture_output=True, text=True, **options)
    if done.returncode:
        print(f"{command[0]}: {done.stderr.strip()}", flush=True)
    return done.stdout.strip()


def result(what, good, detail=""):
    global failed
    failed |= not good
    print(f"{what}: {'bien' if good else 'MAL'} {detail}", flush=True)


def capture(name):
    if os.environ.get("SHOW_IMAGES"):
        shot = work / f"{name}.png"
        run("screencapture", "-x", shot)
        data = base64.b64encode(shot.read_bytes()).decode()
        print(f"::group::image {name}.png", *(data[i:i + 4000] for i in range(0, len(data), 4000)), "::endgroup::", sep="\n", flush=True)


def running():
    found = run("ps", "-axo", "pid=,comm=").splitlines()
    return [int(line.split(None, 1)[0]) for line in found if line.strip().endswith("/Stem.app/Contents/MacOS/stem")]


def version():
    return plistlib.loads((APP / "Contents/Info.plist").read_bytes())["CFBundleShortVersionString"]


def wait(what, seconds=60):
    end = time.time() + seconds
    while time.time() < end:
        if found := what():
            return found
        time.sleep(1)
    return None


def events(text):
    return run("osascript", "-e", f'tell application "System Events" to {text}')


def process():
    return f"(first process whose unix id is {running()[0]})"


def buttons():
    """Los de todas las ventanas de Sparkle; las de GTK no enseñan los suyos."""
    return run("osascript", "-e", f'''tell application "System Events" to tell {process()}
        set found to ""
        repeat with w in windows
            repeat with b in (buttons of w)
                try
                    set found to found & (name of b) & "|"
                end try
            end repeat
        end repeat
        return found
    end tell''') if running() else ""


def click(name):
    if not wait(lambda: name in buttons().split("|")):
        result(f"botón «{name}»", False, buttons())
        capture("sin-boton")
        return
    run("osascript", "-e", f'''tell application "System Events" to tell {process()}
        repeat with w in windows
            if exists button "{name}" of w then
                click button "{name}" of w
                return
            end if
        end repeat
    end tell''')


def prepare(folder, change):
    """Una copia del paquete para la prueba, con otra lista y otra clave."""
    app = work / folder / "Stem.app"
    run("ditto", SOURCE, app)
    file = app / "Contents/Info.plist"
    about = plistlib.loads(file.read_bytes())
    if SPARKLE:
        about |= {"SUFeedURL": f"{SITE}/appcast.xml", "SUPublicEDKey": public, "NSAppTransportSecurity": {"NSAllowsLocalNetworking": True}}
    about |= change
    file.write_bytes(plistlib.dumps(about))
    run("codesign", "--force", "--sign", "-", app)
    return app, about["CFBundleShortVersionString"]


private = Ed25519PrivateKey.generate()
raw = serialization.Encoding.Raw
secret = base64.b64encode(private.private_bytes(raw, serialization.PrivateFormat.Raw, serialization.NoEncryption())).decode()
public = base64.b64encode(private.public_key().public_bytes(raw, serialization.PublicFormat.Raw)).decode()
old, _ = prepare("vieja", {"CFBundleVersion": "1", "CFBundleShortVersionString": "0.0.1"})
new, latest = prepare("nueva", {})
if SPARKLE:
    package = site / "Stem.zip"
    run("ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", new, package)
    print(run(sys.executable, HERE / "appcast.py", package, f"{SITE}/Stem.zip", SPARKLE, site / "appcast.xml", env=os.environ | {"SPARKLE_KEY": secret}))
if APP.exists():
    sys.exit("Ya hay un Stem en Aplicaciones")
run("ditto", old, APP)
book = work / "a.xlsx"
made = openpyxl.Workbook()
made.active["A1"] = "uno"
made.save(book)
# Como administrador, macOS no pregunta por la red local.
server = subprocess.Popen(["sudo", sys.executable, "-m", "http.server", "8123", "--bind", "127.0.0.1", "--directory", str(site)],
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
run("defaults", "write", ID, "SUHasLaunchedBefore", "-bool", "true")
# También para cuando la abra Sparkle. Sin gráfica, OpenGL la dejaría más de 10 s sin dibujar.
run("launchctl", "setenv", "GSK_RENDERER", "cairo")
run("defaults", "write", ID, "AppleLanguages", "-array", "es-ES")


def settled():
    """Como si acabara de buscar: así no busca sola al abrirse."""
    now = time.strftime("%Y-%m-%d %H:%M:%S +0000", time.gmtime())
    run("defaults", "write", ID, "SULastCheckTime", "-date", now)


def launch():
    global corner
    # `open` pasa el idioma de esta sesión; el Finder no, y Stem pregunta a macOS.
    run("open", "-a", APP, book, env={k: v for k, v in os.environ.items() if not k.startswith(("LANG", "LC_"))})
    wait(running)
    time.sleep(12)
    events(f"set frontmost of {process()} to true")
    time.sleep(1)
    # Ahora, que un menú abierto cuenta como otra ventana.
    corner = [int(n) for n in events(f"get position of window 1 of {process()}").split(",")]


def close():
    for pid in running():
        os.kill(pid, 9)
    time.sleep(2)


def click_at(x, y):
    """Desde la esquina de la ventana de Stem."""
    left, top = corner
    move = f'''ObjC.import("CoreGraphics");
        const p = $.CGPointMake({left + x}, {top + y});
        for (const kind of [5, 1, 2]) {{ $.CGEventPost(0, $.CGEventCreateMouseEvent($(), kind, p, 0)); delay(0.1); }}'''
    run("osascript", "-l", "JavaScript", "-e", move)
    time.sleep(1.5)


def saved():
    return openpyxl.load_workbook(book).active["A1"].value


MENU, CHECK, AUTOMATIC = (190, 24), (155, 291), (155, 324)
try:
    settled()
    launch()
    click_at(*MENU)
    capture("menu")
    click_at(*AUTOMATIC)
    result("quitar la búsqueda automática", run("defaults", "read", ID, "SUEnableAutomaticChecks") == "0")
    click_at(*MENU)
    capture("menu-quitada")
    click_at(*AUTOMATIC)
    result("volver a ponerla", run("defaults", "read", ID, "SUEnableAutomaticChecks") == "1")
    close()

    run("defaults", "delete", ID, "SULastCheckTime")
    launch()
    result("avisa sola", bool(wait(lambda: "Instalar actualización" in buttons())), buttons())
    time.sleep(4)
    capture("aviso")
    close()

    # Desde el menú, con una celda sin guardar.
    settled()
    launch()
    before = running()
    events('keystroke "7"')
    time.sleep(1)
    events("key code 36")
    time.sleep(1)
    click_at(*MENU)
    click_at(*CHECK)
    click("Instalar actualización")
    click("Instalar y volver a abrir")
    time.sleep(6)
    capture("pregunta")
    result("pregunta antes de cerrar", running() == before and version() == "0.0.1" and saved() == "uno")
    events("key code 53")
    time.sleep(3)
    capture("cancelada")
    result("cancelar", running() == before and version() == "0.0.1")
    # Al salir y guardar, se instala y vuelve a abrirse.
    events(f"set frontmost of {process()} to true")
    events('keystroke "q" using {command down}')
    time.sleep(3)
    events("key code 36")
    result("se instala", bool(wait(lambda: version() == latest)), version())
    result("se guarda lo pendiente", saved() == 7, saved())
    opened = wait(lambda: running() and running() != before)
    time.sleep(8)
    capture("actualizada")
    result("se vuelve a abrir", bool(opened), running())
    print(run("codesign", "--verify", "--deep", "--strict", "-vv", APP))
    result("la firma vale", subprocess.run(["codesign", "--verify", "--deep", "--strict", APP]).returncode == 0)
finally:
    close()
    subprocess.run(["sudo", "kill", str(server.pid)])
sys.exit(failed)
