"""Reúne las licencias de todas las bibliotecas de Rust que lleva el ejecutable."""
import json
import re
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def copy(home, to):
    for notice in home.iterdir():
        if not notice.name.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'UNLICENSE')):
            continue
        to.mkdir(parents=True, exist_ok=True)
        if notice.is_dir():
            shutil.copytree(notice, to / notice.name, dirs_exist_ok=True)
        else:
            shutil.copyfile(notice, to / notice.name)


def accesskit(gtk, folder):
    """La versión de AccessKit que lleva ese GTK, con sus licencias en `folder`.

    Sin él, los lectores de pantalla no ven nada de la ventana: no se empaqueta."""
    found = re.search(rb'accesskit_(?:windows|macos|consumer)-[0-9.]+[0-9]', gtk.read_bytes())
    if not found:
        raise SystemExit(f'{gtk} has no AccessKit: screen readers would not see the window')
    shutil.copytree(ROOT / 'packaging/accesskit', folder / 'runtime/accesskit', dirs_exist_ok=True)
    return found[0].decode()


def collect(target, folder):
    """Copia a `folder` la licencia de Stem y las de cada biblioteca para la plataforma `target`."""
    (folder / 'Stem').mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT / 'LICENSE', folder / 'Stem/LICENSE')
    for notice in (ROOT / 'data/dictionaries').iterdir():
        if notice.suffix in ('.md', '.txt'):
            (folder / 'Stem/dictionaries').mkdir(exist_ok=True)
            shutil.copy2(notice, folder / 'Stem/dictionaries' / notice.name)
    data = json.loads(subprocess.check_output(
        ['cargo', 'metadata', '--format-version', '1', '--locked', '--filter-platform', target],
        cwd=ROOT, text=True, encoding='utf-8'))
    index = []
    for package in sorted(data['packages'], key=lambda p: (p['name'], p['version'])):
        if package['name'] == 'stem':
            continue
        name = f"{package['name']}-{package['version']}"
        index.append(f"{name}: {package['license'] or 'see its files'}, {package['repository'] or package['source']}")
        home = Path(package['manifest_path']).parent
        copy(home, folder / 'rust' / name)
        # Las de un repositorio con varias bibliotecas están en su raíz: basta una vez.
        for parent in home.parents if (package['source'] or '').startswith('git+') else []:
            if (parent / '.git').exists():
                copy(parent, folder / 'rust' / package['source'].split('?')[0].split('#')[0].rsplit('/', 1)[-1])
    (folder / 'rust').mkdir(exist_ok=True)
    (folder / 'rust/INDEX.txt').write_text('\n'.join(index) + '\n', encoding='utf-8')
