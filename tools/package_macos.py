#!/usr/bin/env python3
"""Monta Stem.app para los Mac con chip de Apple, con GTK dentro, y la guarda en un DMG y un ZIP.

Uso: package_macos.py SPARKLE, la carpeta de Sparkle descomprimido (`tools/get_sparkle.sh`).

Se ejecuta en un Mac con el GTK de Homebrew, después de `cargo build --release`. Lo que la
aplicación necesita saber de su sitio lo pone `src/system.rs` al arrancar."""
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import time
import tomllib

import licenses

ROOT = Path(__file__).resolve().parents[1]
ID = 'io.github.frandavid100.stem'
DIST = ROOT / 'dist/macos'
APP = DIST / 'Stem.app'
CONTENTS = APP / 'Contents'
SHARE = CONTENTS / 'Resources/share'
LIB = CONTENTS / 'Resources/lib'
# Quien tenga Stem en Mac busca ahí las versiones nuevas, firmadas con la clave que hace pareja con
# esta. Van dentro de cada versión publicada: cambiarlas la deja sin actualizaciones.
FEED = 'https://raw.githubusercontent.com/frandavid100/stem/actualizaciones-mac/appcast.xml'
KEY = 'yPbq8Z/1lcfP+GQBulDl+UwSvy8qnQtYLPZCrmrwybg='
KINDS = {
    'Excel workbook': (['xlsx', 'xltx'], ['org.openxmlformats.spreadsheetml.sheet', 'org.openxmlformats.spreadsheetml.template']),
    'Excel workbook with macros': (['xlsm', 'xltm'], ['org.openxmlformats.spreadsheetml.sheet.macroenabled', 'org.openxmlformats.spreadsheetml.template.macroenabled']),
    'Older Excel workbook': (['xls', 'xlsb'], ['com.microsoft.excel.xls', 'com.microsoft.excel.sheet.binary.macroenabled']),
    'OpenDocument spreadsheet': (['ods', 'ots'], ['org.oasis-open.opendocument.spreadsheet', 'org.oasis-open.opendocument.spreadsheet-template']),
    'Text table': (['csv', 'tsv'], ['public.comma-separated-values-text', 'public.tab-separated-values-text']),
}


def build_number(version, sequence):
    """El número que compara Sparkle, que crece en cada versión: 0.1.0-beta.2, paquete 1 → 100.1002.1.

    Los de antes de Sparkle eran más pequeños: el de alpha.9 es 9.1."""
    major, minor, patch, stage, step = re.fullmatch(r'(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)\.(\d+))?', version).groups()
    if int(minor) > 99 or int(patch) > 99 or int(step or 0) > 999:
        raise SystemExit(f'{version} needs another build number')
    stages = {'alpha': 0, 'beta': 1000, 'rc': 2000, None: 9000}
    return f'{int(major) * 10000 + int(minor) * 100 + int(patch)}.{stages[stage] + int(step or 0)}.{sequence}'


def add_sparkle(source, notices):
    """Lo que hace falta para actualizarse, sin los servicios de las aplicaciones con sandbox ni las cabeceras."""
    sparkle = CONTENTS / 'Frameworks/Sparkle.framework'
    shutil.copytree(source / 'Sparkle.framework', sparkle, symlinks=True)
    for name in ('XPCServices', 'Headers', 'PrivateHeaders', 'Modules'):
        (sparkle / name).unlink(missing_ok=True)
        shutil.rmtree(sparkle / 'Versions/B' / name, ignore_errors=True)
    (notices / 'runtime/sparkle').mkdir(parents=True)
    shutil.copy(source / 'LICENSE', notices / 'runtime/sparkle')
    # En el orden en que se firman: de dentro afuera.
    return [sparkle / 'Versions/B/Autoupdate', sparkle / 'Versions/B/Updater.app', sparkle]


def run(*args, **options):
    print('+', *args, flush=True)
    return subprocess.run([str(a) for a in args], check=True, **options)


def output(*args):
    return subprocess.check_output([str(a) for a in args], text=True)


def brew(name):
    return Path(output('brew', '--prefix', name).strip())


def linked(part):
    """Las bibliotecas que pide un archivo, sin contar su propio nombre."""
    own = output('otool', '-D', part).splitlines()[1:]
    return [line.split(' (')[0].strip() for line in output('otool', '-L', part).splitlines()[1:] if line.split(' (')[0].strip() not in own]


