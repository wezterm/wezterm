---
tags:
  - mouse
---
# `mouse_scroll_alternate_buffer_emulation = "match-primary"`

{{since('nightly')}}

Normally the vertical mouse wheel will scroll the terminal viewport
so that different sections of the scrollback are visible.

When an application activates the *Alternate Screen Buffer* (this is
common for "full screen" terminal programs such as pagers and editors),
the alternate screen doesn't have a scrollback.

In this mode, if the application hasn't enabled mouse reporting, wezterm will
generate Arrow Up/Down key events when the vertical mouse wheel is scrolled.

The `mouse_scroll_alternate_buffer_emulation` overrides how many arrow-key
presses that emulation generates per scroll.

By default it follows the scroll amount, so the
alternate screen tracks the primary screen's scroll speed (including
[mouse_scroll_factor](mouse_scroll_factor.md)).

It accepts either a single value, which applies to both scroll axes, or a table that
sets each axis independently:

- A number sends that fixed number of presses per scroll, regardless of the scroll amount.
- The string `"match-primary"` follows the scroll amount for both axes.
- A table sets each axis via its `vertical` (up/down) and `horizontal` (left/right) keys.
  Both keys are required; each is either a number, or the string `"match-primary"` to follow the
  scroll amount for that axis.

Setting an axis to `0` disables the emulation for that axis.

```lua
-- send 3 presses per scroll on both axes
config.mouse_scroll_alternate_buffer_emulation = 3

-- follow the scroll amount on both axes (the default)
config.mouse_scroll_alternate_buffer_emulation = 'match-primary'

-- follow the scroll amount vertically, but force one press left/right
config.mouse_scroll_alternate_buffer_emulation =
  { vertical = 'match-primary', horizontal = 1 }

-- follow the scroll amount vertically, but disable left/right emulation
config.mouse_scroll_alternate_buffer_emulation =
  { vertical = 'match-primary', horizontal = 0 }

-- explicit per-axis counts
config.mouse_scroll_alternate_buffer_emulation =
  { vertical = 2, horizontal = 1 }
```

This option replaces the deprecated
[alternate_buffer_wheel_scroll_speed](alternate_buffer_wheel_scroll_speed.md)
option.
While that deprecated option is set, its value completely overrides this one.

See [Mouse Scrolling](../../mouse_scrolling.md) for how this relates to the
other scroll options.
