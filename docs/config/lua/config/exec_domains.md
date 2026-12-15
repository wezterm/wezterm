---
tags:
  - multiplexing
---
# `exec_domains`

Configures local-execution multiplexing domains. Read more about
[ExecDomain](../ExecDomain.md).

This option accepts a list of [ExecDomain](../ExecDomain.md) objects
created with `wezterm.exec_domain()`.

{{since('20220807-113146-c2fee766')}}

```lua
local wezterm = require 'wezterm'
local config = {}

config.exec_domains = {
  wezterm.exec_domain('scoped', function(cmd)
    return cmd
  end),
}

return config
```

See also [ExecDomain](../ExecDomain.md).
