# `ShowContextMenu`

Opens the right-click context menu overlay anchored at the mouse cursor for the target pane.

By default, un-modified right-clicking (`Single Right Down`) inside a pane (when mouse reporting is not active) or on a pane's titlebar triggers `ShowContextMenu`.

```lua
config.mouse_bindings = {
  {
    event = { Down = { streak = 1, button = 'Right' } },
    mods = 'NONE',
    action = wezterm.action.ShowContextMenu,
  },
}
```

### Menu Options

* **Watch for Silence** (`[ ]` / `[x]`): toggles [`ToggleWatchForSilence`](ToggleWatchForSilence.md) for the pane.
* **Watch for Activity** (`[ ]` / `[x]`): toggles [`ToggleWatchForActivity`](ToggleWatchForActivity.md) for the pane.
* **Grouping...**: opens [`ShowGroupMenu`](ShowGroupMenu.md) for the pane (also reachable from the 3-box group button on the pane titlebar).

### Navigation

| Action | Input |
|--------|-------|
| Highlight previous item | <kbd>UpArrow</kbd> or <kbd>CTRL</kbd> + <kbd>p</kbd> |
| Highlight next item | <kbd>DownArrow</kbd> or <kbd>CTRL</kbd> + <kbd>n</kbd> |
| Activate highlighted item | Left-click, <kbd>Enter</kbd>, or <kbd>Space</kbd> |
| Dismiss menu | Click outside, right-click, <kbd>Esc</kbd>, or <kbd>CTRL</kbd> + <kbd>g</kbd> |

See also:

* [`ToggleWatchForSilence`](ToggleWatchForSilence.md)
* [`ToggleWatchForActivity`](ToggleWatchForActivity.md)
* [`ShowGroupMenu`](ShowGroupMenu.md)
* [Default Mouse Assignments](../../mouse.md#default-mouse-assignments)
