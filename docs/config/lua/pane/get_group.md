# `pane:get_group()`

Returns the name of the Terminator-style group assigned to this pane, or `nil` if the pane is not currently in a group.

```lua
local group = pane:get_group()
```

See also:

* [`pane:set_group(group)`](set_group.md)
* [`wezterm.mux.get_groups()`](../wezterm.mux/get_groups.md)
