# OwlPicture

**English** · [Русский](README.ru.md)

[![Latest release](https://img.shields.io/github/v/release/snowy-owll/OwlPicture?label=release)](https://github.com/snowy-owll/OwlPicture/releases/latest)
[![CI](https://github.com/snowy-owll/OwlPicture/actions/workflows/ci.yml/badge.svg)](https://github.com/snowy-owll/OwlPicture/actions/workflows/ci.yml)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-blue)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

A fast image viewer for Windows. It is on the screen at once and gone at once:
plain Win32, no GUI framework, no graphics device to start. One executable of
under 2 MB, with an installer or without.

<p align="center"><img src="docs/images/en/viewer.webp" alt="A picture with the toolbar and the information bar" width="900"></p>

## Features

- **Paging without waiting.** The next picture is read ahead, and pictures you
  page past are not loaded to the end.
- **Out of the way.** The toolbar, the arrows and the information show only
  under the mouse.
- **Information as you like it**: a bar at the bottom or an overlay that stays,
  with your font, colours, place and transparency. Shooting data is in a side
  panel.
- **Animations**: GIF, WebP and APNG.
- **Copying**: the file, to paste it in Explorer or a chat, or the picture, for
  editors.
- **Your keys, your wheel.** Every combination can be changed, mouse buttons
  included.
- **English and Russian** interface.

## Install

1. Download `…-setup.exe` from the [latest release](https://github.com/snowy-owll/OwlPicture/releases/latest)
   and run it. It adds the program to the Start menu. Or take the zip and unpack
   it to any folder.
2. Start `OwlPicture.exe`, press F12 and choose **General → Open pictures with
   this program** to open pictures with a double click.

The program is not signed yet, so Windows SmartScreen may warn about an unknown
publisher at the first start: **More info → Run anyway**. The release has a
SHA-256 checksum next to each file to compare the download with.

Windows 10 or 11, 64-bit. No administrator rights are needed.

An installed program is removed in the settings of Windows, like any other. For an
unpacked one, press **Remove** next to that same setting if you used it, and
delete the folder.

## Keys

`OwlPicture.exe [picture or folder]`, or drop a file on the window. All commands
with their keys are in the right-click menu. After the last picture comes the
first.

| Keys | Action |
|---|---|
| Right / Left, PageDown / PageUp, Space / Backspace | Next / previous picture in the folder |
| Home / End | First / last picture |
| Wheel, Plus / Minus, Up / Down | Zoom |
| 0 / 1 | Fit the window / actual size |
| R / L | Rotate clockwise / counterclockwise (the file is not changed) |
| I | Metadata |
| Enter, F11, double click | Full screen on / off |
| P | Pause or resume an animation |
| Ctrl+C | Copy the file |
| Ctrl+Shift+C | Copy the picture as it is turned |
| F5 | Read the file and the folder again |
| F12 | Settings |
| Escape | Close |

## Formats

JPEG, PNG, GIF, BMP, TIFF (first page), ICO, DDS, JPEG XR, WebP, TGA, QOI, PNM.
HEIC, AVIF, JPEG XL and camera raw open when Windows has the matching codec
(extensions from the Microsoft Store).

<p align="center"><img src="docs/images/en/metadata.webp" alt="The metadata panel and the overlay" width="900"></p>

## Settings

<p align="center"><img src="docs/images/en/settings.png" alt="The settings window" width="700"></p>

They are kept in `OwlPicture.ini` next to the program if it can be written
there, otherwise, and always for an installed program, in
`%APPDATA%\OwlPicture`. The file can be edited by hand.

## Network

Once a day the program asks GitHub for the number of the latest release; a newer
one is told about by a small note in the corner. Nothing about you or your
pictures is sent, and nothing is downloaded by itself. The check can be turned
off in the note or in **Settings → About**. The program does nothing else on the
network.

## Build

Rust with the MSVC toolchain:

```
cargo build --release
cargo test
```

The installer is made with [Inno Setup](https://jrsoftware.org/isinfo.php) by
`installer/owlpicture.iss`.

`--bench` closes the program once the first picture is on the screen, for timing
the start. After a change of the dependencies run `python scripts/licenses.py`.

A release is made by GitHub: change the version in `Cargo.toml` and
`assets/owlpicture.rc`, push a tag like `v0.1.1`, and publish the draft that
appears among the releases.

## License

[MIT](LICENSE). The licenses of the libraries inside are in
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
