---
tags:
  - mouse
---
# `mouse_scroll_factor = 1.0`

{{since('nightly')}}

Specifies a multiplier applied to the number of terminal lines scrolled by mouse
scrolling, wheel or touchpad.

The default is `1.0`; values greater than `1.0` scroll faster and values
between `0` (exclusive) and `1.0` scroll slower. The value must be greater
than `0` and at most `42`.

A touchpad has no ticks; it scrolls in a continuous stream. wezterm accumulates
that motion into whole lines, and this multiplier scales it the same way.

See [Mouse Scrolling](../../mouse_scrolling.md) for how this relates to the
other scroll options.
