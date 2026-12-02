<p align="center">
  <img src="docs/art/banner.png" width="800" alt="glint, a native Twitch desktop client: the home screen with a featured live channel and followed channels, in a dark window over a blurred arena">
</p>

<h1 align="center">glint: a lightweight native Twitch desktop client in Rust</h1>

<p align="center">
  Watch Twitch live streams with chat in one native window, next to your game.<br>
  Written in Rust with egui and libmpv. No Electron, no WebView, no browser engine.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-F5B83D?labelColor=1A1B20" alt="License: GPL-3.0-or-later"></a>
  <a href="https://github.com/azorkai/glint/releases/latest"><img src="https://img.shields.io/github/v/release/azorkai/glint?label=release&amp;color=F5B83D&amp;labelColor=1A1B20" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-F5B83D?labelColor=1A1B20" alt="Platforms: Windows, macOS, Linux">
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/built%20with-Rust-F5B83D?logo=rust&amp;logoColor=white&amp;labelColor=1A1B20" alt="Built with Rust"></a>
</p>

**glint is an unofficial, open-source Twitch desktop app for Windows, macOS and Linux.** It plays
Twitch streams with hardware-decoded video inside its own window and shows live chat with Twitch,
7TV, BTTV and FFZ emotes. It is a lightweight alternative to keeping a twitch.tv browser tab open
while you play.

## Resource use

Measured with `scripts/measure.ps1`: one live channel at 1080p60 (source), chat panel open,
60 s average after a 45 s warm-up. Windows 11, Ryzen 5 5600X, RTX 3060 Ti, release build,
default settings (hardware decoding picked `nvdec`). Two runs.

| | RAM (working set) | Private memory | CPU (% of one core) |
|---|---|---|---|
| **glint 0.1.0** | 278 / 283 MB | 746 / 753 MB | 25 / 31 % |
| Chrome, twitch.tv tab | not measured yet | not measured yet | not measured yet |

The browser row stays empty until it is measured on the same machine and stream; nothing here is
estimated. To reproduce it, play the same channel in a browser window with a single twitch.tv tab
and run `./scripts/measure.ps1 -Process chrome` (it sums all processes of that browser).

Where glint's memory goes today: decoding without any window (`glint --probe`) takes about 220 MB
private; most of the rest is the OpenGL driver and mpv's GPU renderer. A Direct3D 11 render path on
Windows is on the roadmap.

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
- **Chat**: badges, name colors, Twitch emotes plus **7TV, BTTV and FFZ** channel and global
  emotes, links, mentions, moderation (deleted messages and timeouts disappear). Read anonymously,
  or send messages as yourself after signing in.
