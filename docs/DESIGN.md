# glint design language

glint shows other people's live video, so the interface steps back: the stream's own picture
underneath, one sheet of frosted glass per job, plenty of air, one accent. This file is the
contract for anything drawn in `src/ui/`. Tokens live in `src/ui/theme.rs`; the glass is in
`src/ui/glass.rs`; icons, pills and buttons in `src/ui/widgets.rs`.

## Principles

1. **The stream is the image.** The window background is the channel you are looking at: its
   live thumbnail while it is live, its offline banner when it is not. On the home screen it is
   the biggest live channel you follow. Before anything has loaded, a calm built-in gradient
   (deep night with one low amber glow) stands in.
2. **Glass sits on that picture.** Panels sample a blurred copy of it, so the colour of the
   stream bleeds through the chat pane and the cards. The video itself is never blurred.
3. **One light source, used once.** Glass gets one soft sheen at its top and a 1 px light edge.
   No scattered glows, no coloured blobs, no neon.
4. **One accent.** Amber `#F5B83D` marks the primary action (Follow, Watch now, Open in
   browser, send) and the active state (Low latency on, focus, the text cursor). Red `#E84142`
   is only for "live" and for errors. Everything else is white, grey and glass.
5. **Dark only.** Video wants a dark room, and Twitch thumbnails are mostly dark. glint has no
   light theme on purpose.
6. **Short, soft motion.** Hover fades take 120-150 ms; cards lift 2 pt; the backdrop crossfades
   in 450 ms when the channel changes. Nothing bounces.

## Color tokens

| Token | Value | Use |
|---|---|---|
| `TEXT` | `#F1F2F4` | primary text (>= 7:1 on glass) |
| `MUTED` | `#B8BDC6` | secondary text, meta, hints (>= 4.5:1 on glass and on controls) |
| `ACCENT` | `#F5B83D` | primary action, active state |
| `ON_ACCENT` | `#1A1406` | text on the accent (10.3:1) |
| `LIVE` | `#E84142` | live dot and pill, errors |
| `GROUND` | `#0D0E12` | under everything when there is no picture |
| `BG_VEIL` | black 31% | over the window background picture |
| `VEIL` | black 43% | over the frosted picture under glass |
| `GLASS_SAMPLE` | grey 225 | multiplies the frosted picture |
| `GLASS` | `#08090B` at 43% | panel tint |
| `GLASS_DENSE` | `#13141A` at 88% | title bar chips, dialog, menus |
| `GLASS_EDGE` | white 12% | the 1 px edge |
| `SURFACE` | white 7% | raised tiles inside glass (the sign-in code) |
| `CONTROL` | white 7% | pills, fields, round player buttons |
| `CONTROL_EDGE` | white 6% | hairline around controls |
| `HAIRLINE` | white 6% | dividers |

`theme::tests` checks text contrast over a black, a purple and a white frame, which covers what
a blurred stream can look like. Chat name colours keep the colour the user picked on Twitch;
dark ones are lifted until they reach 4.5:1 (`theme::name_color`).

## Glass

egui has no backdrop blur, so the blur is baked once per picture, never per frame:

1. When the backdrop URL changes, the image is fetched on the network pool, reduced to 256 px
   on its long side and blurred twice: softly (gaussian sigma 3) for the window background,
   and heavily (half size, sigma 9, about 90 px on a 1280 pt window) for glass. The heavy copy gets
   +20% saturation and is pulled 30% toward `GROUND`, which caps highlights so text stays
   readable over a white studio wall. Both are uploaded as textures; the last eight are kept.
2. The soft copy is drawn "cover"-fitted to the window, under `BG_VEIL`.
3. A glass pane is a rounded `RectShape` textured with the heavy copy. Its UVs come from the
   same cover mapping, for exactly the screen area the pane covers, so the pane shows the part
   of the picture behind it.
4. On top: `VEIL`, the `GLASS` tint, a white sheen fading over the top 40% of the pane, and the
   1 px `GLASS_EDGE`. Under it: a soft shadow (y 20, blur 56).

Per frame this is a handful of textured quads. The video is painted square (libmpv renders
into a rectangle) and its corners are rounded by covering them with a small mesh of the same
background picture.

Before the first video frame, and when playback fails, the video area shows the channel's
latest thumbnail (or offline banner) as a poster instead of a black rectangle.

## Type

Inter 4.1 (variable, OFL), embedded and cut to Latin, Greek and Cyrillic (`assets/fonts`).
Weights come from the `wght` axis; the system font provider stays the fallback for emoji and
other scripts in chat. Sizes of 20 pt and up get -2% letter spacing.

| Role | Size / weight |
|---|---|
| Featured channel name | 34 / 600 |
| Section title ("Following") | 22 / 600 |
| Dialog title | 26 / 600 |
| Channel name on the watch card | 19 / 600 |
| Card title | 15 / 600 |
| Body, chat | 13.5-14 / 400; chat names 600 |
| Meta, pills | 11-13 / 500-680 |

## Spacing and shape

Spacing scale: 4, 8, 12, 16, 20, 24. The window has a 16 pt margin around the panes and a 16 pt
gap between them; home content has 28 pt of padding inside its pane.

| Radius | Value | Use |
|---|---|---|
| Card | 28 | sign-in dialog |
| Panel | 22 | home pane, chat pane, watch card |
| Tile | 16 | thumbnails, the video, the code tile (hero: 20) |
| Control | 14 | menus, combo boxes |
| Pill | full | chips, pills, buttons, the chat composer |

## Window chrome

The window has no system decorations (`glint --system-titlebar` brings them back). glint draws
a 56 pt title bar on the picture: the `glint` chip (home), the search pill, the account chip
and a chip with minimize, maximize/restore and close (close turns red on hover). Dragging the
bar uses the system move loop (`StartDrag`), so Windows snap keeps working; double-click
maximizes. Invisible 5 pt edges and 14 pt corners start a system resize (`BeginResize`). In
fullscreen there is no chrome at all, only the video.

## Components

- **Hero**: the featured channel's thumbnail, sharp, full width, a left-to-right scrim, the
  name, title and meta, and one accent "Watch now" button.
- **Cards**: a rounded 16:9 thumbnail with frosted "LIVE" and viewer pills over the image, then
  avatar, name, title and game. On hover the thumbnail brightens and lifts.
- **Frosted pills**: black 59% with a white 11% edge, for text over pictures.
- **Round buttons**: soft discs for player controls, accent for send, quiet in the title bar.
- **Composer**: a pill-shaped field with the round accent send button inside it.
- **Sign-in dialog**: dense glass card, numbered steps, the code on a raised tile, "Open in
  browser" as the primary action and "Copy code" next to it.

## Checking a change

```sh
GLINT_WRITE_SCREENS=1 cargo test --test screens          # offline screens, fixture data
cargo test --test screens -- --ignored live_screens      # real channels, real video (libmpv)
```

The offline screens use CC0 photos from `tests/fixtures` as stand-in thumbnails. Look at every
written PNG in `docs/screens` before committing.
