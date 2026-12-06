---
tags:
  - unicode
---
# `bidi_enabled = false`

{{since('20220319-142410-0fcdea07')}}

When set to `true`, wezterm applies the Unicode Bidirectional Algorithm when
it renders lines, so that text in right-to-left scripts, such as Arabic and
Hebrew, is displayed in the expected order. This corresponds to the
"implicit" mode described in the
[terminal-wg bidi recommendation](https://terminal-wg.pages.freedesktop.org/bidi/recommendation/basic-modes.html).

The default is `false`, which displays the text in the order that it was
written to the terminal.

Bidi support is experimental and incomplete; see
[#784](https://github.com/wezterm/wezterm/issues/784) for its status.

```lua
config.bidi_enabled = true
config.bidi_direction = 'AutoLeftToRight'
```

Applications can override this option with the BDSM escape sequence:
`CSI 8 h` enables bidi and `CSI 8 l` disables it. A full or soft reset
returns to the configured value.

The mode is applied to a line when the line is created or cleared, so a
change affects new output rather than text that is already on the screen.

See also [bidi_direction](bidi_direction.md).
