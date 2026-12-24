---
tags:
  - appearance
  - scroll_bar
---
# `enable_scroll_bar`

Enable the scrollbar.  This is currently disabled by default.
It will occupy the right window padding space.

If right padding is set to 0 then it will be increased to a single cell width.

```lua
config.enable_scroll_bar = true
```

{{since('nightly')}}

The scrollbar is hidden when there's nothing to scroll, such as in vim,
less or htop, or before a pane's output fills the screen.


