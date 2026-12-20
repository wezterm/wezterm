---
tags:
  - tab
  - prompt
---

# `RenameTab`

{{since('nightly')}}

Opens a prompt to rename the current tab. You can find **Rename tab...** in the
Command Palette (the default shortcut is <kbd>CTRL</kbd> + <kbd>SHIFT</kbd> +
<kbd>P</kbd>), without adding anything to your configuration.
On macOS it is also available in the **Shell** menu.

The input is prefilled with the tab's custom title, or is empty if there is no
custom title. Press <kbd>Enter</kbd> to apply the name, or <kbd>Escape</kbd> or
<kbd>CTRL</kbd> + <kbd>C</kbd> to cancel without changing it. Submitting an empty
line clears the custom title. With the default tab formatter, the tab then shows
the active pane's title again.

<kbd>CTRL</kbd> + <kbd>J</kbd> and <kbd>CTRL</kbd> + <kbd>M</kbd> also submit the
input. <kbd>CTRL</kbd> + <kbd>D</kbd> cancels the prompt.

Names may contain Unicode and spaces, but not line breaks or control characters.
Existing control characters are displayed as escaped text in the input; remove
them before submitting, or cancel to leave the existing title unchanged.

The action keeps the identity of the tab selected when the prompt opened.
Reordering or switching tabs does not change its target. If that tab is closed
or moved to another window, the edit is discarded. If another command changed
the custom title while the prompt was open, reopen the prompt to edit the new
title. Invoking the action leaves an existing tab-wide overlay intact.

There is no default key binding for `RenameTab`. For example, to opt into
<kbd>F2</kbd>:

```lua
config.keys = {
  { key = 'F2', mods = 'NONE', action = wezterm.action.RenameTab },
}
```

This updates the same custom title as
[tab:set_title](../MuxTab/set_title.md) and
[`wezterm cli set-tab-title`](../../../cli/cli/set-tab-title.md), without running
a command in the pane. A custom
[format-tab-title](../window-events/format-tab-title.md) handler still controls
how the title is displayed; it should use `tab.tab_title` to show the custom
name, and may choose how to handle an empty one.

See also [PromptInputLine](PromptInputLine.md) for a configurable prompt with a
Lua callback.
