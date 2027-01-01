#!/usr/bin/env python3
"""Comprueba con openssl que una firma de Sparkle vale con la clave pública que lleva Stem.

Uso: check_signature.py ARCHIVO FIRMA [STEM.zip]
FIRMA está en base64. Con STEM.zip, la clave es la que va dentro de ese paquete."""
import base64
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import zipfile

if len(sys.argv) > 3:
    with zipfile.ZipFile(sys.argv[3]) as files:
        key = plistlib.loads(files.read('Stem.app/Contents/Info.plist'))['SUPublicEDKey']
else:
    from package_macos import KEY as key
with tempfile.TemporaryDirectory() as folder:
    public, signature = Path(folder, 'key'), Path(folder, 'signature')
    # Delante va la cabecera de una clave pública Ed25519 en DER.
    public.write_bytes(bytes.fromhex('302a300506032b6570032100') + base64.b64decode(key))
    signature.write_bytes(base64.b64decode(sys.argv[2], validate=True))
    sys.exit(subprocess.run(['openssl', 'pkeyutl', '-verify', '-pubin', '-keyform', 'DER', '-inkey', public, '-rawin',
                             '-in', sys.argv[1], '-sigfile', signature]).returncode)
