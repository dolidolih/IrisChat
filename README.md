# IrisChat

A fast, lightweight, cross-platform native **Rune** desktop messenger and headless CLI client for **Iris** servers.

Built in Rust with [`anomalyco/rune`](https://github.com/anomalyco/rune) for native GPU-accelerated rendering across **Linux (Wayland & X11)**, **macOS (Metal)**, and **Windows (DirectX)**.

---

## Features

### Native Cross-Platform UI
- **GPU-Accelerated Rendering**: Runs natively on Linux (Wayland & X11 via Vulkan/wgpu), macOS (Metal), and Windows (DirectX) with zero webview/Electron overhead.
- **Responsive Desktop ↔ Mobile Layout**: Draggable sidebar splitter (`220–520px`, persisted automatically) smoothly switches to a 2-page mobile navigation stack at narrow widths (`<= 700px`) or when sidebar mode is disabled in Settings.
- **System Theme & Palette Sync**: Automatically follows OS light/dark appearance and live-reloads custom Material 3 palettes (`theme.json` or desktop palette files), with automatic CJK & Emoji font resolution.
- **Low Memory Footprint**: Bounded LRU caches with explicit GPU sprite-atlas texture eviction (`window.drop_image`) on room switch, LRU eviction, attachment removal, and image viewer close, paired with Linux glibc arena tuning (`mallopt` / `malloc_trim`).

### Messaging & Rich Timeline
- **Real-Time WebSocket Sync**: Live connection status pill, automatic heartbeat/reconnect resync, local SQLite cache & read-state reconciliation, and desktop notifications with avatar thumbnails.
- **Virtualized Timeline**: Smooth tail-following scroll, scroll-anchored auto-load of older messages when nearing the top, date dividers, same-sender/minute grouping, floating `↓ 최신 메시지` button, and bounded live row caps.
- **Rich Message Support**:
  - **Chat-safe Markdown**: Headings, bold, italic, strikethrough, inline code, fenced code blocks, blockquotes, lists, horizontal rules, selectable text, and clickable links.
  - **Long Message Folding**: Messages with 500+ characters automatically fold to a compact 3-line preview with a standalone **`전체보기`** window.
  - **Quoted Replies**: Shows sender, preview, and image thumbnail; clicking jumps to the original message (fetching surrounding history if needed) with highlight + horizontal shake animation.
  - **Photos, Multi-Photo Grids & Share Cards**: Inline image thumbnails, 2-column multi-photo grids, rich 6-section share cards, and emoticons.
- **IME-Safe Multiline Composer**: Korean/CJK IME-safe `Enter` to send and `Shift+Enter` for newline, reply banner, native multi-file attachment picker, and `Ctrl/Cmd+V` clipboard image & file paste.
- **Zoomable Native Image Viewer**: Opens in a dedicated native window with `20%–800%` zoom, Fit ↔ 100% toggle, cursor-anchored `Ctrl+Scroll`, drag-to-pan, double-click zoom, native Save dialog, and header close (`×`) button.

### Headless CLI
Running `irischat` without arguments opens the GUI. Passing a subcommand runs in zero-GUI headless CLI mode (also available as a standalone `irischat-cli` binary):

```bash
irischat status
irischat rooms --unread
irischat messages "<room name or id>" -n 30
irischat unread --mark-read
irischat search "keyword"
irischat send "<room name or id>" "hello"
irischat watch --room "<room name or id>"
```

Add `--json` to any subcommand for machine-readable JSON output.

---

## Keyboard Shortcuts

| Shortcut (Linux / Windows) | Shortcut (macOS) | Action |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | Global message search |
| `Ctrl+F` | `⌘F` | Search in current room |
| `Ctrl+,` | `⌘,` | Open Settings |
| `F9` / `Ctrl+\` | `F9` / `⌘\` | Toggle sidebar (desktop) / Back to rooms (mobile) |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | `⌘=` / `⌘-` / `⌘0` | UI zoom in / out / reset (50%–250%) |
| `Ctrl+Q` | `⌘Q` | Quit application |
| `Enter` / `Shift+Enter` | `Enter` / `Shift+Enter` | Send message / Insert newline |
| `Ctrl+V` | `⌘V` | Paste clipboard image, file, or text |
| `Esc` | `Esc` | Close modal, menu, cancel reply, or close viewer window |
| `+` / `-` / `0` / `1` | `+` / `-` / `0` / `1` | Image viewer: zoom in / out / Fit / 100% |

---

## Configuration

IrisChat ships with **no hardcoded server address**. On first launch, Settings opens automatically so you can enter your Iris server URL (e.g., `http://127.0.0.1:3000`) and test connectivity via `/process-status`.

- **Config file**:
  - Linux: `~/.config/irischat/config.toml`
  - macOS: `~/Library/Application Support/dev.dolidoli.irischat/config.toml`
  - Windows: `%APPDATA%\dolidoli\irischat\config\config.toml`
- **Environment override**: `IRISCHAT_URL=http://127.0.0.1:3000` (or `--url <URL>`)

Example `config.toml`:

```toml
iris_url = "http://127.0.0.1:3000"
page_size = 50
system_theme_sync = true
notifications_enabled = true
show_plus_chat_in_regular = false
show_sidebar = true
sidebar_width = 310
```

---

## Building from Source

### Prerequisites
- Rust stable toolchain (`1.88+`, Edition 2024)
- **Linux**:
  ```bash
  sudo apt-get install -y \
    pkg-config libxkbcommon-dev libxkbcommon-x11-dev \
    libxcb1-dev libxcb-xkb-dev libwayland-dev libvulkan-dev \
    libfontconfig1-dev libfreetype-dev libasound2-dev
  ```
- **macOS**: Xcode Command Line Tools
- **Windows**: Visual Studio Build Tools (MSVC)

### Build & Test

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
```

Compiled binaries:
- `target/release/irischat` — Native Rune desktop app (+ CLI subcommands)
- `target/release/irischat-cli` — Standalone zero-GUI headless CLI

---

## Workspace Layout

- `crates/irischat-core` — Shared Iris HTTP/WebSocket client, SQLite cache, media pipeline, formatting/Markdown parser, notifications, theme watcher, and CLI
- `crates/irischat-app` — Native Rune desktop application (`irischat`)
- `crates/irischat-cli` — Standalone headless CLI (`irischat-cli`)
- `assets/` — Desktop entry and scalable/hicolor application icons (`dev.dolidoli.irischat`)

---

## License

MIT