- **Sign in with Twitch** (optional, OAuth device code): imports the channels you follow and lets
  you chat. See [Sign in with Twitch](#sign-in-with-twitch).
- **Home screen**: your follow list (saved locally, plus your Twitch follows when signed in) with
  live status and thumbnails, plus a "live now" row. Right-click a card to follow or unfollow.
- Fullscreen (`F` or double-click), play/pause (`Space`), mute (`M`), resizable chat, hide chat.
- **A calm, dark interface**: frosted glass panels over a blurred copy of the channel's own
  picture (live thumbnail or offline banner), a featured channel on the home screen, rounded
  video, one amber accent, Inter as the UI font, and glint's own title bar.
  See [Screens](#screens) and [docs/DESIGN.md](docs/DESIGN.md).
- Memory-bounded caches: emotes are fetched at 1x, decoded off the UI thread, kept as small textures
  with LRU eviction; raw image bytes are never kept. Chat keeps the last 300 lines.

Ad breaks are not skipped: during them Twitch serves its "Commercial break in progress" slate,
which glint plays like any other video.

Not yet (roadmap):

- Twitch emotes in your own sent messages (they show as text until Twitch echoes the message back
  to others; 7TV / BTTV / FFZ emotes already render).
- Animated emotes (first frame is shown today), emote picker, chat search.
- Twitch low-latency HLS prefetch segments (needs a small local HLS proxy).
- Direct3D 11 render path on Windows (libmpv supports it) to cut driver memory.
- VODs and clips, multiple streams at once, picture-in-picture.

## Screens

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/screens/watch.png" alt="glint watching a live stream with chat"><br><sub>Watching a live stream with chat (real channel)</sub></td>
    <td align="center" width="50%"><img src="docs/screens/home.png" alt="glint home screen with a featured live channel and followed channels, real Twitch channels"><br><sub>Home (real channels)</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/screens/offline-watch-signed-in.png" alt="glint watch view signed in, with video, channel card and chat composer, using fixture data"><br><sub>Signed in, watching (fixture data)</sub></td>
    <td align="center" width="50%"><img src="docs/screens/offline-home.png" alt="glint home screen with a featured channel and a Following row, using fixture data"><br><sub>Home (fixture data)</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/screens/offline-watch.png" alt="glint watch view reading chat anonymously, with colored chat names, using fixture data"><br><sub>Watching without an account (fixture data)</sub></td>
    <td align="center" width="50%"><img src="docs/screens/offline-signin.png" alt="glint sign-in dialog showing a Twitch device code and numbered steps"><br><sub>Sign in with a device code</sub></td>
  </tr>
</table>

`home.png` and `watch.png` are real channels with real video and chat, rendered offscreen by an
ignored test (`cargo test --test screens -- --ignored live_screens`). The others use made-up
channels and CC0 photos as stand-in thumbnails (`GLINT_WRITE_SCREENS=1 cargo test --test screens`).

egui has no backdrop blur, so glint blurs a small copy of the channel's thumbnail once, when
the channel changes, and each glass panel samples that copy at the screen position it covers.
The video itself is never blurred. Colours, type, spacing and the glass recipe are in
[docs/DESIGN.md](docs/DESIGN.md); font and photo credits in [assets/CREDITS.md](assets/CREDITS.md).

## Sign in with Twitch

Signing in is optional. Without an account glint plays streams, reads chat anonymously and keeps
your follow list on your computer. Sign in when you want to:

- import the channels you follow on Twitch (they appear under *Following* next to the ones you
  added in glint, and are re-imported every 15 minutes while the home screen is open),
- see which of them are live straight from your account,
- send chat messages as yourself.

> Sign-in ships enabled in the next release. Until then, when building from source set
> `GLINT_CLIENT_ID` (see the end of this section); without a client id the sign-in buttons are
> hidden and glint works anonymously.

Click **Sign in with Twitch** in the top right corner. glint shows a short code; open
[twitch.tv/activate](https://www.twitch.tv/activate) (the **Open in browser** button does that),
log in to Twitch there if needed, enter the code and approve. Your password never goes through
glint. This is Twitch's OAuth device code flow for public apps: glint ships a public client id and
no client secret.

<p align="center">
  <img src="docs/screens/offline-signin.png" alt="glint sign-in dialog with a device code" width="640">
</p>

glint asks for these scopes and nothing else:

| Scope | Used for |
|---|---|
| `user:read:follows` | the channels you follow, and which of them are live |
| `chat:read` | reading chat logged in as you |
| `chat:edit` | sending chat messages |

**Where the tokens are.** The access and refresh tokens are kept in your operating system's
credential store (Windows Credential Manager, macOS Keychain, Secret Service on Linux) under the
name `glint`. They are never written to `config.json` or to logs. glint validates the token at
startup and every hour while it runs, refreshes it when it expires, and asks you to sign in again
if Twitch no longer accepts it (Twitch expires an unused session of a public app after 30 days).

**Signing out.** Click your name in the top right corner, then **Sign out**. glint revokes the token
at Twitch, deletes it from the credential store, removes the imported follows (channels you added
yourself stay) and reconnects chat anonymously. You can also remove glint's access on twitch.tv
under *Settings > Connections*.

Good to know:

- Channels you follow on Twitch cannot be unfollowed from glint (Twitch's API has no unfollow);
  unfollow them on twitch.tv and glint drops them at the next import.
- Messages are sent over the same chat connection glint reads from. Slow mode is checked before a
  message leaves; when Twitch refuses one (emote-only, followers-only, subscribers-only, a ban or
  timeout, a duplicate) its reason is shown under the chat box. Of the chat commands only `/me` is
  supported.
- `GLINT_CLIENT_ID` replaces the built-in client id, e.g. for a fork: register an application of
  type *Public* at [dev.twitch.tv](https://dev.twitch.tv/console/apps) (any OAuth redirect URL,
  such as `http://localhost`, will do; the device flow does not use it).

## Install

- **Windows**: download `glint-<version>-windows-x64.zip` from the
  [latest release](https://github.com/azorkai/glint/releases/latest), extract it and run `glint.exe`
  (`libmpv-2.dll` is included). Building yourself: put `libmpv-2.dll` next to `glint.exe` (see
  [libmpv on Windows](#libmpv-on-windows)).
- **macOS**: `brew install mpv` (glint looks in `/opt/homebrew/lib` and `/usr/local/lib`, and in
  `glint.app/Contents/Frameworks` for a bundled build).
- **Linux**: install libmpv from your distribution, e.g. `sudo apt install libmpv2` (Debian/Ubuntu),
  `sudo pacman -S mpv` (Arch), `sudo dnf install mpv-libs` (Fedora).

Advanced: `GLINT_MPV_OPTS="key=value;key=value"` passes extra options to mpv.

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
git clone https://github.com/azorkai/glint
cd glint
cargo build --release
# Windows: copy libmpv-2.dll into target/release/
./target/release/glint
```

Tests: `cargo test` runs the unit tests and renders the UI headlessly with
[egui_kittest](https://crates.io/crates/egui_kittest) (no window is opened).

`glint --system-titlebar` starts with the system window frame instead of glint's own title bar.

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
wss://irc-ws.chat.twitch.tv ─> IRC chat, anonymous (justinfan) or as you; IRCv3 tags -> messages
7TV / BTTV / FFZ public APIs > emote sets; images fetched lazily, LRU texture cache
id.twitch.tv (signed in) ────> device code sign-in, token validate / refresh / revoke
api.twitch.tv/helix (signed in) > your profile, followed channels, followed live streams
```

- `src/twitch`: GQL queries and usher playlist parsing (the same public flow
  [streamlink](https://github.com/streamlink/streamlink) uses).
- `src/player`: minimal libmpv bindings (`libloading`) with an OpenGL and a software render path.
- `src/chat`: IRCv3 parser, message model, WebSocket client with reconnect, tokenizer.
- `src/auth`: device code sign-in, token life cycle, Helix calls, OS credential store.
- `src/emotes`, `src/images`: emote providers and the texture cache.
- `src/ui`, `src/app.rs`: egui views and app state. Blocking I/O on a few threads, no async runtime.

Settings and the follow list live in one JSON file (sign-in tokens do not, see above): `%APPDATA%\glint\config.json` on Windows,
`~/.config/glint/config.json` on Linux, `~/Library/Application Support/glint/config.json` on macOS.
glint has no telemetry and talks only to the services listed above.

## FAQ

**Is there an official Twitch desktop app?**
No. Twitch discontinued its desktop app, so on a PC the official way to watch is the website.
glint is an unofficial native Twitch desktop client that fills that gap.

**How much memory does glint use?**
About 280 MB working set while playing a 1080p60 stream with chat open (measured above). Decoding
alone takes about 220 MB; most of the rest is the GPU driver and renderer.

**Do I need a Twitch account?**
No. Watching streams and reading chat work without an account. Signing in is optional: it imports
the channels you follow and lets you send chat messages (see
[Sign in with Twitch](#sign-in-with-twitch)).

**Does glint block ads?**
No. Ad breaks play as Twitch serves them.

**Which platforms are supported?**
Windows, macOS and Linux. Windows is tested today; macOS and Linux builds use the same code and a
system libmpv.

**How is glint different from Chatterino or Streamlink?**
Chatterino is a chat-only client and Streamlink hands the video to an external player. glint shows
video and chat together in one native window.

## Legal

glint is an independent, unofficial project. It is not affiliated with, endorsed by, or sponsored
by Twitch Interactive, Inc. or Amazon. "Twitch" is a trademark of Twitch Interactive, Inc., used here
only to describe what the software is compatible with. glint uses publicly reachable endpoints in the
same way the official website does; you are responsible for using it in line with Twitch's Terms of
Service. 7TV, BetterTTV and FrankerFaceZ are independent third-party services.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). The packaged libmpv/FFmpeg builds carry their own
(L)GPL licenses. The embedded Inter font is under the SIL Open Font License 1.1, and the test
fixture photos are CC0; see [assets/CREDITS.md](assets/CREDITS.md).
