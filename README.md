# TWITCHY

A native Twitch viewer in a single process (plus a native child HWND for the video
surface). No WebView/WebView2, no Electron, no browser, no external player.

- **UI:** Rust `egui`/`eframe` (wgpu backend, Direct3D 12 on Windows).
- **Video:** `libmpv` (primary) or `libVLC` (fallback), both loaded in-process via
  `libloading`. With the child HWND, the player decodes with hardware acceleration
  (D3D11VA) and presents straight to the child window's swapchain; without an HWND,
  libVLC uses a vmem sink and a built-in wgpu WGSL shader converts I420 to RGB.
- **Chat:** native read-only Twitch IRC client (anonymous connection, no login, no
  sending) with badges and Twitch/BTTV/FFZ/7TV emotes.
- **Ad-blocking:** native equivalents of `pixeltris/TwitchAdSolutions` techniques
  implemented in the player worker — no browser hooks, userscripts, VPN, or
  external tools.

---

## Design: MIDNIGHT MASTER CONTROL

A late-night broadcast control room crossed with an editorial TV guide. Everything
on screen is painted through `src/theme.rs` with egui primitives; no default egui
widget chrome is visible.

### Palette tokens

| Token | Hex | Role |
| --- | --- | --- |
| `ink-0` | `#07060B` | Video well, input interior, fullscreen base |
| `ink-1` | `#0B0A10` | App canvas, topbar, fullscreen HUD bars |
| `chat-0` | `#0D0B13` | Chat rail background |
| `deck-0` | `#0E0C15` | Player deck bezel |
| `pod-0` | `#17131F` | Controls pod |
| `surface-1` | `#14111D` | Hero panel, stream cards, category tiles, masthead |
| `surface-2` | `#1B1728` | Hovered cards, secondary buttons, menus, pod controls |
| `surface-3` | `#272138` | Tooltips, pressed/selected rows, fallbacks |
| `slate` | `#08060D` | Stage background for tuning/paused/error/ad-break slates |
| `line-1` / `line-2` / `line-3` | `#241E33` / `#332B47` / `#5A4A7E` | Hairlines / borders / hover borders |
| `violet` / `purple` | `#9146FF` | Brand core, active underline, slider fill, play disc |
| `accent` | `#7B33F2` | Primary button fill (hover `#9146FF`, pressed `#6423CC`) |
| `purple-text` | `#B894FF` | Links and category labels (hover `#D5C0FF`) |
| `cream` | `#F0E5CF` | Editorial accent: eyebrows, indices, wordmark glyph, slate headlines |
| `live` | `#FF3B5C` | Tally dot, LIVE pill fill, fallback/error accent |
| `live-text` | `#FF8FA3` | Red status text on dark |
| `mint` | `#3DF5B0` | Healthy status text/dots (e.g. live edge ≤ 8 s, AD-BLOCK ACTIVE) |
| `amber` | `#FFC24B` | Warning / jump-to-live action / midroll handled |
| `text-hi` / `text-mid` / `text-lo` / `text-off` | `#F4F0FA` / `#C6BED9` / `#948BAA` / `#6B6280` | Text tiers; `text-off` is for disabled controls only |
| `chat-body` | `#E9E4F4` | Chat message text |
| `focus` | `#C6A6FF` | 2 px keyboard focus ring |

Semantics: red is reserved for the LIVE tally, error/fallback ad-break states and
live-edge delay above 20 s; violet marks brand, primary actions, active state and
links; mint/amber are status colors.

### Typography

Three embedded font families (`assets/fonts/`):

- **Silkscreen** (`silks`) / **Silkscreen Bold** (`silks-bold`) — short uppercase
  chrome labels only: eyebrows, pills, buttons, tabs, ranks, keycaps, footer,
  wordmark. Never used for titles, names, categories or prose.
- **VT323** (`vt`) — every readable line: stream titles, display names, category
  names, headings, counts, chat, slate copy, menu items. Original casing is kept.

Ellipses are real `…` placed by measured galley width (no character-count clipping).

### Radii, borders, elevation

