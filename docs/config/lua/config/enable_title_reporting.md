# `enable_title_reporting = false`

{{since('20230320-124340-559cb7b0')}}

Controls whether wezterm answers `CSI 21 t` (report window title)
requests from the application.

When set to `true`, wezterm replies with `OSC l <title> ST`, where
`<title>` is the title of the pane.

This option is disabled by default because of
[security concerns](https://marc.info/?l=bugtraq&m=104612710031920&w=2):
anything that can write to the terminal, such as a file that you `cat`,
can set the title and then request it, and the reply arrives as if you
had typed the title into the shell. When this option is disabled, the
request is ignored.

Versions of wezterm prior to 20230320-124340-559cb7b0 always answered
this request.

```lua
config.enable_title_reporting = true
```
