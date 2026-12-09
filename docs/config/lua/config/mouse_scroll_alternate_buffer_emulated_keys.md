---
tags:
  - mouse
---
# `mouse_scroll_alternate_buffer_emulated_keys = nil`

{{since('nightly')}}

Normally the vertical mouse wheel will scroll the terminal viewport
so that different sections of the scrollback are visible.

When an application activates the *Alternate Screen Buffer* (this is
common for "full screen" terminal programs such as pagers and editors),
the alternate screen doesn't have a scrollback.

In this mode, if the application hasn't enabled mouse reporting, wezterm will
generate Arrow Up/Down key events when the vertical mouse wheel is scrolled.

The `mouse_scroll_alternate_buffer_emulated_keys` overrides how many arrow-key
presses that emulation generates per wheel tick.

By default it is not set, and wezterm repeats the tick's line count, so the
alternate screen tracks the primary screen's scroll speed (including
[mouse_scroll_factor](mouse_scroll_factor.md)).
When it is set, that fixed number of presses is sent per tick, regardless of the
scroll amount.
Setting it to `0` disables the emulation entirely.

This option replaces the deprecated
[alternate_buffer_wheel_scroll_speed](alternate_buffer_wheel_scroll_speed.md)
option.

See [Mouse Scrolling](../../mouse_scrolling.md) for how this relates to the
other scroll options.