- Radii: `4` (keycaps/tags) · `8` (buttons, inputs, category art, up-next thumbs,
  controls pod) · `10` (hero preview, masthead box art, up-next hover) · `12`
  (stream cards, category tiles, menus) · `14` (hero panel, masthead, player deck)
  · pill for LIVE pills, dots and tooltips. Native video rects are always square.
- Borders: 1 px by default; 2 px only for keyboard focus rings and active-tab
  underlines.
- A single 4 px hard offset shadow (`#050408`) is used only on the hero, the
  player deck, popovers (quality menu) and the toast. No background grid, no
  scanline overlay on photos; scanlines only appear inside stage slates.

### Breakpoints

| Token | Window width (logical px) | Topbar | Side margin | Streamer grid |
| --- | --- | --- | --- | --- |
| Wide | ≥ 1280 | 56 px | 24 px | 4 columns, gap 16 |
| Compact | 960–1279 | 52 px | 16 px | 3 columns, gap 12 |
| Narrow | < 960 | 48 px | 12 px | 2 columns, gap 12 |

---

## Home view

Global topbar (on every non-fullscreen route):

- Back arrow on non-Home routes (tooltip `Home` on Watch, `All categories` on
  Category).
- Clickable **Tally Block** logo (28 px, pixel glyph with a red tally pixel) and
  `TWITCHY // NATIVE` lockup; the `// NATIVE` suffix is hidden on Narrow.
- Channel deck search: `twitch.tv/` prefix, VT323 20 field with hint
  `channel or twitch.tv/…` (empty by default), Enter submits.
- Primary **WATCH** button. Invalid/empty input raises a styled toast at bottom
  center (auto-dismisses after 4 s).
- **CHAT** switch (tooltip `Chat (C)`).
- Optional `CPU n% · N MB` readout, shown only when `TWITCHY_DEBUG_STATS` is set.

Home content (one vertical scroll area, fixed 6 px scrollbar lane, scroll offset
remembered when returning from Watch or Category):

1. **Featured hero** — stream #1 with preview (`ON AIR` eyebrow, LIVE pill,
   `FEATURED // 01` tag), wrapped title, channel badge avatar, display name,
   clickable category link, viewer count, **WATCH NOW** button and a
   `MORE IN {category}` link.
2. **Up Next** (Wide only) — streams #2 and #3 (`UP NEXT // 02-03`) with thumbnail,
   rank, viewers, name and category; clicking a row watches that stream. On
   Compact/Narrow the Up Next column is dropped.
3. **Browse categories** rail — top 12 categories by live viewers as 3:4 box-art
   tiles with index, name (2 lines max) and viewer count. Horizontal scroll with
   chevron buttons that step one tile; hidden horizontal scrollbar.
4. **Live streamers** grid — stream #4 onward on Wide (ranks 04–24), #2 onward on
   Compact/Narrow (ranks 02–24). Each card: 16:9 preview with LIVE pill and
   viewer glass pill, hover play disc, channel-badge avatar, display name, rank,
   two-line title, and a clickable category link (opens Category without watching).
   Rows are virtualized; previews load lazily when a row enters the viewport.
   Header shows real counts and update age, an `UPDATING…` state, or
   `REFRESH FAILED · …` in amber while keeping existing content, plus a refresh
   icon button.
5. **Footer** — `TWITCHY // NATIVE`, channel/category counts and update age,
   `AUTO-REFRESH 60S · NATIVE HLS + IRC`.

States:

- **Initial loading:** layout-matched skeleton blocks (hero, rail, cards) with a
  staggered shimmer band capped at 20 fps (50 ms), only while the skeleton is on
  screen.
- **Empty directory:** `The studio is quiet.` panel with **REFRESH**.
- **Initial error:** `Signal lost.` panel with raw error text and **TRY AGAIN**.
- **Missing images:** flat `NO PREVIEW` block, monogram avatars / box-art tiles.
- **Refresh:** the directory (24 channels, 12 categories) is refreshed every 60 s
  in the background (stale-while-revalidate, no skeleton on background refresh).

---

## Category view

Opened from a rail tile, hero category link, card category label, or the Watch
header category link.

