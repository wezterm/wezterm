---
tags:
  - tab
---

# `RenameTab`

{{since('nightly')}}

Edits the current tab's name directly in the tab bar, keeping the terminal pane
visible. A narrow tab uses a larger editor immediately beside it. You can also
double-click a tab to rename it.

![The tab title selected for inline editing](../../../screenshots/rename-tab.png)

**Rename tab...** is available in the Command Palette (the default shortcut is
<kbd>CTRL</kbd> + <kbd>SHIFT</kbd> + <kbd>P</kbd>) without any configuration. On
macOS it is also available in the **Shell** menu.

The current name is selected when the editor opens, so typing replaces it.
It starts with the custom title, or the active pane's title when the tab uses
an automatic title. Press <kbd>Enter</kbd> to save or <kbd>Escape</kbd> to cancel.
Clicking outside the editor or moving focus to another application saves the
edit. Opening another graphical modal also saves before switching to it.
Finish any IME composition in the terminal before opening the editor.
While the input method reports an active composition, the editor stays open,
including across focus changes. Finish composition
before clicking away or pressing Enter or Escape to close the field. A
switch to another modal during composition is ignored. Retry the switch
after composition ends.
Submitting the unchanged starting text writes nothing, so an automatic
title continues to update.

To restore the automatic title, press <kbd>Backspace</kbd> while the name is
selected, then <kbd>Enter</kbd>. With the default formatter the tab shows its active
pane's title again.

The editor supports mouse selection, arrow keys, Home/End, Shift to extend a
selection, and standard copy, cut, paste and undo shortcuts. <kbd>CTRL</kbd> +
<kbd>C</kbd> copies selected text; use <kbd>Escape</kbd> to cancel. Names may
contain Unicode and spaces, but not line breaks or control characters. A
clipboard paste may have trailing line endings, which are removed. Other
invalid input is rejected without replacing the selected name. Existing
controls are shown as escaped text, and leaving the starting text unchanged
preserves the original title.

The action retains the original tab's identity through a reorder or focus
change. Closing that tab never renames another one. An existing tab-wide
overlay or modal is left intact. With the tab bar hidden, a compact editor is
shown at the top of the window.

On X11 servers without detectable auto-repeat, holding Enter after saving
can send repeated Enter presses to the terminal. Tap Enter to save on
those servers.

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
