---
tags:
  - appearance
  - panes
  - mouse
---
# `show_pane_title_bar = true`

Controls whether each pane displays a compact 1-row titlebar (`:: <title>`) at the top of the pane. Defaults to `true`.

When enabled, dragging a pane's titlebar allows you to:

* **Swap** two panes in place within the same window (drop onto the center of another pane, highlighted in green/teal).
* **Rearrange** or **migrate** panes onto the top, bottom, left, or right edge of another pane in the same window or across WezTerm windows (highlighted in blue).
* **Pop out** a pane into a new window by dropping outside all WezTerm windows.

```lua
config.show_pane_title_bar = false
```

See also [Pane Titlebar Dragging](../../mouse.md#pane-titlebar-dragging).