- Breadcrumb row with `ALL CATEGORIES` back control and a `LIVE STREAMS` micro
  label; the topbar also shows a back arrow.
- Masthead: 3:4 box art, `LIVE NOW / CATEGORY` eyebrow, category name, viewer
  count, `{n} live channels shown`, update age, and a **WATCH TOP STREAM** button
  (disabled until streams load). A decorative category index is shown on Wide.
- `Live in {Category}` grid using the same streamer cards, ranked from 01.
- Own loading skeleton (masthead + cards, same shimmer rules), empty panel
  (`Nobody is live in {Category} right now.` with **BROWSE CATEGORIES** /
  **REFRESH**), and error panel (`Couldn't load {Category}.` with **TRY AGAIN** /
  **ALL CATEGORIES**).
- Per-category cache with a 60 s refresh; cached categories render immediately and
  refresh in the background.
- Back (topbar arrow, breadcrumb, or Esc) restores the previous view and its
  scroll offset; opening a different category starts at the top. Opening a
  category from Watch suspends the player and Back resumes it.

---

## Watch view

Layout (windowed, chat on): a centered player block sized to fit the height, with
a full-height chat rail on the right.

- **Deck:** rounded `deck-0` bezel (radius 14, 1 px `line-2`, 4 px hard shadow,
  8 px padding on Wide / 6 px on Compact) containing the square `ink-0` stage with
  the 16:9 video (native child HWND when available, or the wgpu shader path).
  Logos/controls are never drawn over the playing video.
- **Controls pod:** inside the bezel below the stage (`pod-0`, radius 8, 48/44 px
  tall), always present across states; buttons disable rather than disappear:
  - Play/pause 36 px (primary violet when paused, secondary while playing).
  - Mute 32 px (muted state uses the live-soft tint).
  - Custom-painted volume slider (80 px Wide, 64 px otherwise; dropped when the
    pod is narrower than 600 px, leaving mute + keys/wheel).
  - Quality button showing the current quality label (e.g. `1080p60`, `AUTO`,
    no `Q:` prefix). It opens a real selectable list popup: a custom egui popup
    with checkmark and hover (Up/Down/Enter/Esc supported), or the owner-drawn
    native Win32 popup menu (`popup_menu.rs`) when the native video surface would
    cover the popup; non-Windows uses the egui popup.
  - **LIVE / GO LIVE:** outlined `● LIVE` when at the live edge; amber
    `GO LIVE -14s` when more than 8 s behind; amber `GO LIVE` when paused; a
    click resumes playback and jumps to the live edge.
  - Fullscreen toggle 32 px.
- **Header:** channel-badge avatar, display name, LIVE pill, viewer count,
  clickable category link, and a single-line ellipsized stream title whose full
  text appears on hover. Loading/error fallbacks are `Loading stream details…`
  (dim) / `Stream details unavailable`; LIVE/viewers/category stay hidden until
  known.
- **Status strip:** ad-block state, live-edge delay, debug-only A/V sync, and a
  `NATIVE HLS` marker at right (hidden when the block is narrower than 520 px).
  - Ad-block state: `OFF`, `ACTIVE` (mint), `MIDROLL HANDLED` / `ACTIVE` (amber
    while blocking), `FALLBACK · AUDIO MUTED` (red), `STANDBY` before telemetry.
  - Live edge: `-7s` mint for ≤ 8 s, amber for 9–20 s, red for > 20 s, `—` when
    unknown.
- **Slates** replace the video inside the stage (the HWND is hidden while a slate
  shows; the pod stays):
  - `Tuning in…` (resolving) / `Buffering…` (mid-playback stall) with animated
    5-bar tuner motif at 8 fps and a humanized status line.
  - `Paused.` with a clickable violet play disc (also resumes with Space).
  - `Signal lost.` with an antenna badge, wrapped error text (full string on
    hover) and **TRY AGAIN** / **BACK TO HOME**.
  - Ad break test card, with distinct variants: **midroll** (`AD BREAK //
    MIDROLL`, animated 5-bar test card, `Midroll intercepted.`, `AUTO-RESUME ON ·
    PLAYER MUTED`) and **fallback** (`AD BREAK // FALLBACK`, static bars,
    `Holding your seat.`, `AUDIO MUTED · AUTO-RESUME ON`). No fake countdown,
    progress bar or skip button.

