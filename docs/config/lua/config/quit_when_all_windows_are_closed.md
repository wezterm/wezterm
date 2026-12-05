# `quit_when_all_windows_are_closed = true`

{{since('20230320-124340-559cb7b0')}}

When set to `true`, wezterm will terminate when all windows are closed. This is
the default behavior.

When set to `false`, wezterm will continue running.

Either way, the last window is destroyed once its last tab goes away. To keep
that window open with a fresh tab instead, see
[last_tab_close_behavior](last_tab_close_behavior.md).

