# Stem for Windows (experimental)

You need Windows 10 or 11 on an x86_64 computer. **Nobody has tried these builds by hand:** they
have only passed automatic checks. Work on copies of important files, and
[tell us what goes wrong](https://github.com/frandavid100/stem/issues).

## Install

- **Installer** (`setup.exe`): installs Stem for you alone, without administrator rights.
- **ZIP** (`portable.zip`): extract it and open `bin/stem.exe`.

Nothing else has to be installed. The builds are not signed, so Windows may warn you before opening
them. The installer adds Stem to “Open with” but doesn't make it the default app for any file.
There are no automatic updates, and Windows versions don't come out with every Linux version.

## Differences from Linux

- **Print** opens a PDF of the sheet in your PDF app, and you print it from there.
- Settings and recovery copies are in `%LOCALAPPDATA%\stem`, also with the ZIP. Uninstalling keeps them.
- Without the font of a workbook, such as Calibri, Stem shows Segoe UI. The file keeps its font.
- The language and the number format are those of Windows.
- Spelling is checked in Spanish and English only.

## How it is made

[The workflow](../.github/workflows/windows.yml) builds with MSYS2 UCRT64 and runs the tests,
[package_windows.py](../tools/package_windows.py) gathers GTK and the licenses, and
[test_windows.ps1](../tools/test_windows.ps1) tries both packages on a Windows without GTK. For a
second package of the same version, increase `packaging/windows/sequence.txt`.

Before that, the workflow builds GTK again with [AccessKit](https://accesskit.dev), or Narrator would see
nothing inside the window. The packaging stops if it is missing, and the test reads the selected cell
as a screen reader does.