### Fullscreen

- Playing and idle: pure video, fitted 16:9 on `ink-0`, cursor hidden, no bars.
- Any pointer or key input shows opaque HUD bars for 2.5 s: a 36 px top bar
  (avatar, display name, stream title when width ≥ 900 px, ad-block state, live
  edge, quality label) and a 52 px bottom bar with the same controls plus an `ESC`
  keycap (hidden below 1000 px width). The bars are opaque layout, not translucent
  overlays, and the video is resized once per show/hide.
- Paused in fullscreen shows the `Paused.` slate plus the bottom control bar;
  tuning, error and ad-break slates fill the whole window.
- Fullscreen is a borderless fullscreen window sized to the monitor (via eframe's
  `ViewportCommand::Fullscreen`), not an exclusive display-mode switch, so
  recording and HUD overlays keep working. Esc exits.

---

## Chat rail

- Width: 372 px Wide, 300 px Compact, 296 px Narrow. It sits below the topbar as
  its own right-hand panel with a 1 px left divider; it is **not** an overlay
  drawer. Below 960 px it is still a 296 px right-side panel, so the native video
  surface can never cover chat or controls.
- Header (44 px): `#channel`, a static state dot + label (`CONNECTED` mint,
  `CONNECTING`/`RECONNECTING` amber, `ERROR` red, `DISCONNECTED`), and a close
  icon that toggles chat off (`Hide chat (C)`). State label hides below 320 px.
- Tab/options row: `CHAT` and `INFO` tabs (2 px violet underline on active) and
  icon toggles for badges, timestamps and text size (S/M/L = 17/20/23 px; default
  M = 20 px). Preferences persist across channel changes.
- Transcript:
  - VT323 20 body, Twitch-colored usernames, `HH:MM` timestamps, inline badges
    (18 px) and native/BTTV/FFZ/7TV emotes.
  - Reply previews, `FIRST` tag for first-time chatters, bits, `/me` actions.
  - System rows (subs, raids, announcements, timeouts, deletions, clears,
    notices) use a tinted row plus a 2 px semantic left rail.
  - Empty state: `Waiting for chat…` / `Connecting to #channel over native IRC.`,
    which also covers connecting and error states with the header state dot/label.
  - Scrolling up more than 40 px from the bottom stops auto-stick and shows a
    `JUMP TO LATEST` pill above the footer; clicking it returns to the bottom.
  - No composer — chat is read-only.
- `INFO` tab: `CONNECTION` (state + detail), `TRANSCRIPT` (message count,
  providers), `PLAYER` (quality, ad-block, live edge, surface mode, wrapped status
  detail, and `A/V SYNC` only when `TWITCHY_DEBUG_STATS` is set).
- Footer (28 px): `READ-ONLY · NATIVE IRC · BTTV/FFZ/7TV`.
- Toggling chat off (C key, topbar switch, or rail close icon) aborts the IRC
  bridge task, drops the transcript, badges, emotes and chat textures, and stops
  chat-driven repaints; the player column expands to full width. Toggling works
  on Home/Category too and applies when a channel is opened.

---

## Keyboard shortcuts

Shortcuts are ignored while a text field has keyboard focus, and single taps
(held auto-repeat does not toggle).

| Key | Action |
| --- | --- |
| `Space` | Pause / resume (in Watch; active in Live, Paused and Tuning states) |
| `L` | Jump to live edge (Live / Paused) |
| `C` | Toggle chat rail on/off (global) |
| `F` | Toggle fullscreen (Watch view) |
| `Esc` | Exit fullscreen; in Category view go back; close the quality popup |
| `↑` / `↓` | Move selection in the custom quality popup |
| `Enter` | Confirm quality in the popup; submit the channel field when focused |

---

## Ad-blocking

Native implementation modelled on `pixeltris/TwitchAdSolutions` (vaft) inside the
playback worker (`src/adblock.rs`):

