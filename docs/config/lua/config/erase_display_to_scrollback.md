---
tags:
  - scrollback
---
# `erase_display_to_scrollback = false`

{{since('nightly')}}

When set to `true`, the `CSI 2 J` escape sequence (ED 2, "erase display";
this is what `clear -x` and many `Ctrl-L` implementations emit) moves the
contents of the visible screen into the scrollback instead of discarding
them. Trailing blank lines are not pushed, so repeated clears do not fill the
scrollback with empty rows.

This only applies to the primary screen; the alternate screen has no
scrollback. `CSI 3 J` (erase scrollback) still discards the scrollback.

The default is `false`, which follows xterm and discards the screen.

```lua
config.erase_display_to_scrollback = true
```
