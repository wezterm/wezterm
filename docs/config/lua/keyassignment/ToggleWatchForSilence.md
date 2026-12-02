# `ToggleWatchForSilence`

Toggles **Watch for Silence** for the active pane.

When enabled, WezTerm monitors output in the pane (including background tabs in the same window). Once the pane produces no new output for at least [`silence_timeout_seconds`](../config/silence_timeout_seconds.md) (default `10` seconds), this one-shot watch automatically resets, triggers the pane bell (`audible_bell` / `visual_bell` / `bell` event), and displays a desktop toast notification.

```lua
config.keys = {
  {
    key = 'S',
    mods = 'CTRL|SHIFT|ALT',
    action = wezterm.action.ToggleWatchForSilence,
  },
}
```

`ToggleWatchForSilence` can also be toggled from the right-click context menu ([`ShowContextMenu`](ShowContextMenu.md)) and the Command Palette.

See also:

* [`silence_timeout_seconds`](../config/silence_timeout_seconds.md)
* [`ToggleWatchForActivity`](ToggleWatchForActivity.md)
* [`ShowContextMenu`](ShowContextMenu.md)
