# `tab:set_title(TITLE)`

{{since('20220807-113146-c2fee766')}}

Sets the tab title to the provided string.

An empty string clears the custom title. The default tab formatter then uses
the active pane's title; a custom `format-tab-title` handler controls its own
fallback behavior. To rename a tab interactively, use
[RenameTab](../keyassignment/RenameTab.md).

```lua
tab:set_title 'my title'
```

[Example of interactively changing the
title](../keyassignment/PromptInputLine.md#example-of-interactively-renaming-the-current-tab)
