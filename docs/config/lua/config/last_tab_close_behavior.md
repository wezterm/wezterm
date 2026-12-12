---
tags:
  - exit_behavior
---
# `last_tab_close_behavior = "Quit"`

{{since('nightly')}}

Controls what happens when the last tab of the last remaining window goes
away. There are two possible values:

* `"Quit"` - close the window, and (subject to
  [quit_when_all_windows_are_closed](quit_when_all_windows_are_closed.md))
  terminate wezterm. This is the default.
* `"SpawnNewTab"` - keep the window open and spawn a fresh tab in it. The
  window keeps its position, size, focus and any
  [per-window config overrides](../window/set_config_overrides.md); only the
  tab is replaced. Where that tab is spawned is controlled by
  [last_tab_close_spawn_domain](last_tab_close_spawn_domain.md).

```lua
config.last_tab_close_behavior = 'SpawnNewTab'
```

### When does it apply?

`"SpawnNewTab"` applies only when the last tab going away would otherwise
close the last remaining window, no matter how that tab went away:

* the shell exits (`exit` or `CTRL-D`) and
  [exit_behavior](exit_behavior.md) closes the pane
* [CloseCurrentTab](../keyassignment/CloseCurrentTab.md), the tab bar close
  button, or the close confirmation overlay
* [CloseCurrentPane](../keyassignment/CloseCurrentPane.md) on the only pane
* `wezterm cli kill-pane`, or a remote multiplexer or tmux tab going away
* the domain holding the last tabs being detached, for example via
  [DetachDomain](../keyassignment/DetachDomain.md) or a lost connection.
  The replacement tab is never spawned into the detached domain, as that
  would re-attach it; see
  [last_tab_close_spawn_domain](last_tab_close_spawn_domain.md).

These are not affected, and behave as they do with `"Quit"`:

* closing a pane while its tab has other panes
* closing a tab while its window has other tabs
* closing a window while other windows (in any workspace) still have tabs
* explicitly closing the window, via its close button or the window manager
* [QuitApplication](../keyassignment/QuitApplication.md)

So the window is never pinned open: closing it or quitting still exits
wezterm.

### Relationship with `quit_when_all_windows_are_closed`

`"SpawnNewTab"` applies regardless of
[quit_when_all_windows_are_closed](quit_when_all_windows_are_closed.md):
the window is never torn down on this path, so that option never comes into
play.

Setting `quit_when_all_windows_are_closed = false` on its own does not keep
the window: it keeps the wezterm *process* running after the last window has
closed. Nothing opens a new window automatically; launching `wezterm` again
connects to the running instance and asks it to open a new window. That skips
loading the config and fonts, but the window manager still destroys and
re-creates the window, so its position, size, focus and per-window overrides
are lost, and the window visibly disappears and reappears. With
`"SpawnNewTab"` the tab is replaced inside the same window.

### Respawn loop guard

If the replacement tab closes again immediately, for example because
`default_prog` exits right away, wezterm gives up after 3 respawns within 2
seconds: it logs a warning and closes the window as with `"Quit"`.

### Notes

This option is read from the global configuration;
[window:set_config_overrides](../window/set_config_overrides.md) has no
effect on it.
