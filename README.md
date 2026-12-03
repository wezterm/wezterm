# Wez's Terminal

<img height="128" alt="WezTerm Icon" src="https://raw.githubusercontent.com/wezterm/wezterm/main/assets/icon/wezterm-icon.svg" align="left"> *A GPU-accelerated cross-platform terminal emulator and multiplexer written by <a href="https://github.com/wez">@wez</a> and implemented in <a href="https://www.rust-lang.org/">Rust</a>*

User facing docs and guide at: https://wezterm.org/

![Screenshot](docs/screenshots/two.png)

*Screenshot of wezterm on macOS, running vim*

## Fork Features

In addition to upstream WezTerm features, this fork includes:

* **Per-pane font sizing**: `IncreaseFontSize`, `DecreaseFontSize`, and `ResetFontSize` scale the active pane's font independently without affecting sibling split panes.
* **Right-click context menu & pane watchers**: right-clicking a pane (or its titlebar) opens [`ShowContextMenu`](docs/config/lua/keyassignment/ShowContextMenu.md) with **Watch for Silence** and **Watch for Activity**, ringing the pane bell and popping up a toast notification when triggered. Silence timeout defaults to `10` seconds and is configurable via [`silence_timeout_seconds`](docs/config/lua/config/silence_timeout_seconds.md).
* **Per-pane drag titlebars & live pane drag-and-drop**: controlled by [`show_pane_title_bar`](docs/config/lua/config/show_pane_title_bar.md) (enabled by default). Each pane's top `:: <title>` bar displays its `#<pane_id>` on the right, supports **double-click** to set a custom pane name, and can be dragged to swap panes in-place (center drop zone, green/teal highlight), re-split onto any edge within the same window or across WezTerm windows (blue highlight), or drop outside all WezTerm windows to pop the pane out into a new window. See [Mouse Assignments](docs/config/mouse.md#pane-titlebar-dragging).
* **Saved configuration**: a personal sample configuration is stored at [sample-config/wezterm.lua](sample-config/wezterm.lua).

## Installation

https://wezterm.org/installation

## Getting help

This is a spare time project, so please bear with me.  There are a couple of channels for support:

* You can use the [GitHub issue tracker](https://github.com/wezterm/wezterm/issues) to see if someone else has a similar issue, or to file a new one.
* Start or join a thread in our [GitHub Discussions](https://github.com/wezterm/wezterm/discussions); if you have general
  questions or want to chat with other wezterm users, you're welcome here!
* There is a [Matrix room via Element.io](https://matrix.to/#/#wezterm:matrix.org)
  for (potentially!) real time discussions.

The GitHub Discussions and Element/Gitter rooms are better suited for questions
than bug reports, but don't be afraid to use whichever you are most comfortable
using and we'll work it out.

## Supporting the Project

If you use and like WezTerm, please consider sponsoring it: your support helps
to cover the fees required to maintain the project and to validate the time
spent working on it!

[Read more about sponsoring](https://wezterm.org/sponsor.html).

* [![Sponsor WezTerm](https://img.shields.io/github/sponsors/wez?label=Sponsor%20WezTerm&logo=github&style=for-the-badge)](https://github.com/sponsors/wez)
* [Patreon](https://patreon.com/WezFurlong)
* [Ko-Fi](https://ko-fi.com/wezfurlong)
* [Liberapay](https://liberapay.com/wez)
