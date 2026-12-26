# `wezterm.gui.is_running_in_rdp_session()`

{{since('nightly')}}

Returns `true` if the WezTerm GUI is running in a Windows Remote Desktop
session. On other platforms it returns `false`.

For example, you can use [WebGpu](../config/front_end.md) over Remote Desktop
and keep the default renderer when working locally:

```lua
local wezterm = require 'wezterm'
local config = wezterm.config_builder()

if wezterm.gui and wezterm.gui.is_running_in_rdp_session() then
  config.front_end = 'WebGpu'
end

return config
```
