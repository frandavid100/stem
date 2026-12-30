# Install Stem

Stem is an experimental build for x86_64, not a Flathub release. Work on copies of important files.

The easiest way is [FlatPark](https://flatpark.org/apps/io.github.frandavid100.stem/), which also brings the
updates. The rest of this page is for the package you download from GitHub.

Open the downloaded `Stem-0.1.0-alpha.7-x86_64.flatpak` with GNOME Software and choose Install. If it
doesn't offer to add the source of the GNOME runtime, use a terminal in the folder of the download:

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user ./Stem-0.1.0-alpha.7-x86_64.flatpak
flatpak run --user --branch=alpha io.github.frandavid100.stem
```

Stem needs the GNOME 49 runtime from Flathub. If you don't have it, it is downloaded the first time and
is much larger than Stem itself.

Stem has no access to your home folder: it opens the files you choose, and can read your Templates
folder. It does not use the network.

**Updates:** a downloaded package does not update itself. Download the next version and install it over this one.
Settings and recovery copies stay in `~/.var/app/io.github.frandavid100.stem`.

**Checksum:** `sha256sum -c SHA256SUMS` in the folder of the downloads.