- **Detection:** polls the active media playlist about once per second and looks
  for Twitch's `stitched` ad signifier and `MIDROLL` markers.
- **Alternate player types:** when the main (`site`) stream is stitched, the
  channel is resolved through `embed`, `popout`, then `autoplay` player types.
  Instead of rewriting URLs inside an existing playlist, the worker requests a
  fresh GraphQL playback token and usher playlist for each player type, picks the
  same-resolution variant, and checks that playlist for a clean feed (no browser
  hooks or userscripts).
- **Switch and recovery:** a clean backup is loaded at the live edge while the
  main playlist is still polled every cycle, so playback returns to the main
  stream automatically once the ad ends.
- **Midroll handling:** if no clean backup exists but a clean backup is still
  playing, the break is marked `MIDROLL HANDLED` in amber while video stays
  visible; no overlay covers clean playing video.
- **Fallback:** when every stream is stitched, playback continues on the ad-marked
  stream but is muted and hidden behind the ad-break slate until the main playlist
  is clean again, then reloads at the live edge.
- **No fake UI:** no countdowns, progress bars or skip buttons.
- **Surface and status:** current state is shown in the status strip, fullscreen
  HUD and chat INFO tab.
- **Test hooks:** `TWITCHY_ADBLOCK_SIM=<secs>` pretends the main playlist is
  stitched for the first N seconds; adding `TWITCHY_ADBLOCK_SIM_ALL=1` makes
  backups look stitched too (exercises the fallback slate).

