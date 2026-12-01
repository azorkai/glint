<h1 align="center">glint</h1>

<p align="center">
  A native desktop client for watching Twitch live streams, video and chat in one window.<br>
  Written in Rust. No Electron, no WebView, no browser engine.
</p>

<p align="center">
  <img src="docs/screens/watch.png" alt="glint watching a live stream with chat" width="900">
</p>

## Resource use

Same stream, same quality (1080p60 source), audio on, 60 s average after a 30 s warm-up,
Windows 11, `scripts/measure.ps1`.

| | RAM (working set) | Private memory | CPU (% of one core) |
|---|---|---|---|
| **glint 0.1.0** (release, hardware decoding) | MEASURE_WS | MEASURE_PRIV | MEASURE_CPU |
| Chrome, twitch.tv tab only | to be measured | to be measured | to be measured |

The Chrome row is not filled in yet: numbers will only be added once they are actually measured on
the same machine and stream. Run `./scripts/measure.ps1 -Process chrome` with a single twitch.tv tab
playing to reproduce it yourself.

## Why

Twitch shut down its desktop app. The alternatives are a browser tab (a full web engine per stream),
Electron/Tauri wrappers around the website, chat-only clients, or tools that hand the stream to an
external player window. glint is one small native program: the video is drawn inside the window by
libmpv, chat is read directly over IRC, and the UI is immediate-mode egui. It is meant to sit next to
a game without fighting it for memory and CPU.

## Features

Working now:

- **Watch without an account.** Channel name or URL -> live status, title, game, viewer count.
- **Embedded video** via libmpv's render API (OpenGL): hardware decoding, source and transcoded
  qualities, volume / mute / pause, quality switcher, a low-latency mode.
- **Chat** (read-only, anonymous): badges, name colors, Twitch emotes plus **7TV, BTTV and FFZ**
  channel and global emotes, links, mentions, moderation (deleted messages and timeouts disappear).
- **Home screen**: your locally saved follow list with live status and thumbnails, plus a
  "live now" row. Right-click a card to follow or unfollow.
- Fullscreen (`F` or double-click), play/pause (`Space`), mute (`M`), resizable chat, hide chat.
- Memory-bounded caches: emotes are fetched at 1x, decoded off the UI thread, kept as small textures
  with LRU eviction; raw image bytes are never kept. Chat keeps the last 300 lines.

Not yet (roadmap):

- Sign in with Twitch (OAuth device code) to import follows and send chat messages. The code has a
  place for it (`src/auth.rs`, `FollowSource::Twitch`), nothing is wired yet.
- Animated emotes (first frame is shown today), emote picker, chat search.
- Twitch low-latency HLS prefetch segments (needs a small local HLS proxy).
- VODs and clips, multiple streams at once, picture-in-picture.

## Install

Prebuilt packages are not published yet. Build from source (below), then:

- **Windows**: put `libmpv-2.dll` next to `glint.exe` (see [libmpv on Windows](#libmpv-on-windows)).
- **macOS**: `brew install mpv` (glint looks in `/opt/homebrew/lib` and `/usr/local/lib`, and in
  `glint.app/Contents/Frameworks` for a bundled build).
- **Linux**: install libmpv from your distribution, e.g. `sudo apt install libmpv2` (Debian/Ubuntu),
  `sudo pacman -S mpv` (Arch), `sudo dnf install mpv-libs` (Fedora).

libmpv is loaded at runtime. If it is missing, glint still starts, the home screen and chat work, and
the video area tells you what to install. You can also point to a specific file with
`GLINT_LIBMPV=/path/to/libmpv`.

### libmpv on Windows

glint uses the `libmpv-2.dll` from the community builds of
[shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake/releases): download
`mpv-dev-x86_64-<date>-git-<hash>.7z` (or the `-v3` variant for CPUs with AVX2), extract it (Windows 11's
built-in `tar -xf file.7z` works, as does 7-Zip) and copy `libmpv-2.dll` next to `glint.exe`.
The DLL is large (about 120 MB, about 30 MB compressed) because FFmpeg and its codecs are linked in.
A release zip will simply contain both files side by side.

## Build from source

Requirements: Rust 1.95+ (`rustup`), and libmpv as described above.
Linux also needs the usual windowing development packages (X11/Wayland, `libxkbcommon`, OpenGL).

```sh
git clone <this repository>
cd glint
cargo build --release
# Windows: copy libmpv-2.dll into target/release/
./target/release/glint
```

Tests: `cargo test` runs the unit tests and renders the UI headlessly with
[egui_kittest](https://crates.io/crates/egui_kittest) (no window is opened).

Diagnostics that never open a window (useful for bug reports):

```sh
glint --probe <channel> --seconds 5 --frame frame.png   # resolve the stream, decode 5 s, report frames
glint --chat-probe <channel> --seconds 10               # read anonymous chat, print parsed messages
glint --gl-test <channel> --seconds 5 --frame gl.png    # real OpenGL path in an off-screen window
```

## How it works

```
GQL (public web client id) ──> channel info, playback access token, badges
usher.ttvnw.net ─────────────> multivariant HLS playlist -> qualities
libmpv (runtime-loaded) ─────> demux + (hardware) decode, renders into an OpenGL FBO
egui paint callback ─────────> blits that FBO into the window, no CPU copy
wss://irc-ws.chat.twitch.tv ─> anonymous IRC (justinfan), IRCv3 tags -> messages
7TV / BTTV / FFZ public APIs > emote sets; images fetched lazily, LRU texture cache
```

- `src/twitch`: GQL queries and usher playlist parsing (the same public flow
  [streamlink](https://github.com/streamlink/streamlink) uses).
- `src/player`: minimal libmpv bindings (`libloading`) with an OpenGL and a software render path.
- `src/chat`: IRCv3 parser, message model, WebSocket client with reconnect, tokenizer.
- `src/emotes`, `src/images`: emote providers and the texture cache.
- `src/ui`, `src/app.rs`: egui views and app state. Blocking I/O on a few threads, no async runtime.

Settings and the follow list live in one JSON file: `%APPDATA%\glint\config.json` on Windows,
`~/.config/glint/config.json` on Linux, `~/Library/Application Support/glint/config.json` on macOS.
glint has no telemetry and talks only to the services listed above.

## Legal

glint is an independent, unofficial project. It is not affiliated with, endorsed by, or sponsored
by Twitch Interactive, Inc. or Amazon. "Twitch" is a trademark of Twitch Interactive, Inc., used here
only to describe what the software is compatible with. glint uses publicly reachable endpoints in the
same way the official website does; you are responsible for using it in line with Twitch's Terms of
Service. 7TV, BetterTTV and FrankerFaceZ are independent third-party services.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). The packaged libmpv/FFmpeg builds carry their own
(L)GPL licenses.
