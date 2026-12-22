<p align="center">
  <img src="docs/assets/images/logo.svg" alt="Spotifast logo" width="88" height="88">
</p>
<h1 align="center">Spotifast — Local Files Fork</h1>
<p align="center"><strong>Your local songs, right inside your playlists, alongside Spotify Soloist.</strong></p>

<blockquote>
  <p><strong>This is an unofficial fork, not the original Spotifast.</strong><br>
  The original project is <a href="https://github.com/crmne/spotifast">crmne/spotifast</a>. Its downloads do <strong>not</strong> include these changes. Please don't report problems with this fork to the original project.</p>
</blockquote>

<p><strong>Personal project:</strong> I built this for myself and just wanted to share it. I may not update it or respond to bug reports. Use it at your own risk.</p>

<h2>What's different</h2>
<ul>
  <li>Spotify tracks keep playing through <strong>Spotify Soloist</strong>.</li>
  <li>Local files already in your playlists play from a folder you choose.</li>
  <li>The app switches between the two automatically.</li>
  <li>Supports MP3, FLAC and M4A/MP4.</li>
  <li>Settings lists local songs that could not be found.</li>
</ul>
<p><strong>Status: experimental.</strong> Only tested on Windows.</p>

<h2>Build from source</h2>
<p>There are no downloads for this fork. You need <a href="https://rustup.rs">Rust</a>, <a href="https://git-scm.com">Git</a>, the <a href="https://visualstudio.microsoft.com/visual-cpp-build-tools/">Visual Studio Build Tools</a> ("Desktop development with C++") and <strong>Spotify Premium</strong>.</p>
<pre><code>git clone https://github.com/Niveeyy/spotifast.git
cd spotifast
cargo +stable build --release --no-default-features --features soloist-native-audio</code></pre>
<p>Close any other running Spotifast, then start <code>target\release\spotifast.exe</code>. This build leaves out the MilkDrop visualizer.</p>

<h2>First start</h2>
<ol>
  <li>Create an app in the <a href="https://developer.spotify.com/dashboard">Spotify developer dashboard</a> with the redirect URI <code>http://127.0.0.1:8989/login</code> and <strong>Web API</strong> ticked.</li>
  <li>Paste its Client ID into Spotifast and sign in.</li>
  <li>Set up Spotify Soloist when asked.</li>
  <li>Choose your local files folder in Settings.</li>
</ol>

<h2>Known limitations</h2>
<ul>
  <li>Local files are not visible to other Spotify Connect devices.</li>
  <li>The equalizer does not affect Soloist audio on Windows.</li>
</ul>

<h2>Credits and license</h2>
<p>Spotifast is the work of its original authors. This fork adds local file playback alongside Soloist, written with the help of AI tools. Licensed under the <a href="LICENSE">MIT License</a>. Not affiliated with Spotify.</p>
</a>
