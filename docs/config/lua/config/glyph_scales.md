---
tags:
  - font
---

# `glyph_scales = {}`

{{since('nightly')}}

Set a scale factor for an individual Unicode code point in the terminal grid.
Each key is a string containing one code point. Each value is a finite positive
number. Values above `1` request a larger glyph and values below `1` request a
smaller glyph.

```lua
local wezterm = require 'wezterm'
local config = wezterm.config_builder()

config.glyph_scales = {
  ['\u{f17c}'] = 1.25, -- Linux icon in Nerd Fonts
}

return config
```

The scale applies to the glyph selected by your font configuration, including a
glyph from a fallback font. The cursor and text layout continue to use the
original grid. WezTerm fits the scaled glyph into its cells and row. If
[square glyph overflow](allow_square_glyphs_to_overflow_width.md) is allowed, an
immediately following space in the same shaped run can provide one extra cell
of drawing space. An icon that already fills the available space stays at its
original size when you request an enlargement.

This setting applies to standalone font glyphs drawn at the baseline in
ordinary single-width terminal rows. Shaped sequences such as multi-character
ligatures, WezTerm's custom block glyphs, and experimental pixel positioning
use their usual rendering.