The same playlist poll also computes the live-edge delay (`X-SERVER-TIME` vs the
first `EXT-X-PROGRAM-DATE-TIME` and the player's `time-pos`).

Disable with `TWITCHY_ADBLOCK=off` (or `0`/`false`/`no`/`disabled`).

---

## Environment variables

Every `TWITCHY_*` variable read by the code (plus `WGPU_BACKEND`):

| Variable | Meaning | Default |
| --- | --- | --- |
| `TWITCHY_CHANNEL` | Open a channel immediately at startup (sanitized; invalid names ignored) | unset |
| `TWITCHY_QUALITY` | Initial quality for `TWITCHY_CHANNEL` (e.g. `1080p60`, `720p60`, `source`, `160p`); only read together with `TWITCHY_CHANNEL` | `best` |
| `TWITCHY_CHAT` | `off`/`0`/`false`/`no` starts with chat disabled | on |
| `TWITCHY_DEBUG_STATS` | Any value enables: topbar CPU/RAM readout, A/V sync in the status strip and chat INFO tab, GPU info and periodic UI frame/upload stats on stderr, mpv→VLC fallback notes | unset |
| `TWITCHY_PLAYER` | `vlc` bypasses libmpv and uses libVLC | unset (libmpv first) |
| `TWITCHY_NO_HWND` | Do not create the child video HWND; forces the libVLC vmem + wgpu shader path | unset |
| `TWITCHY_MPV_PATH` | Explicit path to `libmpv-2.dll` | search order below |
| `TWITCHY_MPV_OPTS` | Extra mpv options as whitespace-separated `name=value` pairs | none |
| `TWITCHY_MPV_LOG` | Enable libmpv terminal logging (`terminal=yes`, `msg-level=all=info`) | unset |
| `TWITCHY_VLC_PATH` | Explicit path to `libvlc.dll` | search order below |
| `TWITCHY_ADBLOCK` | `off`/`0`/`false`/`no`/`disabled` disables native ad-blocking | on |
| `TWITCHY_ADBLOCK_LOG` | Print ad-block detections, backup resolution and reload decisions to stderr | unset |
| `TWITCHY_ADBLOCK_SIM` | `<seconds>`: developer test hook — pretend the main playlist is stitched for N seconds | unset |
| `TWITCHY_ADBLOCK_SIM_ALL` | With `TWITCHY_ADBLOCK_SIM`, also treat backup streams as stitched (forces fallback) | off |
| `WGPU_BACKEND` | Overrides the wgpu backend; on Windows the app sets `dx12` if unset (avoids crashes in some Intel Vulkan drivers) | `dx12` on Windows |

---

## Building & running

Requirements: a Rust toolchain with edition 2024 support, and on Windows a
64-bit GNU (MinGW/UCRT) toolchain. If multiple MinGW toolchains are on the
machine (for example 32-bit MinGW alongside UCRT64, or WinLibs UCRT), put the
64-bit UCRT one first:

```powershell
# Example for MSYS2 UCRT64; use your WinLibs UCRT bin directory if you use WinLibs
$env:PATH = "C:\msys64\ucrt64\bin;$env:PATH"

cargo build --release
cargo run --release
```

The window title is `TWITCHY // NATIVE`; default size is 1024×600 logical,
minimum 720×440 logical, centered.

### Runtime player libraries

`libmpv` (primary):

- Lookup order: `TWITCHY_MPV_PATH`, `libmpv-2.dll` / `mpv-2.dll` next to
  `twitchy.exe`, `%LOCALAPPDATA%\Programs\Stream Tube\libmpv-2.dll`,
  `%LOCALAPPDATA%\Programs\mpv\libmpv-2.dll`, `%ProgramFiles%\mpv\libmpv-2.dll`,
  then bare `libmpv-2.dll` / `mpv-2.dll` via the loader search path.
- Options include `vo=gpu`, `gpu-api=d3d11`, `gpu-dumb-mode=yes`,
  `hwdec=auto-safe`, `video-sync=audio`, `framedrop=vo`, volume 80.

`libVLC` 3.x (64-bit fallback, used if libmpv fails/loads unavailable or
`TWITCHY_PLAYER=vlc`):

- Lookup order: `TWITCHY_VLC_PATH`, `%ProgramFiles%\VideoLAN\VLC\libvlc.dll`,
  `%ProgramFiles(x86)%\VideoLAN\VLC\libvlc.dll`, bare `libvlc.dll`.
- Uses hardware decoding (`--avcodec-hw=any`), 1 s network cache and late-frame
  dropping. With no HWND it outputs I420 planes through the vmem callbacks and the
  wgpu shader pipeline (`src/video.rs`); this path passes frames through system
  memory and costs more CPU than the native surface.

Fonts (`assets/fonts/*.ttf`) and `assets/twitch-badges.json` are embedded at
compile time.

### Bandwidth

Source 1080p60 needs roughly 8.5 Mbit/s and 720p60 about 3.5 Mbit/s. On slower
lines, pick a lower quality from the quality button popup or launch with
`TWITCHY_CHANNEL` + `TWITCHY_QUALITY`.

---

## Architecture / file map

| File | Purpose |
| --- | --- |
| `src/main.rs` | Entry point; sets `WGPU_BACKEND=dx12` on Windows if unset, configures title/size/min size, runs eframe |
| `src/app.rs` | App shell: Home/Category/Watch routes, directory and category caches (60 s stale-while-revalidate), topbar, key handling, quality popup and toast, watch/playback/chat wiring, wake scheduling, chat repaint coalescing |
| `src/app/watch.rs` | Windowed watch layout: chat rail (header, tabs, INFO diagnostics, footer), watch header, status strip, player deck, custom controls pod, native surface sync while live |
| `src/app/stage.rs` | Watch stage state machine (Live/Tuning/Paused/Error/AdBreak), state slates, fullscreen HUD and slates, ad-block status mapping, live-edge formatting/colors |
| `src/home.rs` | Home and Category views: hero, Up Next, category rail, virtualized streamer grid, footer, skeletons/shimmer, empty/error panels, scroll memory |
| `src/theme.rs` | Design system: palette tokens, embedded fonts and text helpers, breakpoints, icon set and painter primitives (Tally Block, buttons, switches, slider, pills, shadows, scanlines, corner marks, tuner bars) |
| `src/chat.rs` | Read-only anonymous Twitch IRC client: IRCv3 tags, badge resolution (`assets/twitch-badges.json`), native/BTTV/FFZ/7TV emotes, sub/raid/announcement/timeout/delete/clear events, per-channel `ChatHub` |
| `src/chatview.rs` | Chat transcript renderer: cached hand layout with inline badge/emote atoms, system rows, reply previews, `FIRST`/bits, empty state, `JUMP TO LATEST` pill, S/M/L sizes |
| `src/twitch.rs` | Twitch GraphQL queries/parsers for the directory (24 channels, 12 categories), category streams and channel info; channel-name sanitizing; preview/box-art URL sizing |
| `src/hls.rs` | GraphQL playback tokens and usher URL resolution; master playlist parsing, variant selection, server-time parsing |
| `src/adblock.rs` | Native ad-block watcher: stitched/midroll detection, alternate player types (`embed`, `popout`, `autoplay`), backup selection, fallback state, playlist media stats |
| `src/mpv.rs` | libmpv worker: DLL loading, D3D11VA decode to the child HWND, ad watcher integration and reloads, commands, telemetry |
| `src/vlc.rs` | libVLC worker and fallback: DLL loading, playback session, commands/events, quality options, telemetry, HWND or vmem output; `Playback` control handle |
| `src/video.rs` | wgpu WGSL renderer for libVLC I420 frames (no-HWND fallback only) |
| `src/win_surface.rs` | Win32 child HWND `VideoSurface` embedded in the eframe window: create, show/hide, set bounds; extracts the parent HWND |
| `src/popup_menu.rs` | Owner-drawn native Win32 popup menu for the quality selector (used when the native child video surface is present; unavailable on non-Windows) |
| `src/images.rs` | Async image cache: 3 worker threads, `Thumbnail`/`Category`/`Avatar` (LINEAR, Triangle resize at decode) and `Badge`/`Emote` (NEAREST), photo-texture eviction bound, failed-request cache, chat asset drop |

---

## Performance notes

- **Event-driven UI:** the UI requests a repaint after at most 1000 ms normally
  (directory/refresh bookkeeping, stats tick). No continuous animation runs while
  idle on Home or while windowed video plays on the native surface.
- **Native windowed video:** decoding and presentation run in the player thread
  and the child HWND, so egui does not repaint per video frame. Child surface
  bounds are changed at the start of the next frame after the parent has presented
  the new layout (prevents the video covering chat while chat is toggling).
- **Skeleton shimmer:** 50 ms wake (20 Hz cap) only while an initial loading
  skeleton is visible; stop on data, error or route change.
- **Tuner bars / midroll test card:** 125 ms wake (8 Hz) only while that state is
  active. Paused, error and fallback-ad slates are static.
- **Fullscreen HUD:** 200 ms wake only while HUD bars are visible (or paused in
  fullscreen); once hidden while playing, the wake returns to 1000 ms. Show/hide
  triggers one discrete video resize, not animated resizing.
- **Chat:** the bridge drains bursts and coalesces repaints to at most about
  16 Hz (60 ms). Transcript layouts are cached per message and rebuilt only when
  width, size, badge/timestamp toggles or removing/adding chat changes them.
  Turning chat off stops IRC and drops chat textures.
- **Images:** loaded on background threads, never blocking a frame. Photos use
  LINEAR filtering and resize once off the UI thread; badges/emotes stay NEAREST.
- **Debug stats:** `TWITCHY_DEBUG_STATS=1` shows process CPU and working-set RAM in
  the topbar (sampled once a second with `GetProcessTimes` /
  `K32GetProcessMemoryInfo` on Windows) and prints UI frame stats to stderr. No
  other mode shows it.

---

## Tests

```powershell
cargo test --release
```

As of the redesign merge, `cargo test --release` passes **29 passed, 1 ignored**
(the ignored test `chat::tests::live_twitch_chat_connects` connects to live Twitch
IRC and emote APIs). Run ignored live checks with:

```powershell
cargo test --release -- --ignored --nocapture
```

Unit tests cover HLS/usher URL and playlist parsing, Twitch GraphQL directory
parsing, ad-block signifier/midroll/state-machine logic, IRC parsing and badge
fallbacks, and app logic (stage ordering, live-edge thresholds, wake delay,
quality labels, audio snapshots, number/byte formatting, humanized status).
