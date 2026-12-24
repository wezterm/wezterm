---
tags:
  - hyperlink
  - mouse
---
# `highlight_hard_wrapped_hyperlinks`

{{since('nightly')}}

Some applications wrap long lines themselves, by emitting a newline at the
right edge of the terminal rather than letting the terminal soft-wrap the
line. Text matched by [hyperlink_rules](hyperlink_rules.md) is then split
into one link per line, and hovering over one part only underlines that part.

When set to `true`, hovering over an implicit hyperlink also underlines the
implicit hyperlinks that continue it on the adjacent lines.

A link is treated as continuing on the next line when:

* it is the last text on its line and reaches the right edge of the terminal
  (one column of slack is allowed for a double-width character that did not
  fit), and
* the first non-blank text on the next line is also an implicit hyperlink.

Leading indentation on the next line is ignored. Requiring the right edge
keeps links that merely sit on consecutive lines, such as a list of URLs,
separate. Up to 8 lines above and below the hovered line are examined.

This option only affects highlighting. Each part is still its own link with
its own URL; use an [open-uri](../window-events/open-uri.md) event handler if
you want a click on any part to act on the whole text.

The default is `false`.

```lua
config.highlight_hard_wrapped_hyperlinks = true
```
