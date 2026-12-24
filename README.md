<p align="center">
  <img src="docs/assets/images/logo.svg" alt="Vaultify logo" width="110" height="110">
</p>

<h1 align="center">Vaultify</h1>

<p align="center"><strong>Your streaming library and your own files, finally in one place.</strong></p>

<p align="center">
  <a href="https://github.com/Niveeyy/spotifast/releases/latest"><img src="https://img.shields.io/badge/Download-Windows_x64-1DB954?style=for-the-badge" alt="Download for Windows x64"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Built_with-Rust-orange" alt="Built with Rust">
  <img src="https://img.shields.io/badge/Platform-Windows-blue" alt="Windows">
  <img src="https://img.shields.io/badge/License-MIT-lightgrey" alt="MIT license">
</p>

<p align="center">
  <img src="docs/fork/main.png" alt="Main window showing an album and its cover art" width="900">
</p>

> **Unofficial fork.** Vaultify is a fork of [crmne/spotifast](https://github.com/crmne/spotifast). Its downloads do not include these changes. Please don’t report problems with this fork there.

---

## ✨ Why this fork?

Some songs never made it to streaming: remixes, rare versions, your own edits. They sit in your playlists, greyed out. This fork plays them right where they belong, next to everything streamed through **Spotify Soloist**, and switches between the two automatically.

---

## 💿 Your files, as real albums

Local files are grouped into albums using their tags, sorted by disc and track number, with cover art. Click an album or artist name to jump straight to it.

Your music files are only read, never changed.

<p align="center">
  <img src="docs/fork/album.png" alt="A local album with numbered tracks" width="900">
</p>

### On the artist page, too

Artist pages get their own **Local albums** and **Local songs** sections, right below the official releases.

<p align="center">
  <img src="docs/fork/artist.png" alt="Local albums on an artist page" width="900">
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
- 🖱️ Cleaner hover states and tidier long titles
- 🔄 In-app updates from this fork’s signed releases
- 🎵 Plays MP3, FLAC and M4A/MP4

---

## 🚀 Get started

1. Download the `.msi` from the [latest release](https://github.com/Niveeyy/spotifast/releases/latest) and run it. The installer is not code-signed, so Windows SmartScreen may show a warning.
2. Create an app in the [Spotify developer dashboard](https://developer.spotify.com/dashboard) with the redirect URI `http://127.0.0.1:8989/login` and **Web API** ticked.
3. Paste its Client ID into Vaultify and sign in. Playback needs **Spotify Premium**.
4. Set up Spotify Soloist when asked.
5. Choose your local music folder in Settings.

---

## 🐧 Linux and 🍎 macOS (experimental, untested)

The [latest release](https://github.com/Niveeyy/spotifast/releases/latest) also has an AppImage and `.tar.gz` for Linux x64, and a `.dmg` for macOS.

- macOS blocks the app on first launch because it is not notarized. Allow it under **System Settings → Privacy & Security**.
- On Intel Macs, Spotify Soloist is not available, so Spotify songs will not play through it.

## ⚠️ Good to know

- This is a personal, experimental project, tested only on Windows (Linux and macOS builds are untested). I may not update it or answer bug reports, so use it at your own risk.
- Local files are not visible to other Spotify Connect devices.
- The equalizer does not affect Soloist audio on Windows.

## 🛠️ Build from source

Only needed for development. Requires Rust, Git and the Visual Studio Build Tools.

```sh
git clone https://github.com/Niveeyy/spotifast.git
cd spotifast
cargo build --release --no-default-features --features soloist-native-audio
```

## ❤️ Credits and license

Vaultify is a fork of Spotifast, the work of [Carmine Paolino](https://github.com/crmne) and its contributors. This fork adds the features above, written with the help of AI tools. Licensed under the [MIT License](LICENSE). Not affiliated with Spotify.
