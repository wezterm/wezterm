---
tags:
  - unicode
---
# `bidi_direction = "LeftToRight"`

{{since('20220319-142410-0fcdea07')}}

Specifies the base paragraph direction that is used by the bidi support
that [bidi_enabled](bidi_enabled.md) turns on.

The possible values are:

* `"LeftToRight"` - the base direction of each line is left to right. This
  is the default.
* `"RightToLeft"` - the base direction of each line is right to left.
* `"AutoLeftToRight"` - the base direction is detected from the text of each
  line. If it can't be detected, left to right is used.
* `"AutoRightToLeft"` - the base direction is detected from the text of each
  line. If it can't be detected, right to left is used.

```lua
config.bidi_enabled = true
config.bidi_direction = 'AutoLeftToRight'
```

Applications can override this option with the SCP (Select Character Path)
escape sequence: `CSI 1 SP k` selects left to right, `CSI 2 SP k` selects
right to left, and `CSI 0 SP k` returns to the configured value. A full or
soft reset also returns to the configured value.