def gather(parts, folder, homebrew):
    """Copia a `folder` las bibliotecas de Homebrew que hacen falta y las busca siempre allí."""
    queue, origin = list(parts), {}
    while queue:
        part = queue.pop()
        changes = []
        for name in linked(part):
            if name.startswith(('/usr/lib/', '/System/')):
                continue
            base = Path(name).name
            # `@rpath` y `@loader_path` cuelgan de la carpeta de quien la pide, o de la general.
            places = [Path(name)] if name.startswith('/') else [origin.get(part, homebrew / 'lib/x').parent / base, homebrew / 'lib' / base]
            source = next((p.resolve() for p in places if p.exists()), None)
            if not source:
                raise SystemExit(f'{part.name} needs {name}, and it is nowhere')
            to = folder / base
            if not to.exists():
                shutil.copy(source, to)
                to.chmod(0o755)
                origin[to] = source
                queue.append(to)
            changes += ['-change', name, f'@executable_path/../Frameworks/{base}']
        own = ['-id', f'@executable_path/../Frameworks/{part.name}'] if part.parent == folder else []
        if changes or own:
            subprocess.run(['install_name_tool', *changes, *own, str(part)], check=True, stderr=subprocess.DEVNULL)


def main():
    version = tomllib.loads((ROOT / 'Cargo.toml').read_text())['package']['version']
    sequence = int((ROOT / 'packaging/macos/sequence.txt').read_text())
    minimum = output('sw_vers', '-productVersion').split('.')[0] + '.0'
    full = f'{version}-macos.{sequence}'
    revision = os.environ.get('GITHUB_SHA') or output('git', 'rev-parse', 'HEAD').strip()
    shutil.rmtree(DIST, ignore_errors=True)
    for folder in (CONTENTS / 'MacOS', CONTENTS / 'Frameworks', SHARE, LIB):
        folder.mkdir(parents=True)
    binary = CONTENTS / 'MacOS/stem'
    shutil.copy2(ROOT / 'target/release/stem', binary)

    icons = DIST / 'Stem.iconset'
    icons.mkdir()
    for points in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            name = f'icon_{points}x{points}{"@2x" if scale == 2 else ""}.png'
            run('rsvg-convert', '-w', points * scale, '-h', points * scale, '-o', icons / name,
                ROOT / f'data/icons/hicolor/scalable/apps/{ID}.svg')
    run('iconutil', '-c', 'icns', '-o', CONTENTS / 'Resources/Stem.icns', icons)
    shutil.rmtree(icons)
    # macOS elige el idioma de sus propios diálogos entre los que dice tener la aplicación.
    for language in ('en', 'es'):
        (CONTENTS / f'Resources/{language}.lproj').mkdir()
    with (CONTENTS / 'Info.plist').open('wb') as file:
        plistlib.dump({
            'CFBundleName': 'Stem',
            'CFBundleDisplayName': 'Stem',
            'CFBundleIdentifier': ID,
            'CFBundleExecutable': 'stem',
            'CFBundleIconFile': 'Stem',
            'CFBundlePackageType': 'APPL',
            'CFBundleShortVersionString': version,
            'CFBundleVersion': build_number(version, sequence),
            'CFBundleDevelopmentRegion': 'en',
            'CFBundleLocalizations': ['en', 'es'],
            'LSMinimumSystemVersion': minimum,
            'LSApplicationCategoryType': 'public.app-category.productivity',
            'NSHighResolutionCapable': True,
            'SUFeedURL': FEED,
            'SUPublicEDKey': KEY,
            'SUEnableAutomaticChecks': True,
            'SUVerifyUpdateBeforeExtraction': True,
            'SURequireSignedFeed': True,
            'NSHumanReadableCopyright': 'David Prieto. GPL-3.0-or-later',
            # Sale en «Abrir con», pero no se queda con ningún tipo de archivo.
            'CFBundleDocumentTypes': [{
                'CFBundleTypeName': name, 'CFBundleTypeRole': 'Editor', 'LSHandlerRank': 'Alternate',
                'CFBundleTypeExtensions': extensions, 'LSItemContentTypes': types,
            } for name, (extensions, types) in KINDS.items()],
        }, file)

    shutil.copytree(ROOT / 'data/icons', SHARE / 'icons')
    for name, folder in (('adwaita-icon-theme', 'icons/Adwaita'), ('hicolor-icon-theme', 'icons/hicolor'), ('shared-mime-info', 'mime')):
        shutil.copytree(brew(name) / 'share' / folder, SHARE / folder, dirs_exist_ok=True)
    schemas = SHARE / 'glib-2.0/schemas'
    schemas.mkdir(parents=True)
    for name in ('gtk4', 'libadwaita', 'glib'):
        for schema in (brew(name) / 'share/glib-2.0/schemas').glob('*.xml'):
            shutil.copy(schema, schemas)
        for texts in (brew(name) / 'share/locale/es/LC_MESSAGES').glob('*.mo'):
            to = SHARE / 'locale/es/LC_MESSAGES'
            to.mkdir(parents=True, exist_ok=True)
            shutil.copy(texts, to)
    run('glib-compile-schemas', schemas)

    # Los lectores de imágenes, entre ellos el de SVG, que es el de los iconos. Su lista se saca
    # antes de cambiarles las rutas: después ya no funcionan fuera de la aplicación.
    loaders = LIB / 'gdk-pixbuf/loaders'
    loaders.mkdir(parents=True)
    homebrew = Path(output('brew', '--prefix').strip())
    for loader in (homebrew / 'lib/gdk-pixbuf-2.0/2.10.0/loaders').iterdir():
        if loader.suffix in ('.so', '.dylib'):
            shutil.copy(loader.resolve(), loaders / loader.name)
    plugins = sorted(loaders.iterdir())
    if not any('svg' in p.name for p in plugins):
        raise SystemExit('The SVG image loader is missing')
    listed = output('gdk-pixbuf-query-loaders', *plugins)
    (LIB / 'gdk-pixbuf/loaders.cache.in').write_text(listed.replace(str(loaders), '@LOADERS@'))

    gather([binary, *plugins], CONTENTS / 'Frameworks', homebrew)
    libraries = sorted((CONTENTS / 'Frameworks').iterdir())
    for part in [binary, *plugins, *libraries]:
        bad = [name for name in linked(part) if not name.startswith(('@executable_path/', '/usr/lib/', '/System/'))]
        if bad:
            raise SystemExit(f'{part.name} still needs {bad}')

    notices = SHARE / 'licenses'
    licenses.collect('aarch64-apple-darwin', notices)
    for formula in output('brew', 'list', '--formula').split():
        for file in brew(formula).resolve().iterdir():
            if file.is_file() and file.name.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'NOTICE')):
                to = notices / 'runtime' / formula
                to.mkdir(parents=True, exist_ok=True)
                shutil.copy(file, to)
    accesskit = licenses.accesskit(CONTENTS / 'Frameworks/libgtk-4.1.dylib', notices)
    sparkle = add_sparkle(Path(sys.argv[1]).resolve(), notices)
    build = {'version': full, 'source': revision, 'architecture': 'arm64', 'macos_minimum': minimum,
             'signing': 'ad hoc, not notarized', 'accesskit': accesskit, 'libraries': [p.name for p in libraries],
             'homebrew': output('brew', 'list', '--versions').splitlines()}
    (CONTENTS / 'Resources/BUILD.json').write_text(json.dumps(build, indent=2) + '\n')

    for part in [*libraries, *plugins, *sparkle, APP]:
        run('codesign', '--force', '--sign', '-', part)
    run('codesign', '--verify', '--deep', '--strict', APP)

    name = f'Stem-{full}-arm64'
    run('ditto', '-c', '-k', '--sequesterRsrc', '--keepParent', APP, DIST / f'{name}.zip')
    # En la imagen va también la carpeta Aplicaciones, para arrastrar Stem a ella.
    image = DIST / 'image'
    image.mkdir()
    run('ditto', APP, image / 'Stem.app')
    (image / 'Applications').symlink_to('/Applications')
    # En los Mac de GitHub, a veces otro programa aún mira el disco recién montado: «Resource busy».
    for attempt in range(5):
        try:
            run('hdiutil', 'create', '-volname', 'Stem', '-srcfolder', image, '-ov', '-format', 'UDZO', DIST / f'{name}.dmg')
            break
        except subprocess.CalledProcessError:
            if attempt == 4:
                raise
            time.sleep(10)
    shutil.rmtree(image)
    sums = [f'{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n' for p in sorted(DIST.glob(f'{name}.*'))]
    (DIST / 'SHA256SUMS').write_text(''.join(sums))
    (DIST / 'version.txt').write_text(full)
    print(''.join(sums), len(libraries), 'libraries')


if __name__ == '__main__':
    main()
