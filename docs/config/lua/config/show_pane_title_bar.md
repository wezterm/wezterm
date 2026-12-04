---
tags:
  - appearance
  - panes
  - mouse
---
# `show_pane_title_bar = true`

Controls whether each pane displays a compact 1-row titlebar (`:: <title>`) at the top of the pane, with its pane ID (`#<pane_id>`) right-aligned on the far right. Defaults to `true`.

When enabled, the pane titlebar allows you to:

* **Double-click** to set a custom name for the pane (submit an empty name to revert to the dynamic title).
* **Click the 3-box group button** on the left to open the Terminator-style **Grouping Menu** ([`ShowGroupMenu`](../keyassignment/ShowGroupMenu.md)), or use `Shift+Click`, `Ctrl+Click`, `Shift+Super+Click`, and `Ctrl+Super+Click` to edit/toggle pane and group memberships.
* **Swap** two panes in place within the same window (drop onto the center of another pane, highlighted in green/teal).
* **Rearrange** or **migrate** panes onto the top, bottom, left, or right edge of another pane in the same window or across WezTerm windows (highlighted in blue).
* **Pop out** a pane into a new window by dropping outside all WezTerm windows.

The titlebar colors dynamically reflect each pane's broadcast role (`pane_title_transmit_bg_color` / `pane_title_transmit_fg_color` for the active broadcaster, `pane_title_receive_bg_color` / `pane_title_receive_fg_color` for broadcast receivers, and `pane_title_inactive_bg_color` / `pane_title_inactive_fg_color` for inactive panes). Grouping behavior can be customized via [`broadcast_default`](broadcast_default.md) (`"Off"`, `"Group"`, `"All"`), [`split_to_group`](split_to_group.md), and [`autoclean_groups`](autoclean_groups.md).

```lua
config.show_pane_title_bar = false
```

See also [Pane Titlebar Dragging](../../mouse.md#pane-titlebar-dragging).
