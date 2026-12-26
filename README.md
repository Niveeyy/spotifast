<p align="center">
  <img src="docs/assets/images/logo.svg" alt="Vaultify logo" width="110" height="110">
</p>

<h1 align="center">Vaultify</h1>

<p align="center"><strong>Your streaming library and your own files, finally in one place.</strong></p>

<p align="center">
  <a href="https://github.com/Niveeyy/spotifast/releases/latest"><img src="https://img.shields.io/badge/Download-Windows_%7C_Linux_%7C_macOS-C2187A?style=for-the-badge" alt="Download for Windows, Linux and macOS"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Built_with-Rust-orange" alt="Built with Rust">
  <img src="https://img.shields.io/badge/Platform-Windows_%7C_Linux_and_macOS_(experimental)-blue" alt="Windows, with Linux and macOS as experiments">
  <img src="https://img.shields.io/badge/License-MIT-lightgrey" alt="MIT license">
</p>

<p align="center">
  <img src="docs/fork/main.png" alt="A playlist that mixes local files with streamed songs" width="900">
</p>

<p align="center"><sub>All screenshots show sample music with invented artists.</sub></p>

> **Unofficial fork.** Vaultify is built on [crmne/spotifast](https://github.com/crmne/spotifast) and is not affiliated with it or with Spotify. The original app does not include the changes described here, so please don’t report problems with Vaultify there.

---

## ✨ Why Vaultify?

Some songs never made it to streaming: remixes, rare versions, your own edits. In your playlists they sit greyed out. Vaultify plays them right where they belong, between the songs streamed through **Spotify Soloist**, Spotify’s own player, and switches between the two automatically.

It is a small native desktop app written in Rust, not a website in a window.

---

## 💿 Your files, as real albums

Local files are grouped into albums using their tags, sorted by disc and track number, with cover art. Click an album or artist name to jump straight to it.

Your music files are only read, never changed.

<p align="center">
  <img src="docs/fork/album.png" alt="A local album with numbered tracks and cover art" width="900">
</p>

### Your own artist profile

Make music yourself? Choose **New artist profile** on the Artists page and give it your name, a picture and the folder with your songs. Everything in that folder, and every file tagged with your name, shows up on a page of your own, and clicking your name leads there instead of to a namesake on Spotify. WAV files without tags work too: the file name becomes the title, the subfolder the album, and a picture in the folder the cover. New songs appear on their own. The profile exists only on your computer.

### On the artist page, too

Artist pages get their own **Local albums** and **Local songs** sections, right below the official releases.

<p align="center">
  <img src="docs/fork/artist.png" alt="Local albums and local songs on an artist page" width="900">
</p>

### 🏷️ Tag your files first

Albums only look right if your files are tagged properly. You can edit the tags with a free tool like [Mp3tag](https://www.mp3tag.de/en/):

| Tag | What to enter |
| --- | --- |
| **Title** | The song name |
| **Artist** | The artist, e.g. `Kanye West` |
| **Album** | Exactly the same for every song of the album |
| **Album Artist** | Also the same for every song |
| **Track** | The position on the album: 1, 2, 3 … |
| **Cover** | Add the album art and save it into the file |

Files without an album tag stay single songs. If a song is already in a Spotify playlist, changing its tags can break the match, so you may need to add it to the playlist again.

---

## 🎨 The whole app takes on the cover

A soft gradient based on the current album cover fills the entire window and fades smoothly between songs. Black and grey covers stay neutral, colourful covers bring their colour. Prefer it plain? Turn it off in Settings.

---

## 🔧 More improvements

- 🔊 Volume stays put when switching between local and streamed songs
- 🔤 Futura as the interface font, with Jost as fallback
- 🖥️ Tabs at the top, a floating player and a layout made for vertical monitors too
- 🎤 A panel for the playing song, with its cover, lyrics and credits
- 🖱️ Cleaner hover states and tidier long titles
- 🔄 Updates come from this fork’s own signed releases
- 🎵 Local files can be MP3, WAV, FLAC or M4A/MP4

---

## 📋 What changed and what’s next

As of 26 December 2026.

### ✅ Released

| Version | What changed |
| --- | --- |
| [1.0.0](https://github.com/Niveeyy/spotifast/releases/tag/v1.0.0) | New layout, your own artist profile, a panel for the playing song, a new logo, the changes from Spotifast 0.18.1 beta 3, and a first experimental Mac download. Details below |
| [0.18.102](https://github.com/Niveeyy/spotifast/releases/tag/v0.18.102) | New name: Vaultify. Magenta login screen, credit to the original in the app, first experimental Linux build |
| [0.18.101](https://github.com/Niveeyy/spotifast/releases/tag/v0.18.101) | Fork label in Settings, released to test automatic updates |
| [0.18.100](https://github.com/Niveeyy/spotifast/releases/tag/v0.18.100) | Local albums, local music on artist pages, cover gradient, new interface font, Windows installer and updates from this fork |
| [fork-v0.1](https://github.com/Niveeyy/spotifast/releases/tag/fork-v0.1) | Local files play inside your playlists, alongside Spotify Soloist |

**Fixed since the first version:**

- The volume no longer resets when switching between local and streamed songs.
- Automatic updates come from this fork, so the original app no longer replaces it.

### 📦 New in 1.0.0

**New:**

- **New layout:** tabs at the top instead of the sidebar, a new Home, a floating player bar, redesigned album and search pages, and proper support for vertical monitors. `Ctrl+B` brings the sidebar back ([#6](https://github.com/Niveeyy/spotifast/pull/6), [#12](https://github.com/Niveeyy/spotifast/pull/12)).
- **Your own artist profile:** a page for the music you make, with your name, picture and songs. WAV files work now too ([#17](https://github.com/Niveeyy/spotifast/pull/17)).
- **Now playing panel:** cover, lyrics and credits of the current song, beside the page ([#13](https://github.com/Niveeyy/spotifast/pull/13)).
- **New logo:** a V made of music bars replaces the original app’s green play icon ([#8](https://github.com/Niveeyy/spotifast/pull/8)).
- **Shuffle:** remembered separately for each playlist and album ([#9](https://github.com/Niveeyy/spotifast/pull/9)).
- **Updates on Windows:** a copy that can’t update itself, such as one you built yourself, now offers to install the new version from inside the app instead of only linking to GitHub ([#16](https://github.com/Niveeyy/spotifast/pull/16)).
- **From the original app:** a sleep timer, quick search with `Ctrl+K`, word-by-word lyrics, Indonesian and Vietnamese, and many playback fixes from [crmne/spotifast](https://github.com/crmne/spotifast) ([#10](https://github.com/Niveeyy/spotifast/pull/10)).
- **macOS download:** a first build for Apple silicon and Intel. It is experimental, and nobody has opened it on a Mac yet ([#2](https://github.com/Niveeyy/spotifast/pull/2)).

**Fixed:**

- **Visualizer:** with Soloist on, the option to turn off the one in the player bar is always there for local files. It used to be missing until you had streamed a song ([#15](https://github.com/Niveeyy/spotifast/pull/15)).
- **Liked Songs:** songs liked in one go no longer show in the wrong order ([#14](https://github.com/Niveeyy/spotifast/pull/14)).
- **Links:** help and download links in the app lead to this fork instead of the original app ([#4](https://github.com/Niveeyy/spotifast/pull/4)).
- **Sidebar on German Macs:** the Library heading no longer disappears when it is too wide ([#7](https://github.com/Niveeyy/spotifast/pull/7)).
- **Translations:** the fork credit is available in every language the app supports ([#3](https://github.com/Niveeyy/spotifast/pull/3)).
- **Safer releases:** a release only goes out once all its checks pass and the Linux app has been started successfully ([#1](https://github.com/Niveeyy/spotifast/pull/1)).

### 🗓️ Ideas for later

- **Full screen for vertical monitors:** a big cover with the lyrics below it.
- **Monthly recap:** what you listened to most, local files included.
- **Your own songs in Spotify playlists:** adding local files to a playlist from inside Vaultify. It is not clear yet whether this is possible.

---

## 🚀 Get started

1. Download the `.msi` from the [latest release](https://github.com/Niveeyy/spotifast/releases/latest) and run it. The installer is not code-signed, so Windows SmartScreen may show a warning.
2. Create an app in the [Spotify developer dashboard](https://developer.spotify.com/dashboard) with the redirect URI `http://127.0.0.1:8989/login` and **Web API** ticked.
3. Paste its Client ID into Vaultify and sign in. Playback needs **Spotify Premium**.
4. Set up Spotify Soloist when asked.
5. Choose your local music folder in Settings.

### Linux and macOS

The [latest release](https://github.com/Niveeyy/spotifast/releases/latest) also has builds for Linux and macOS. **They are experimental and have not been tried by hand.**

- **Linux x64:** an AppImage and a `.tar.gz`. The automatic tests run on Linux.
- **macOS:** a `.dmg` for Apple silicon and Intel. It is not notarized by Apple, so macOS blocks it at first. To open it anyway, go to **System Settings → Privacy & Security** and choose **Open Anyway**.

---

## ⚠️ Good to know

- This is a personal, experimental project, tried out by hand only on Windows. I may not update it or answer bug reports, so use it at your own risk.
- Local files are not visible to other Spotify Connect devices.
- The equalizer does not affect Soloist audio on Windows.

## 🛠️ Build from source

Only needed for development. On Windows this requires Rust, Git and the Visual Studio Build Tools.

```sh
git clone https://github.com/Niveeyy/spotifast.git
cd spotifast
cargo build --release --no-default-features --features soloist-native-audio
```

The screenshots above are made automatically from the app’s demo mode, with [one script](.github/scripts/readme-screenshots.py).

## ❤️ Credits and license

Vaultify is a fork of [Spotifast](https://github.com/crmne/spotifast), the work of [Carmine Paolino](https://github.com/crmne) and its contributors. This fork adds the features above, written with the help of AI tools. Licensed under the [MIT License](LICENSE). Not affiliated with Spotify.
