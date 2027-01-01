#!/usr/bin/env python3
"""Deja las versiones de una ficha de AppStream como hacen falta, o con --check, avisa si no lo están.

AppStream toma 0.1.0-rc.1 por más nueva que 0.1.0, y 0.1.0~rc.1 por más antigua. Las betas y las
candidatas llevan guion, que es como las busca FlatPark, hasta que sale su final; desde entonces, «~»."""
import re
import sys
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OWN = ROOT / 'data/io.github.frandavid100.stem.metainfo.xml'
STAGES = {'alpha': 0, 'beta': 1, 'rc': 2, None: 3}


def order(version):
    """Alfas, betas, candidatas y la final, y después la versión siguiente."""
    found = re.fullmatch(r'(\d+)\.(\d+)\.(\d+)(?:[-~](alpha|beta|rc)\.(\d+))?', version)
    if not found:
        raise SystemExit(f'Unexpected version: {version}')
    major, minor, patch, stage, step = found.groups()
    return int(major), int(minor), int(patch), STAGES[stage], int(step or 0)


def written(text):
    """La ficha con sus versiones bien escritas."""
    versions = re.findall(r'<release\s[^>]*?version="([^"]+)"', text)
    sign = lambda version: '~' if re.split('[-~]', version)[0] in versions else '-'
    return re.sub(r'(<release\s[^>]*?version=")([^"]+)"', lambda m: m[1] + re.sub('[-~]', sign(m[2]), m[2]) + '"', text)


def problems(text, version=None):
    releases = list(ET.fromstring(text).iter('release'))
    versions = [r.get('version') for r in releases]
    if versions != sorted(set(versions), key=order, reverse=True):
        yield 'The releases must be newest first, without repeating any'
    if version and versions[0] != version:
        yield f'The first release must be {version}, not {versions[0]}'
    if text != written(text):
        yield 'Run tools/release_versions.py to write the earlier versions as AppStream needs'
    for release in releases:
        name = release.get('version').replace('~', '-')
        # Sin tipo, AppStream la toma por estable.
        if version and release.get('type', 'stable') != ('development' if '-' in name else 'stable'):
            yield f'{name} has the wrong type'
        if not release.findtext('url', '').strip().endswith(f'/v{name}'):
            yield f'{name} must link to its own page'


def main(options):
    check = '--check' in options
    files = [Path(o) for o in options if o != '--check'] or [OWN]
    for file in files:
        text = file.read_text()
        if not check:
            text = written(text)
            file.write_text(text)
        version = tomllib.loads((ROOT / 'Cargo.toml').read_text())['package']['version'] if file.resolve() == OWN else None
        found = list(problems(text, version))
        if found:
            raise SystemExit('\n'.join(f'{file.name}: {problem}' for problem in found))


if __name__ == '__main__':
    main(sys.argv[1:])
