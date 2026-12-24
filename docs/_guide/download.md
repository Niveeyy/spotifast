---
title: Download
description: Download Vaultify for Windows or Linux, with install instructions for each.
nav_order: 1
seo:
  title: Download for Windows and Linux
---

Every download is on the [latest release](https://github.com/Niveeyy/spotifast/releases/latest) page.
Vaultify is a fork of [Spotifast](https://github.com/crmne/spotifast), and its
files and program still carry the name `spotifast`. The original app's
installers, Homebrew cask, AUR packages and package repository install
Spotifast, not Vaultify.

## Windows

Download the file ending in `x86_64-pc-windows-msvc.msi` from the
[latest release](https://github.com/Niveeyy/spotifast/releases/latest) and run it.
It needs no administrator password and adds the app to the Start menu. The
installer is not code-signed, so Windows SmartScreen may show a warning.

### Windows ZIP

To run it without installing, download the file ending in
`x86_64-pc-windows-msvc.zip`, extract it and open `spotifast.exe`. It keeps
its settings and caches in a `spotifast-data` folder next to it (see
[portable copies](/settings-and-files/#portable-copies)).

The app needs OpenGL 2.0 or newer, which every current Windows graphics
driver provides. In a virtual machine or remote session with only the
Microsoft Basic Display Adapter it can't open its window: install the
graphics driver, or turn on GPU acceleration for the virtual machine.

## Linux

The Linux builds are for 64-bit Intel and AMD computers and have not been
tested. They need glibc 2.39 or newer: Ubuntu 24.04, Debian 13, Fedora 40 or
a newer release of each.

### AppImage

Download the file ending in `x86_64.AppImage` from the
[latest release](https://github.com/Niveeyy/spotifast/releases/latest), make it
executable and run it. It uses your desktop's own libraries and needs FUSE;
without FUSE, start it with `--appimage-extract-and-run`. Kept in a folder of
your own, such as `~/Applications`, it updates itself.

### Archive

Download the file ending in `x86_64-unknown-linux-gnu.tar.gz`, unpack it and
put `spotifast` on your PATH; the bundled `packaging/` directory has the
desktop entry and icon. It needs the ALSA and PipeWire libraries, and Wayland
or X11.

## macOS

There is no macOS download yet.

## Check a download

`checksums.txt` on the release page lists the SHA-256 of every file.

## Build from source

Follow the [build instructions](/getting-started/#build-from-source).

## Nix

Add the repository [flake](https://github.com/Niveeyy/spotifast) to your
inputs:

```nix
inputs.spotifast.url = "github:Niveeyy/spotifast";
inputs.spotifast.inputs.nixpkgs.follows = "nixpkgs";
```

The second line builds Spotifast with your system's nixpkgs. On Linux the
window draws through your system's graphics driver, which only loads into a
program built with the same or a newer C library; built with the flake's own
nixpkgs, an older one than your system's stops Spotifast with "Found no
glutin configs matching the template".

On NixOS, install the default package:

```nix
environment.systemPackages = [
  inputs.spotifast.packages."${pkgs.stdenv.hostPlatform.system}".default
];
```

### nix-darwin

On macOS, use the same `spotifast` package to install Spotifast as a Mac app:

```nix
environment.systemPackages = [
  inputs.spotifast.packages."${pkgs.stdenv.hostPlatform.system}".spotifast
];
environment.pathsToLink = [ "/Applications" ];
```

The bundle appears in `/Applications/Nix Apps`. With Home Manager,
`home.packages` is enough; its darwin support links app bundles into
`~/Applications`:

```nix
home.packages = [
  inputs.spotifast.packages."${pkgs.stdenv.hostPlatform.system}".spotifast
];
```
