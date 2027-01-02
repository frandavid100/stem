#!/usr/bin/env python3
"""Junta en el ejecutable lo que se usa al arrancar. Solo en Linux x86_64, donde enlaza lld.

    packaging/link_start.py            compila target/release/stem así
    packaging/link_start.py --record   vuelve a mirar qué funciones se usan (valgrind y xvfb)

Abrir la ventana usa 1,2 MB de código, pero repartidos entre los 29 del programa: el sistema carga
en memoria trozos enteros, casi 10 MB. Juntas caben en unos pocos. No cambia ninguna función, solo su
sitio. La lista (`start-functions.txt`) lleva los nombres sin la huella de cada compilación; los que
ya no existan no cuentan. Hay que volver a hacerla antes de cada versión: el mismo día en que se hizo
la primera, rehacerla quitó entre 2 y 4 MB más.

El programa se optimiza entero de una vez (LTO): tarda diez minutos, y por eso solo se hace aquí, pero
ocupa 7 MB menos en disco y 5 menos con un libro grande, y calcula igual de rápido.
"""
import os, re, subprocess, sys, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIST = ROOT / 'packaging/start-functions.txt'
TARGET = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target'))
BINARY = TARGET / 'release/stem'


WHOLE = {'CARGO_PROFILE_RELEASE_LTO': 'fat', 'CARGO_PROFILE_RELEASE_CODEGEN_UNITS': '1'}


def build(*link):
    args = [word for part in link for word in ('-C', f'link-arg=-Wl,{part}')]
    subprocess.run(['cargo', 'rustc', '--release', '--locked', '--bin', 'stem', '--', '-C', 'strip=none', *args], cwd=ROOT, env={**os.environ, **WHOLE}, check=True)


def functions():
    """Las funciones del ejecutable: su nombre de verdad y el que se puede leer."""
    def names(*options):
        lines = subprocess.run(['nm', '--defined-only', *options, BINARY], capture_output=True, text=True, check=True).stdout.splitlines()
        return [line.split(' ', 2)[1:] for line in lines]
    return [(real, clear) for (kind, real), (_, clear) in zip(names(), names('-C'), strict=True) if kind in 'tTwW']


def executed():
    """Los nombres de verdad de lo que se ejecuta hasta que la ventana está quieta, en su orden."""
    with tempfile.TemporaryDirectory() as home:
        out = Path(home) / 'calls'
        env = dict(os.environ, HOME=home, XDG_RUNTIME_DIR=home, GSK_RENDERER='cairo', GDK_BACKEND='x11', GTK_A11Y='none', GSETTINGS_BACKEND='memory')
        # Se cierra sola al minuto y medio: con valgrind, abrirse le cuesta medio.
        subprocess.run(['xvfb-run', '-a', 'timeout', '90', 'valgrind', '-q', '--tool=callgrind', '--demangle=no', f'--callgrind-out-file={out}', BINARY], env=env)
        text = out.read_text()
    known, own, found = {}, False, {}
    for line in text.splitlines():
        part = re.match(r'(c?)(ob|fn)=\((\d+)\)(?: (.*))?$', line)
        if not part:
            continue
        called, kind, number, name = part.groups()
        if name:
            known[kind, number] = name
        name = known[kind, number]
        if not called and kind == 'ob':
            own = name == str(BINARY)
        elif not called and own:
            found[re.sub(r"'\d+$", '', name)] = None
    return found


def main():
    if '--record' in sys.argv:
        build()
        clear = dict(functions())
        LIST.write_text('\n'.join(dict.fromkeys(clear[name] for name in executed() if name in clear)) + '\n')
        return
    build()
    wanted = {name: place for place, name in enumerate(LIST.read_text().splitlines())}
    chosen = sorted((wanted[clear], real) for real, clear in functions() if clear in wanted)
    found = len({place for place, _ in chosen})
    print(f'{found} de las {len(wanted)} funciones del arranque')
    if found * 2 < len(wanted):
        sys.exit('La lista se ha quedado vieja: packaging/link_start.py --record')
    with tempfile.NamedTemporaryFile('w', suffix='.txt') as order:
        order.write('\n'.join(real for _, real in chosen))
        order.flush()
        build(f'--symbol-ordering-file={order.name}', '--no-warn-symbol-ordering')
    subprocess.run(['strip', BINARY], check=True)


main()
