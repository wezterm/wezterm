# `pane:set_group(group)`

Assigns this pane to the named group `group`, or removes its group assignment when `group` is `nil` (or an empty/whitespace-only string).

```lua
pane:set_group('Alpha')
-- Remove from group:
pane:set_group(nil)
```

See also:

* [`pane:get_group()`](get_group.md)
* [`wezterm.mux.set_broadcast_mode(mode)`](../wezterm.mux/set_broadcast_mode.md)
