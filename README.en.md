# tun2proxy GUI

**English** | [中文](README.md)

A cross-platform desktop front end for [tun2proxy](https://github.com/tun2proxy/tun2proxy), written in Rust. The UI is built on nsh (Native Shell: unstyled native components plus an engine, drawn with Direct2D) with no WebView; the look is nsh's default shadcn/ui neutral theme (light / dark / follow the system), with every colour and radius taken from the theme tokens in `themes/default.json`.

The layout and interaction model were inspired by [Paper-Dragon/tun2proxy-gui](https://github.com/Paper-Dragon/tun2proxy-gui), then rebuilt around "multiple proxy profiles + one-click start/stop".

![Dashboard](assets/screenshots/dashboard-en.png)

*English UI (Dashboard): navigation and service state always in the sidebar; live traffic and routing, current profile and runtime options on the right.*

![Split routing](assets/screenshots/split-en.png)

*English UI (Split routing): master switch and status, list update time, recent decisions, and the built-in lists you can switch off row by row.*

## Features

- **Multiple proxy profiles**: keep as many as you like (home / office / a throwaway node), switch between them from a list, and create, duplicate, delete or rename them. The selected profile is what the tunnel starts with.
- **One-click start/stop**: the sidebar always shows the service state plus a start/stop button, so you can tell at a glance whether the tunnel is up.
- **China IP / domain direct routing**: a built-in snapshot of Chinese domains, IPv4 and IPv6 ranges decides what goes out over your local network and what keeps using the upstream proxy. Subnets this machine's adapters sit on, plus the built-in Sangfor authentication portal range, count as direct too, every built-in list row can be switched off on its own, and it coexists with both SOCKS5 and TProxy modes.
- **Online list updates**: one click on the split page re-aggregates the China IP and domain lists from APNIC and v2fly (showing the data date and entry counts), and "Restore" falls back to the built-in snapshot. Changes apply immediately —no tunnel restart.
- **Recent decisions**: the splitter writes one line per connection (direct / proxied / failed), and the dashboard carries the counts plus a trend chart, so you can see which connection went where.
- **Leftover process and adapter cleanup**: on startup the app first ends any `tun2proxy-bin` process left behind by a killed run — only the binary this app downloaded, never a tun2proxy installed elsewhere — and waits for it to really exit, then removes the `t2p_*` Wintun adapters, including non-present device nodes that never show up in "Network connections". The order matters: while an orphan still holds its adapter the adapter reports as Up, and none of them can be removed. Wintun adapters belonging to other VPNs are never touched.
- **Managed tun2proxy**: on first run, hit "Download and install" and the app fetches the official binary for your platform from GitHub Releases, verifies its SHA-256 and unpacks it into its own data directory. Later you can "Check for updates" and swap it in place — no need to ship a new GUI release.
- **Full option coverage**: upstream proxy (`socks5://` / `socks4://` / `http://`), DNS strategy (direct / virtual IP / over TCP, virtual IP by default), DNS servers, virtual address pool, bypass ranges, TUN adapter name (empty means a random `t2p_xxxxxxxx` each start), MTU, TCP/UDP timeouts, max sessions, IPv6 (on by default), auto route setup, UDPGW and log level.
- **Live log**: the child process's stdout/stderr is streamed straight into the window, and can be cleared with one click.
- **Proxy reachability check**: fill in the upstream URL, hit "Test", and the app opens a TCP connection and performs one handshake for the given protocol (SOCKS5 greeting / HTTP `CONNECT`). "Nothing is listening on that port", "the proxy wants authentication" or "connected, but the protocol is wrong" is written right on that row — no need to start the tunnel and guess from logs. Every row of the profile list carries a check icon of its own (testing that profile's address), and "Check all" in the top-right runs one round over every profile. Results are keyed **by address**: switching profiles or editing the URL goes back to "not checked yet" instead of showing an older result.
- **Pre-flight before start**: pressing "Start" runs the same handshake probe first. If the proxy is unreachable the app explains why in a dialog and does **not** launch the core, instead of spawning a tun2proxy that is bound to fail.
- **Visible progress when starting or stopping**: the next frame after pressing "Start" / "Stop" dims the whole window with a spinner and one line naming the step being waited on (probe, clearing leftover adapters, starting the splitter, launching the child), and it stays until the action has an outcome. The sidebar button is greyed out meanwhile, so a double click cannot start two pre-checks.
- **Chinese and English UI**: pick "Follow system / 中文 / English" in Settings —or click the "Language" cell at the bottom of the sidebar — applied immediately. Every string lives in code as `t("中文", "English")`, so there is no separate translation file to maintain.
- **Live traffic and routing**: two stacked column charts on the dashboard (nsh's own `plot` component). Live traffic is one column per second over the last two minutes, direct at the bottom and proxied on top, so the total height is that second's download; routing is one column per two seconds, stacked by direct / proxied / failed. The legends carry the current rates and this run's counters, and the Program page lists every decision.
- **System tray**: a tray icon is always present, with a tooltip that follows the service state. Its context menu can start, stop, show the window or quit; double-clicking the icon brings the window back.
- **Automatic elevation**: on Windows, if the app is not running as administrator it asks and then relaunches itself through UAC. On macOS/Linux it explains that root is required (on Linux you can enable "no root" mode to run inside a user namespace instead).

## Project layout

```
src/
├─ main.rs         Startup: privileges → DPI → config → engine → window
├─ core/           UI-independent core (no GUI framework dependency, testable on its own)
│  ├─ mod.rs       Module docs and re-exports
│  ├─ paths.rs     Where config / downloads / logs live
│  ├─ config.rs    Read, validate and convert proxy profiles into CLI args
│  ├─ binary.rs    Download / verify / unpack the official tun2proxy binary
│  ├─ engine.rs    Spawn the child process, collect logs, track state and progress
│  ├─ elevate.rs   Administrator / root detection and Windows auto-elevation
│  ├─ probe.rs     Upstream proxy reachability check (TCP + SOCKS5 / HTTP handshake)
│  ├─ traffic.rs   Sample TUN adapter byte counters by name (Windows interface table / /sys)
│  ├─ orphans.rs   End leftover tun2proxy-bin processes before start (Windows ToolHelp)
│  ├─ adapters.rs  Remove leftover t2p_* tunnel adapters before start (Windows SetupAPI)
│  ├─ split/       China-traffic direct routing
│  │  ├─ service.rs  Local SOCKS5 splitter: decisions, direct / proxied, counters and trend
│  │  ├─ rules.rs    Rules and matchers (domain suffix / keyword / CIDR)
│  │  ├─ library.rs  List aggregation: built-in snapshot + downloads + custom rules + per-row switches
│  │  ├─ builtin.rs  The list snapshot compiled into the binary
│  │  ├─ update.rs   Download and aggregate lists from APNIC + v2fly
│  │  ├─ outlet.rs   Detect and bind the direct-outlet adapter
│  │  ├─ upstream.rs Upstream proxy protocols (SOCKS5 / HTTP CONNECT)
│  │  ├─ ipset.rs    IP range set
│  │  └─ settings.rs Split settings
│  ├─ tray.rs      Tray icon (Windows: a dedicated message window + Shell_NotifyIcon)
│  ├─ window.rs    Find and show/hide the main window (tray restore, minimize to tray)
│  ├─ icon.rs      Multi-size bitmaps of the app icon (one copy for window and tray)
│  ├─ i18n.rs      Chinese/English strings and the language setting
│  └─ platform.rs  Process-level init (Windows DPI awareness)
└─ ui/             Presentation layer (nsh: native widgets + engine; the look is themed by this repo's tokens)
   ├─ shell.rs     Whole window: sidebar, content area, dashboard, Program & logs page
   ├─ page.rs      The five pages' names, icons and subtitles
   ├─ profile.rs   "Profiles" page: list and editing
   ├─ split.rs     "Split routing" page: switches, lists, custom rules, direct egress
   ├─ network.rs   "Network" page: adapter settings, UDP forwarding, bypass addresses
   ├─ state.rs     App state and every action (the only place that edits config or touches the engine)
   ├─ live.rs      Per-second live snapshot (state, rates, traffic history, log, split counters)
   ├─ palette.rs   Colours: `themes/*.json` → nsh design tokens, light/dark swappable at runtime
   ├─ icons.rs     Icons (pre-rendered to PNG at build time, tinted at runtime via an alpha mask)
   └─ widgets.rs   Shared small pieces (card, field, button, switch, hint)
assets/
├─ icon.ico       App icon (multi-size, embedded into the exe resource section)
├─ icon.png       Icon source image (512×512, with alpha)
├─ icons/         UI icons: `*.svg` are sources, `png/` holds the build-time render
└─ screenshots/   UI screenshots used by the READMEs (Chinese and English)
tools/
├─ notes-reflow.py Merges hard-wrapped release notes into one line per paragraph (`--check` before tagging)
└─ regen-rules/   Small tool that regenerates the builtin.rs list snapshot
build.rs          Compiles app.rc (icon + version info) into the Windows exe
```

### App icon

The exe resource section is the only source: `app.rc` + `build.rs` (`embed-resource`) compile `assets/icon.ico` into the exe, and Explorer, the taskbar and the window title bar all read it from there. The UI framework does no runtime icon loading, so the old "write the ico into the data directory" path is gone.

The icon is a multi-size ico (16/24/32/48/64/128/256); the system picks the size it needs, so the small taskbar icon never turns to mush. To change the icon, replace `assets/icon.ico` and run `cargo build` again.

### UI structure

The window has two parts: a permanent sidebar on the left and a scrolling card flow on the right, with the frame and title bar drawn by the system.

Top to bottom, the **sidebar** has a brand row (`Tun2Proxy GUI` + version + collapse button), the core version (`tun2proxy 0.8.7`, or "not installed"), five navigation items, a hairline, a state row (dot + text + an always-present start/stop icon button) and two side-by-side cells (appearance / language). Collapsed it shrinks to a single 40dp column of icons with nothing removed.

The **content area** is a page title (with live state and core version on its right), the notice bar, and the card flow below it.

Three visual layers: the sidebar uses `sidebar`, the content area `background`, and cards `card` with a 1dp outline and the `--radius` corner. All three are theme tokens, so swapping palette or light/dark repaints the whole window — there is no hard-coded hex anywhere (see "Theme" below).

Card layout: every card has a header (title + one explanatory sentence + an optional card-level action) and a body of one setting per row — "title + grey description" on the left, control or value on the right, with an inset hairline between rows. Grouping related settings into one card is far denser than one card per setting, and removes the wall of boxes.

The page title lives outside the scroll area; only the card flow scrolls, so the title stays visible.

On the profile list page the three actions (check all / duplicate / new) sit at the bottom of the list, and each row has check / edit / delete on its right — delete asks for confirmation first. In edit mode the top switches to cancel / save: the fields edit a draft and nothing is written until you save.

Results come in two places: **in-page** hints for saving a profile or a validation failure, and the notice bar at the top of the content area for cross-page news (a start that was blocked, missing administrator rights, a dropped tunnel, a full session table — dismissed with the ✕ on its right). The notice bar belongs to the content area rather than to one page, so the feedback is visible wherever you are.

The log pane grows a thin scrollbar on its right when the content overflows (none is drawn otherwise), and its header holds "copy all" and "clear". Log timestamps are local wall-clock time — including the child process's lines, whose UTC stamps are rewritten. The "log filter" on the Program page has three steps (everything / hide tun2proxy output / split verdicts only), which is how you can still see verdicts while the child process floods the pane with connections.

Each of the five pages owns one group of settings (Dashboard / Profiles / Split routing / Network / Program), and switching pages never loses anything you typed (all state lives in `ui::state`). The old "Advanced options" page is gone: log level moved to "Program", UDP forwarding (UDPGW) to "Network" — a page with three switches only adds a click.

The core notifies the UI exclusively through a repaint callback (`Engine::set_rebuild_hook`), so `src/core` can be reused as-is if the UI is ever ported to another framework.

## Building

```bash
cargo build --release
```

The binary lands in `target/release/tun2proxy-gui` (`tun2proxy-gui.exe` on Windows).

The release profile is tuned for **size**, not build time (see `[profile.release]` in `Cargo.toml`): `opt-level = "s"` + `lto = "fat"` + `codegen-units = 1` + `panic = "abort"` + `strip = "symbols"`. On Windows the exe drops from 14.9 MB to 7.6 MB and the packaged zip from 5.9 MB to 3.5 MB. It costs a few minutes of full release build time (incremental rebuilds only relink), and `panic = "abort"` means `cargo test --release` no longer works — run `cargo test` with the default dev profile.

Most of what is left depends on nsh's default features. `nsh-base` / `nsh-platform-windows` default to pulling in the editor, syntax highlighting, the terminal, math typesetting, the JS engine, webview, audio and **wgpu**, none of which this UI needs, so both dependencies drop their default features (see the comment in `Cargo.toml`): **the exe went from 19.3 MB to 7.1 MB**. Without wgpu the platform draws through Direct2D; the look is the same and the per-second dashboard repaint costs less CPU (measured over 10 idle seconds: 6.1% vs 9.7% of one core).

Two opt-in features came back afterwards, and the icons moved to another rendering path; each step is measured on a release build:

| Step | exe |
|------|-----|
| default features off (previous step) | 7,745,024 B (7.39 MiB) |
| + `nsh-base/plot` (the two charts use the component) + the icon module | 8,056,320 B (7.68 MiB) |
| + `nsh-platform-windows/svg` (icons rasterised by resvg) | 10,264,576 B (9.79 MiB) |
| − `svg`, icons pre-rendered to PNG at build time | 8,072,192 B (7.70 MiB) |

Icons are the only thing in the UI that would need SVG rendering, and that renderer (usvg + tiny-skia + harfrust + fontdb) costs 2.11 MiB in the exe while the UI only draws Radix's 15×15 outline icons. `assets/icons/*.svg` (Radix Icons, MIT) are now rasterised to 32×32 PNGs **at build time** (`assets/icons/png/`, regenerate with `tools/render-icons.ps1`), and `build.rs` embeds them as `data:` URIs, so the runtime only pays for the WIC decode the platform already has. The `svg` feature is gone — `cargo tree -i resvg` / `-i usvg` / `-i fontdb` / `-i tiny-skia` all come up empty — and the exe went from 10,302,976 to 8,072,192 B (−2.13 MiB).

The colour is not baked in: each PNG is only the alpha mask of the glyph, and the colour comes from `tint_color()` at runtime — a Direct2D ColorMatrix that paints the target colour through that alpha. Switching palettes or light/dark still only touches `themes/*.json`; the icons never need re-rendering.

Dependencies:

- Windows only, and nothing extra: the platform layer is `nsh-platform-windows` (Win32 windows + Direct2D drawing). Linux and macOS have no platform implementation yet.

### Releasing

Pushing a tag builds every supported target and publishes them to GitHub Releases (see `.github/workflows/release.yml`):

```bash
# Bump `version` in Cargo.toml, commit it, then tag — CI enforces that they match.
# Write the notes to a file and tag with -F: --cleanup=verbatim is required, or git
# strips lines starting with `#` (i.e. every `## heading`) as comments and the
# release page ends up with one undivided list.
git tag -a v0.6.5 -F notes.txt --cleanup=verbatim
git push origin v0.6.5
```

The first line of `notes.txt` is rendered **verbatim as the opening paragraph of the release body** — the one-line summary, e.g. "0.4.0: direct routing for mainland IPs and domains, automatic cleanup of leftover tunnel adapters". After a blank line comes the rest of the body (`## sections` are fine). Write that first line as a self-contained summary, not `v0.4.0` or `update`: the release title is always `Tun2Proxy GUI <tag>`, so the first line never becomes the title, it only becomes that paragraph at the top.

**One paragraph per line — never hard-wrap by hand.** The release page, like issues and PRs, treats a single newline as a real line break: a paragraph wrapped at 80 columns ends up half-empty on every line. Separate paragraphs with blank lines, and use two trailing spaces only when you truly want a hard break. This README is the opposite: single newlines are folded into spaces, so Chinese text picks up stray gaps — hence one paragraph per line here too.

The workflow has a safety net: before publishing it runs [`tools/notes-reflow.py`](tools/notes-reflow.py), which merges any soft-wrapped lines and leaves a warning plus a diff in the log. It only touches continuations inside paragraphs and list items; code blocks and tables are left alone. To check before tagging, run `python3 tools/notes-reflow.py --check notes.txt` (exits 1 when there is wrapping to fix).

Artifacts: `tun2proxy-gui-<tag>-<target>.zip` (Windows) and `.tar.gz` (Linux / macOS, containing `Tun2Proxy GUI.app` on macOS), plus a `SHA256SUMS.txt`. You can also run the workflow manually from the Actions page with the name of an existing tag to republish (a rerun refreshes the release notes too).

Release notes come from the tag message; if the tag has no body, the version bump commit's body is used instead. GitHub's generated changelog is not used: this repo pushes straight to `main` without PRs, so `--generate-notes` only ever produces a compare link.

## Network and proxies

Downloading/updating tun2proxy goes through the system `curl` (falling back to `wget`, then PowerShell), so it **honours the standard `http_proxy` / `https_proxy` environment variables**:

```bash
# Windows (cmd)
set http_proxy=http://127.0.0.1:7890
set https_proxy=http://127.0.0.1:7890
# Windows (PowerShell)
$env:http_proxy="http://127.0.0.1:7890"; $env:https_proxy="http://127.0.0.1:7890"
```

Then start the app from that same terminal. On failure the UI shows the actual `curl` reason (`28` means timeout, `403` usually means a proxy blocked GitHub). You can also download the release archive yourself and unpack its contents into `bin/` inside the data directory.

## Split routing

With "Split routing → Route China traffic directly" enabled, starting the tunnel also starts a local SOCKS5 splitter on `127.0.0.1`, and tun2proxy's upstream points at it: connections that match the lists are dialled by the splitter itself over your local network, everything else is forwarded to the real upstream proxy. The two modes are independent — with split routing off, tun2proxy's command line is byte-for-byte what it was before the feature existed.

**Where the lists come from.** A snapshot (Chinese domains plus APNIC's mainland China IPv4 / IPv6 ranges, plus LAN and reserved addresses) is compiled into the binary, so it works offline. "Update now" on the split page re-fetches and re-aggregates from APNIC and v2fly, stores the result in the data directory and shows its data date and entry count; "Restore the built-in lists" deletes the download and falls back to the snapshot. A finished update is pushed into the running tunnel immediately — no restart.

**Local adapters.** Besides the 12 hard-coded reserved ranges, the "LAN & reserved" group takes one look at this machine's adapters when the tunnel starts and adds every subnet an Up adapter sits on as a direct rule, labelled "Local adapter". That is what enterprise VPNs with public addresses (Sangfor aTrust / SDP, EasyConnect and friends) rely on: the authentication gateway lives in the same subnet as the VPN adapter, and once its handshake is sent into the proxy it never completes. Addresses already covered by `10/8`-style reserved ranges are not repeated; if the VPN connects only after the tunnel is up, restart the tunnel so the probe runs again. The probe only feeds the splitter — with split routing off, put that subnet into the profile's own bypass list.

**Authentication portal.** One class of address neither of those covers: the login page of a Sangfor aTrust / SSL VPN is itself a **public IP**, dialled directly by the client, and the login traffic leaves through the physical adapter rather than the VPN adapter it sets up. That range lives in `AUTH_RANGES` in `builtin.rs` (labelled "Sangfor auth" in the UI). Moving to another site or gateway means editing that constant — there is no rule to derive it from.

**How a decision is made.** Domains match by suffix / keyword (`qq.com` including its subdomains), IPs match by CIDR. Custom rules are one per line (`suffix:example.com`, `full:www.qq.com`, `keyword:bilili`, a bare `203.0.113.0/24`, and `proxy:example.org` to force one domain back onto the proxy); they sit in front of the built-in rules and can override them. Every built-in list row can be switched off on its own; to stop using a custom rule, delete its line (a `#` starts a comment).

**Recent decisions.** The splitter writes one line per connection (direct / proxied / failed, with domain, IP and the rule that matched). The split page keeps the latest 20; the full log is on the Program page. The dashboard's routing chart is the same data over a two-minute window, with direct / proxied / failed counters.

**Direct outlet.** The app picks the adapter carrying the current default route (it has to be detected before tun2proxy starts, while the default route is still a single clean entry); you can also type an adapter name or interface index. Windows binds the socket with `IP_UNICAST_IF`, Linux with `SO_BINDTODEVICE`. **Other platforms (macOS included) have no binding implementation: the splitter still starts, but "direct" decisions fall back to the proxy**, and the log says that no direct outlet was found.

## Data directory

| Platform | Path |
|----------|------|
| Windows | `%APPDATA%\tun2proxy-gui\` |
| macOS | `~/Library/Application Support/tun2proxy-gui/` |
| Linux | `~/.config/tun2proxy-gui/` (follows `$XDG_CONFIG_HOME`) |

Contents: `config.json` (all settings) and `bin/` (the downloaded tun2proxy, `wintun.dll` and friends). Setting the `TUN2PROXY_GUI_HOME` environment variable moves the whole directory elsewhere (portable mode).

`config.json` looks like this:

```json
{
  "profiles": [
    { "name": "Home SOCKS5", "proxy_url": "socks5://127.0.0.1:1080" },
    { "name": "Office HTTP", "proxy_url": "http://10.0.0.5:8080", "dns": "virtual" }
  ],
  "active": 0,
  "auto_check_update": true,
  "release_repo": "tun2proxy/tun2proxy",
  "language": "en",
  "theme": "light",
  "split": {
    "enabled": true,
    "local_networks": true,
    "china_ip": true,
    "china_domain": true,
    "custom": "suffix:example.com",
    "disabled": ["suffix:qq.com"],
    "direct_dns": "223.5.5.5",
    "direct_interface": ""
  }
}
```

`split` sits next to `profiles`: the rules describe "which sites should not use the proxy", so switching proxies should not make you tick every list again. `disabled` holds rows switched off individually (keys look like `suffix:qq.com`).

Missing fields fall back to defaults, so a hand-written config only needs the keys you care about.

## Things to know before running

- tun2proxy creates a virtual network adapter and rewrites system routes, so it **requires administrator / root privileges**.
- The GUI neither bundles tun2proxy nor links against its libraries: the tunnel is entirely driven by the official binary, so GUI releases don't have to follow tun2proxy's release cadence.
- Stop the service before updating (on Windows a running exe cannot be replaced; the app blocks the attempt for you).
- "Start" probes the upstream proxy first (the same handshake as the "Test" button). If it can't connect, the core is never started and the dialog states the reason.
- Changing the split-routing **master switch** needs a tunnel restart; list updates and per-row switches are hot-reloaded and apply immediately.
- The tunnel adapter name is random on every start (`t2p_xxxxxxxx`). What a killed run leaves behind is cleaned up at startup in a fixed order — end the leftover `tun2proxy-bin` process first, then remove the adapter. While the orphan lives its adapter stays Up, so no adapter can be removed and the next start fails on the name collision. Fill in a name on the Network page if you want it fixed.

## Tray and closing

- Closing the window opens a confirmation dialog whose **default button is "Minimize to tray"** (Enter accepts it): the tunnel keeps running and double-clicking the tray icon restores the window. To really quit, use the close button or press `Esc`.
- With "Ask on close" disabled in Settings, closing the window hides it into the tray without asking.
- Tray context menu: show window / start / stop / quit; the tooltip follows the service state.
- Windows only: tray support on other platforms needs their own system APIs and is not implemented yet. There, "minimize to tray" degrades to a plain exit, so the window can never be hidden where you can't get it back.

## Language

Settings offers "Follow system / 中文 / English"; the choice applies immediately and is persisted (the `language` field). The "Language" row at the bottom of the sidebar cycles System → 中文 → English in one click, with the same immediate effect and persistence, and the dropdown in Settings follows. Strings live in code (`t("中文", "English")`) — there is no separate translation resource file.

## Theme

Two separate things: the **palette** (the colour of every semantic slot) and the **appearance** (light / dark). Every palette ships both a light and a dark set of tokens, so combinations like "Cyber + light" work too.

Colours live in `themes/*.json`; there is not a single hex in the code:

| File | Palette | Look |
|---|---|---|
| `default.json` | nsh default | shadcn neutrals: light background, dark text, blue direct and purple proxy |
| `cyber.json` | Cyber | deep space blue with cyan direct / purple proxy |
| `matrix.json` | Matrix | near-black with phosphor green |
| `ember.json` | Ember | charcoal with orange-red |
| `aurora.json` | Aurora | deep purple with violet-pink |

All five are `include_str!`-ed into the exe (`ui::palette::source`), so releases need no `themes/` directory; changing a colour means editing JSON and rebuilding. A broken JSON never stops the app from starting: it logs a line and falls back to the nsh default theme.

Appearance is decided in three places, highest priority first:

1. **The `TUN2PROXY_GUI_THEME` environment variable** (for screenshots and debugging — it pins light/dark): a name containing `light` (or exactly `latte`) means light, any other non-empty name means dark. It only decides where **startup** lands; the UI still switches freely afterwards;
2. **"Program" → "Window & appearance" → "Appearance"** (System / Light / Dark, applied immediately and saved), or **the appearance cell at the bottom of the sidebar** (clicking cycles System → Light → Dark, and the two-character label follows; the full name lives in the tooltip);
3. **System** is handed to nsh, which reads the OS preference (`set_color_scheme(Appearance::System)`).

The palette takes the same route: the five swatches under **"Window & appearance" → "Palette"** (each swatch paints its own palette's accent so the five are tellable apart), or the `TUN2PROXY_GUI_PALETTE` environment variable.

```powershell
set TUN2PROXY_GUI_PALETTE=cyber   # default / cyber / matrix / ember / aurora
set TUN2PROXY_GUI_THEME=dark      # any non-empty name without "light" → dark
```

The title bar and window frame use nsh's default looks and are drawn by the system — the app does not tint them.

The primary button is not accent-filled: accent belongs to selection, focus and data, and a solid block of it on a button keeps pulling the eye back. The primary button stands up by contrast instead — light fill with dark text on dark themes, automatically inverted on light ones, with no per-appearance branch.

## Tray

The tray icon changes colour with the service: **grey when stopped (lights out), original colour while running**. The tray is 16–32px, so shape cannot express "running or not" and colour is the fastest signal (the hover tooltip carries the state too). The 8dp status dot in the sidebar follows the same rule — grey when stopped, green while running, amber in between, red on failure (`status_dot_color`) — while its text stays in the foreground colour: a dot is a graphic, 3:1 is enough, and greying the whole row is what actually hurts.

Both variants come from the single `assets/icon.ico`, with no extra image files: the frames are PNG, so when stopped the icon is decoded, its saturated pixels are desaturated and darkened, and re-encoded into an `HICON` (`core::icon::recolor_pixel`); while running the embedded frame is used directly, skipping the decode. The white motif is achromatic and only dimmed slightly —otherwise the glyph and the grey background would smear together at 16px.

"Starting" counts as running: the user already pressed start, so the icon should light up then; waiting for `Running` would feel like a dead click. If tinting fails the original icon is used — a wrong colour is minor, a missing icon is not.

## Development

```bash
cargo check        # type check
cargo test         # unit tests: config, split rules and list aggregation, traffic sampling, chart ticks
cargo build        # debug build
```

Set `TUN2PROXY_GUI_NO_ELEVATE=1` to skip elevation and start with the current privileges.

### Capturing a window while debugging

Three things have to be right, because the UI is drawn with Direct2D: call `SetThreadDpiAwarenessContext(-4)` first so the process works in physical pixels (otherwise two screens with different DPI hand you a blurry, scaled image), then `BitBlt` the client area with `CAPTUREBLT` (without it, whatever another window covers comes back empty), and finally inset by `GetWindowRect` to drop the invisible shadow border Windows 11 adds (about 11px left/right, 10px at the bottom).

Clicks can be delivered with `PostMessage` of `WM_LBUTTONDOWN` / `WM_LBUTTONUP` to the window handle (client-area coordinates), which needs no foreground window. Hover, however, needs a real pointer (`SetCursorPos`), and `WM_MOUSEWHEEL` does not fool nsh's scrolling — to capture a scrolled view, the window really has to be in front and scrolled.

### Three layout traps

1. **Anything that should shrink needs a `flex_1` + `overflow_hidden` wrapper**: nsh's `flex_shrink` defaults to 0 (React Native semantics), so long text and long lists push the window open.
2. **Buttons belong in an `action_row`**: a button dropped into a bare `view()` does not respond — only hit regions registered by the container do.
3. **Cards use a single outline**: `bg(card) + border(1) + rounded(--radius)`. Do not wrap a fill in an outer outline box — under a dark theme that leaves a bright rim around every card.

## License

MIT — see [LICENSE](LICENSE) for the full text.
