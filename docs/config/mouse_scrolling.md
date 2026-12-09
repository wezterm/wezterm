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
| → alternate-screen arrows | [mouse_scroll_alternate_buffer_emulation](lua/config/mouse_scroll_alternate_buffer_emulation.md) | match primary for both axes | arrow-key presses |

`mouse_scroll_factor` scales the number of lines one wheel tick covers.
The base is `3` (on Windows, the base is taken from the OS setting).

The alternate screen has no scrollback, so wezterm turns the scroll amount into
arrow-key presses instead. For example, with a single wheel tick scrolls 3 lines
on the primary screen or sends 3 arrow-key presses on the alternate screen.

`mouse_scroll_alternate_buffer_emulation` overrides how many presses are sent;
when unset, it repeats the scroll amount like on the primary screen.
It can be a single number for both axes, or a `{ vertical = ..., horizontal = ... }`
table to set them separately; `0` on an axis disables the emulation there.

## Mouse reporting differences

Applications that request mouse reporting (many TUIs) see any scroll as a single wheel increment.
The mouse report protocol does not say how far the scroll moved, so how many reports you get
depends on the device:

- A tick-based wheel sends one report per increment, no matter how many lines the increment covers.
- A continuous device (a touchpad or a high-resolution wheel) sends one report
  per whole line crossed.

At the default `mouse_scroll_factor`, that means a touchpad produces roughly three times as
many reports as a wheel for the same physical scrolling.
Applications that scroll by the number of reports they receive will feel faster with a
touchpad than with a wheel.
