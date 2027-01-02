# Stem for Mac (experimental)

You need a Mac with an Apple chip and macOS 15 or later. **Nobody has tried these builds by hand:**
they have only passed automatic checks. Work on copies of important files, and
[tell us what goes wrong](https://github.com/frandavid100/stem/issues).

## Install

1. Open the `.dmg` and drag Stem to Applications. The ZIP has the same app.
2. Open Stem. Apple has not notarized it, so macOS may block it. If you trust this download, go to
   **System Settings → Privacy & Security** and choose **Open Anyway**.

Nothing else has to be installed. Stem appears in “Open With” but doesn't become the default app for
any file. Mac versions don't come out with every Linux version.

## Updates

Stem looks for a new version once a day, tells you when there is one and installs it if you say so,
asking first about unsaved changes. **Check for Updates…** in the main menu looks at once, and
**Check for Updates Automatically** turns the daily check off. Versions up to alpha.9 don't have
this: update them by hand once.

## Differences from Linux

- **Print** opens a PDF of the sheet in your PDF app, and you print it from there.
- Shortcuts use Command. Replace is Shift+Command+H and full screen is Control+Command+F.
- Settings are in `~/.config/stem` and recovery copies in `~/.local/state/stem/recovery`.
- Without the font of a workbook, such as Calibri, Stem shows Helvetica Neue. The file keeps its font.
- The language and the number format are those of macOS.

## How it is made

[The workflow](../.github/workflows/macos.yml) builds with the GTK of Homebrew and runs the tests,
[package_macos.py](../tools/package_macos.py) puts GTK and the licenses inside `Stem.app`, and
[test_macos.sh](../tools/test_macos.sh) tries it on Macs without GTK. For a second package of the
same version, increase `packaging/macos/sequence.txt`.

Before that, the workflow builds GTK again with [AccessKit](https://accesskit.dev), or VoiceOver would see
nothing inside the window. The packaging stops if it is missing, and the test reads the selected cell
as a screen reader does.

Updates use [Sparkle](https://sparkle-project.org). [appcast.py](../tools/appcast.py) writes the
signed list of versions, [the publishing workflow](../.github/workflows/publish-desktop.yml) puts it
in the `actualizaciones-mac` branch, and [test_mac_update.py](../tools/test_mac_update.py) updates a
Mac for real. The address of the list and the public key are inside every published version: changing
them would leave those versions without updates.
