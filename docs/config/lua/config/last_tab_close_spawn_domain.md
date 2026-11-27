---
tags:
  - exit_behavior
  - multiplexing
---
# `last_tab_close_spawn_domain = "DefaultDomain"`

{{since('nightly')}}

When [last_tab_close_behavior](last_tab_close_behavior.md) is set to
`"SpawnNewTab"`, this option controls where the replacement tab is spawned.
It has no effect otherwise. There are two possible values, which mirror
those of [SpawnTab](../keyassignment/SpawnTab.md):

* `"DefaultDomain"` - spawn in [default_domain](default_domain.md), using
  [default_prog](default_prog.md) and [default_cwd](default_cwd.md), just
  like a fresh launch. This is the default.
* `"ClosedPaneDomain"` - spawn in the domain of the pane that just closed,
  starting in its working directory. As with `SpawnTab "CurrentPaneDomain"`,
  the working directory comes from that pane, so the shell must report it
  (see [Shell Integration](../../../shell-integration.md)) or wezterm must be
  able to determine it from the process.

```lua
config.last_tab_close_behavior = 'SpawnNewTab'
config.last_tab_close_spawn_domain = 'ClosedPaneDomain'
```

### Fallbacks

* With `"ClosedPaneDomain"`, if the closed pane's domain is not known, the
  `"DefaultDomain"` behavior is used.
* If the chosen domain is not attached (for example it was just detached
  with [DetachDomain](../keyassignment/DetachDomain.md), or its connection
  was lost), the tab is spawned in the `local` domain instead, without the
  working directory. Spawning into the detached domain would re-attach it.
* If spawning fails in a domain other than `local`, it is retried once in
  the `local` domain, without the working directory. If that fails too, the
  window is closed as with `last_tab_close_behavior = "Quit"`.

This option is read from the global configuration;
[window:set_config_overrides](../window/set_config_overrides.md) has no
effect on it.
