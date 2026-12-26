# `enable_checksum_rectangular_area = false`

{{since('nightly')}}

Controls whether wezterm answers
[DECRQCRA](https://vt100.net/docs/vt510-rm/DECRQCRA.html) (Request
Checksum of Rectangular Area) requests from the application.

When set to `true`, wezterm replies to `CSI Pid ; Pp ; Pt ; Pl ; Pb ; Pr * y`
with `DCS Pid ! ~ xxxx ST`, where `xxxx` is a checksum of the text in the
requested area of the screen.

This option is disabled by default because any program running in the
terminal could use it to read the contents of the screen. When this option
is disabled, the request is ignored.

Versions of wezterm up to and including 20240203-110809-5046fc22 always
answered this request.

```lua
config.enable_checksum_rectangular_area = true
```
