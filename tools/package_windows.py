#!/usr/bin/env python3
"""Monta la carpeta de Stem para Windows, con GTK y todo lo que necesita, y la guarda en un ZIP.

Se ejecuta en MSYS2 UCRT64, después de `cargo build --release`. Sigue a la de Leaf."""
from pathlib import Path
import json
import os
import re
import shutil
import subprocess
import tomllib
import zipfile

import licenses

ROOT = Path(__file__).resolve().parents[1]


def run(*args):
    return subprocess.check_output(args, text=True, encoding='utf-8')


def main():
    prefix = Path(run('cygpath', '-m', os.environ['MINGW_PREFIX']).strip())
    version = tomllib.loads((ROOT / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
    version += '-windows.' + str(int((ROOT / 'packaging/windows/sequence.txt').read_text()))
    output = ROOT / 'dist/windows'
    shutil.rmtree(output, ignore_errors=True)
    package = output / f'Stem-{version}-x86_64'
    (package / 'bin').mkdir(parents=True)
    shutil.copy2(ROOT / 'target/release/stem.exe', package / 'bin/stem.exe')
    for relative in ['share/glib-2.0/schemas', 'share/icons/Adwaita', 'share/icons/hicolor',
                     'lib/gdk-pixbuf-2.0']:
        if (prefix / relative).exists():
            shutil.copytree(prefix / relative, package / relative, dirs_exist_ok=True)
    # Los textos de GTK, solo en los idiomas de Stem.
    for name in ['gtk40', 'libadwaita', 'glib20']:
        for source in (prefix / 'share/locale').glob(f'es/LC_MESSAGES/{name}.mo'):
            to = package / 'share/locale/es/LC_MESSAGES'
            to.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, to)
    shutil.copytree(ROOT / 'data/icons', package / 'share/icons', dirs_exist_ok=True)
    # El índice de MSYS2 no conoce los iconos de Stem, y GTK le hace caso si es más nuevo que la carpeta.
    (package / 'share/icons/hicolor/icon-theme.cache').unlink(missing_ok=True)

    # La lista de GdkPixbuf lleva las rutas de MSYS2; sin ellas, las busca junto al programa.
    for cache in (package / 'lib/gdk-pixbuf-2.0').rglob('loaders.cache'):
        text = cache.read_text(encoding='utf-8')
        for root in [str(prefix).replace('\\', '/') + '/', str(prefix).replace('/', '\\').replace('\\', '\\\\') + '\\\\']:
            text = re.sub(re.escape(root), '', text, flags=re.I)
        cache.write_text(text, encoding='utf-8')

    available = {p.name.lower(): p for p in (prefix / 'bin').glob('*.dll')}
    system = Path(os.environ['SYSTEMROOT']) / 'System32'
    queue, visited, used = [package / 'bin/stem.exe', *package.rglob('*.dll')], set(), []
    while queue:
        binary = queue.pop()
        if binary in visited:
            continue
        visited.add(binary)
        for name in re.findall(r'DLL Name:\s*(\S+)', run('objdump', '-p', str(binary))):
            source = available.get(name.lower())
            if source:
                destination = package / 'bin' / source.name
                if not destination.exists():
                    shutil.copy2(source, destination)
                    used.append(source)
                    queue.append(destination)
            elif not name.lower().startswith(('api-ms-win-', 'ext-ms-win-')) and not (system / name).exists():
                raise RuntimeError(f'Unresolved DLL {name}, required by {binary.name}')

    licenses.collect('x86_64-pc-windows-gnu', package / 'share/licenses')
    owners = sorted(set(run('pacman', '-Qoq', *(run('cygpath', '-u', str(p)).strip() for p in used)).split())
                    | {'mingw-w64-ucrt-x86_64-adwaita-icon-theme', 'mingw-w64-ucrt-x86_64-librsvg'})
    for owner in owners:
        name = owner.removeprefix('mingw-w64-ucrt-x86_64-')
        source = prefix / 'share/licenses' / name
        if source.is_dir():
            shutil.copytree(source, package / 'share/licenses/runtime' / name, dirs_exist_ok=True)
        else:
            print(f'No license folder in MSYS2 for {owner}')

    accesskit = licenses.accesskit(package / 'bin/libgtk-4-1.dll', package / 'share/licenses')
    revision = os.environ.get('GITHUB_SHA') or run('git', 'rev-parse', 'HEAD').strip()
    manifest = {'version': version, 'source': revision, 'packages': run('pacman', '-Q', *owners).splitlines(),
                'accesskit': accesskit,
                'dlls': sorted(p.name for p in (package / 'bin').glob('*.dll'))}
    (package / 'BUILD.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')
    (package / 'README.txt').write_text(f'''Stem {version} - experimental build for Windows 10 and 11 (x86_64)

Open bin/stem.exe. Nothing else has to be installed.

Nobody has tested this build by hand: it has only passed automatic checks.
Work on copies of important files. It is not signed, so Windows may warn you.
Settings and recovery copies are kept in %LOCALAPPDATA%/stem, also with the ZIP.
To print, Stem opens a PDF in your PDF app, and you print it from there.

Problems: https://github.com/frandavid100/stem/issues
Source:   https://github.com/frandavid100/stem/tree/{revision}
Stem is free software, GPL-3.0-or-later. Licenses: share/licenses.
Versions of the bundled libraries: BUILD.json. Their sources:
https://repo.msys2.org/mingw/sources/ and https://github.com/msys2/MINGW-packages
GTK is built again with AccessKit, for screen readers: see .github/workflows/windows.yml.
''', encoding='utf-8', newline='\r\n')
    (output / 'version.txt').write_text(version, encoding='ascii')
    archive = output / f'{package.name}-portable.zip'
    with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for path in sorted(package.rglob('*')):
            if path.is_file():
                z.write(path, path.relative_to(output))
    print(f'{archive.name}: {archive.stat().st_size} bytes, {len(manifest["dlls"])} DLL')


if __name__ == '__main__':
    main()
