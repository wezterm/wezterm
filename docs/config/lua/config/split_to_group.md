---
tags:
  - panes
---
# `split_to_group = false`

When set to `true`, splitting a pane causes the newly spawned pane to automatically inherit the active parent pane's group assignment. Defaults to `false`.

This setting can also be toggled at runtime from the **Grouping Menu** ([`ShowGroupMenu`](../keyassignment/ShowGroupMenu.md)) or via `ToggleSplitToGroup`.

```lua
config.split_to_group = true
```

See also:

* [`broadcast_default`](broadcast_default.md)
* [`autoclean_groups`](autoclean_groups.md)
* [`ShowGroupMenu`](../keyassignment/ShowGroupMenu.md)
