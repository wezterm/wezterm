# `ToggleWatchForActivity`

Toggles **Watch for Activity** for the active pane.

When enabled, WezTerm watches for the next terminal output in the pane (including background tabs in the same window). As soon as output occurs, this one-shot watch automatically clears, triggers the pane bell (`audible_bell` / `visual_bell` / `bell` event), and displays a desktop toast notification.

```lua
config.keys = {
  {
    key = 'A',
    mods = 'CTRL|SHIFT|ALT',
    action = wezterm.action.ToggleWatchForActivity,
  },
}
```

`ToggleWatchForActivity` can also be toggled from the right-click context menu ([`ShowContextMenu`](ShowContextMenu.md)) and the Command Palette.

See also:

* [`ToggleWatchForSilence`](ToggleWatchForSilence.md)
* [`ShowContextMenu`](ShowContextMenu.md)
