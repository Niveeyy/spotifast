# Contributing

This is a personal fork of [crmne/spotifast](https://github.com/crmne/spotifast) that I built for myself and wanted to share. I may not update it, and I may not respond to issues or pull requests.

## Where to report things

- Bugs that also happen in the original app belong in the [original project](https://github.com/crmne/spotifast), following [their contributing rules](https://github.com/crmne/spotifast/blob/main/CONTRIBUTING.md).
- Bugs caused by this fork (for example local file playback with Soloist) should not be reported there.

The easiest way to change something here is to fork it yourself.

## Ground rules

- No bypassing Spotify's DRM, and no replacing Spotify tracks with audio from other services.
- No embedded browser engine and no telemetry.
- Never share a Spotify Client ID. Everyone registers their own.
- Credentials must never appear in logs or commits. Do not commit personal data or music files.
- Keep memory, CPU and idle work low, and keep network and disk waits off the UI thread.
- Do not break Linux or macOS on purpose. This fork has only been tested on Windows.

## Pull requests

They are welcome, but there is no guarantee that I will review or merge them.

- One change per pull request.
- Explain what changed, why, and how you tested it.
- AI-assisted code is fine, but you should understand what you submit.

## Checks

~~~sh
cargo +stable fmt --all --check
cargo +stable clippy --all-targets --no-default-features --features soloist-native-audio
cargo +stable test --no-default-features --features soloist-native-audio
cargo +stable build --release --no-default-features --features soloist-native-audio
~~~

By contributing, you agree that your contribution is licensed under the [MIT License](LICENSE).
