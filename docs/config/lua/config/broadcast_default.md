---
tags:
  - appearance
  - panes
---
# `broadcast_default = "Group"`

Sets the initial input broadcast mode for Terminator-style pane grouping. Possible values are:

* `"Off"`: Keyboard input and pasted text go only to the active pane.
* `"Group"` *(default)*: Keyboard input and pasted text are broadcast to all panes sharing the active pane's group.
* `"All"`: Keyboard input and pasted text are broadcast to all panes across the active workspace.

```lua
config.broadcast_default = 'Off'
```

See also:

* [`ShowGroupMenu`](../keyassignment/ShowGroupMenu.md)
* [`split_to_group`](split_to_group.md)
* [`autoclean_groups`](autoclean_groups.md)
* [`show_pane_title_bar`](show_pane_title_bar.md)
