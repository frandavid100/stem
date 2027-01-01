# From the beta to 0.1.0

After the betas come `0.1.0-rc.1`, `0.1.0-rc.2`…, then `0.1.0`, and its fixes are `0.1.1`, `0.1.2`…
Every one updates the one before it on Linux, FlatPark, Windows and Mac. What each place compares:

| Where | What it compares | What to do |
| --- | --- | --- |
| Linux, AppStream | The versions of the metainfo. It takes `0.1.0-rc.1` for newer than `0.1.0`, and `0.1.0~rc.1` for older | Run `tools/release_versions.py` after adding the new `<release>`. `build-bundle.sh` stops if it is missing |
| Linux, `.flatpak` | Nothing: it replaces the one of its branch | Keep the branch `alpha`, also in the final version. With another one, both would be installed |
| FlatPark | Its own copy of the metainfo | In its update to 0.1.0, write the earlier versions with `~`: `tools/release_versions.py FILE` does it |
| Windows, installer and ZIP | Nothing: it replaces what was installed | Nothing |
| Microsoft Store | Four numbers that `package_msix.ps1` makes | Nothing until 0.2 |
| Mac, Sparkle | The build number that `package_macos.py` makes | Nothing |

In the final version, also:

- Give its `<release>` no type, or `stable`. The earlier ones are `development`.
- Publish it as the latest release of GitHub. The workflow does it when the version has no hyphen.
  The packages for Windows and Mac stay as prereleases, because they are experimental.
- Change what calls Stem a beta: the metainfo, `README.md`, `packaging/INSTALL.md` and
  `packaging/microsoft-store/listing.md`, and the page of FlatPark if it does.
