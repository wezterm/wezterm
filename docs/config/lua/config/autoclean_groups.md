---
tags:
  - panes
---
# `autoclean_groups = true`

When set to `true` *(the default)*, empty terminal groups are automatically removed from the group list when their last member pane is closed or ungrouped. When `false`, empty named groups remain available in the **Grouping Menu** ([`ShowGroupMenu`](../keyassignment/ShowGroupMenu.md)).

This setting can also be toggled at runtime from the **Grouping Menu** or via `ToggleAutocleanGroups`.

```lua
config.autoclean_groups = false
```

See also:

* [`broadcast_default`](broadcast_default.md)
* [`split_to_group`](split_to_group.md)
* [`ShowGroupMenu`](../keyassignment/ShowGroupMenu.md)
