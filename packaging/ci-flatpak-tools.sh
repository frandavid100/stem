#!/usr/bin/env bash
# Herramientas para construir y probar los Flatpak en las máquinas de GitHub.
set -euo pipefail
sudo apt-get update -q
sudo env DEBIAN_FRONTEND=noninteractive apt-get install -yq flatpak flatpak-builder ostree libarchive-tools \
  appstream desktop-file-utils unzip xvfb xdotool imagemagick dbus-x11 xdg-desktop-portal-gtk openbox
sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
flatpak --user remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak --user install -y --noninteractive flathub org.gnome.Platform//51 org.gnome.Sdk//51 >/dev/null
