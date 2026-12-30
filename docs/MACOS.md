# Stem for Mac (experimental)

You need a Mac with an Apple chip and macOS 15 or later. **Nobody has tried these builds by hand:**
they have only passed automatic checks. Work on copies of important files, and
[tell us what goes wrong](https://github.com/frandavid100/stem/issues).

## Install

1. Open the `.dmg` and drag Stem to Applications. The ZIP has the same app.
2. Open Stem. Apple has not notarized it, so macOS may block it. If you trust this download, go to
   **System Settings → Privacy & Security** and choose **Open Anyway**.

Nothing else has to be installed. Stem appears in “Open With” but doesn't become the default app for
any file. There are no automatic updates, and Mac versions don't come out with every Linux version.

## Differences from Linux

- **Print** opens a PDF of the sheet in your PDF app, and you print it from there.
- Shortcuts use Command. They also work with Control. Replace is Shift+Command+H.
- Settings are in `~/.config/stem` and recovery copies in `~/.local/state/stem/recovery`.
- Without the font of a workbook, such as Calibri, Stem shows Helvetica Neue. The file keeps its font.
- The language and the number format are those of macOS.

## If the window is black

The Macs that check Stem have no graphics card, so drawing with a real one is not checked. Start
Stem from Terminal without it, and please tell us. Some letters lose a pixel at the top that way:

```sh
GSK_RENDERER=cairo /Applications/Stem.app/Contents/MacOS/stem
```

## How it is made

[The workflow](../.github/workflows/macos.yml) builds with the GTK of Homebrew and runs the tests,
[package_macos.py](../tools/package_macos.py) puts GTK and the licenses inside `Stem.app`, and
[test_macos.sh](../tools/test_macos.sh) tries it on Macs without GTK. For a second package of the
same version, increase `packaging/macos/sequence.txt`.
