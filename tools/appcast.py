#!/usr/bin/env python3
"""Escribe y firma la lista de versiones que lee Stem en Mac. Solo lleva la última.

Uso: appcast.py STEM.zip DIRECCIÓN SPARKLE LISTA.xml
DIRECCIÓN es de donde se descargará ese ZIP. La clave privada llega en SPARKLE_KEY y no se escribe en
ningún sitio. Solo funciona en un Mac: firma `sign_update`, de Sparkle."""
from email.utils import formatdate
import html
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parents[1]
LANGUAGE = '{http://www.w3.org/XML/1998/namespace}lang'


def sign(sparkle, file, *options):
    command = [sparkle / 'bin/sign_update', '--ed-key-file', '-', *options, file]
    return subprocess.run(command, input=os.environ['SPARKLE_KEY'].strip(), text=True, check=True, stdout=subprocess.PIPE).stdout.strip()


def news(version):
    """Las novedades de la ficha de Linux, por idioma."""
    releases = ET.parse(ROOT / 'data/io.github.frandavid100.stem.metainfo.xml').iter('release')
    release = next((r for r in releases if r.get('version') == version), None)
    if release is None:
        raise SystemExit(f'The metainfo does not have {version}')
    lines = {}
    for line in release.iter('li'):
        lines.setdefault(line.get(LANGUAGE, 'en'), []).append(f'<li>{html.escape(" ".join("".join(line.itertext()).split()))}</li>')
    return lines


def main():
    package, url, sparkle, target = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3]), Path(sys.argv[4])
    with zipfile.ZipFile(package) as files:
        about = plistlib.loads(files.read('Stem.app/Contents/Info.plist'))
    short = about['CFBundleShortVersionString']
    descriptions = '\n'.join(f'<description xml:lang="{language}"><![CDATA[<ul>{"".join(lines)}</ul>]]></description>'
                             for language, lines in sorted(news(short).items()))
    target.write_text(f'''<?xml version="1.0" encoding="utf-8"?>
<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
<channel>
<title>Stem</title>
<item>
<title>{short}</title>
<pubDate>{formatdate()}</pubDate>
<sparkle:version>{about["CFBundleVersion"]}</sparkle:version>
<sparkle:shortVersionString>{short}</sparkle:shortVersionString>
<sparkle:minimumSystemVersion>{about["LSMinimumSystemVersion"]}</sparkle:minimumSystemVersion>
<sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
{descriptions}
<enclosure url="{html.escape(url)}" length="{package.stat().st_size}" type="application/octet-stream" sparkle:edSignature="{sign(sparkle, package, "-p")}"/>
</item>
</channel>
</rss>
''', encoding='utf-8')
    sign(sparkle, target)
    if 'sparkle-signatures' not in target.read_text(encoding='utf-8'):
        raise SystemExit('The list is not signed')
    print('Appcast:', short, about['CFBundleVersion'])


if __name__ == '__main__':
    main()
