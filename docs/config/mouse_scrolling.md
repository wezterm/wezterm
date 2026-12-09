---
tags:
  - mouse
---

# Mouse Scrolling

Wheel and touchpad scroll speed is tuned by two related options.
This page explains how they fit together; each option's reference page documents
its exact default and accepted values.

A wheel "tick" is one increment of a traditional mouse wheel.
A touchpad has no ticks: it reports a continuous stream that wezterm accumulates into whole lines.

| Stage | Option | Default | Produces |
| ----- | ------ | ------- | -------- |
| Wheel tick → lines | [mouse_scroll_factor](lua/config/mouse_scroll_factor.md) | base `3` × `1.0` | lines scrolled |
| → alternate-screen arrows | [mouse_scroll_alternate_buffer_emulated_keys](lua/config/mouse_scroll_alternate_buffer_emulated_keys.md) | match primary | arrow-key presses |

`mouse_scroll_factor` scales the number of lines one wheel tick covers.
The base is `3`, or the OS scroll-speed value on Windows.

The alternate screen has no scrollback, so wezterm turns the scroll amount into
arrow-key presses instead.
`mouse_scroll_alternate_buffer_emulated_keys` overrides how many presses are
sent; when unset, it repeats the tick's line count so the two screens stay in
step.
Setting it to `0` disables the emulation.

For example, with the defaults a single wheel tick scrolls 3 lines on the
primary screen and sends 3 arrow-key presses on the alternate screen.

## Mouse reporting

Applications that request mouse reporting (many TUIs) see the scroll as a single wheel increment.
The report does not say how far the scroll moved, so how many reports you get
depends on the device:

- A tick-based wheel sends one report per increment, no matter how many lines the increment covers.
- A continuous device (a touchpad or a high-resolution wheel) sends one report
  per whole line crossed.

At the default `mouse_scroll_factor`, that means a touchpad produces roughly
three times as many reports as a wheel for the same physical scrolling.
Applications that scroll by the number of reports they receive will feel faster
with a touchpad than with a wheel.
