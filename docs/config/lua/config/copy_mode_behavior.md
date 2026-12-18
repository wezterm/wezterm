---
tags:
  - copy_mode
---
## `copy_mode_behavior = "Live"`

Controls how Copy Mode handles updates from the underlying pane while Copy Mode is active.

Possible values:

* `"Live"` (default) — Copy Mode reflects live updates from the underlying pane while preserving any manual selection across redraws.
* `"Freeze"` — Kitty-style snapshot: upon entering Copy Mode, the pane's lines, logical lines, cursor position, dimensions, and semantic zones are frozen. Background PTY output continues in the underlying pane and becomes visible once Copy Mode exits.

```lua
local wezterm = require 'wezterm'
local config = wezterm.config_builder()

config.copy_mode_behavior = 'Freeze'

return config
```
