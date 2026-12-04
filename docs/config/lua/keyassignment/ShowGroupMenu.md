# `ShowGroupMenu`

Opens the Terminator-style **Grouping Menu** overlay for the target pane, allowing you to organize panes into named groups and control input broadcasting across panes, tabs, and windows.

By default, left-clicking or right-clicking the 3-box group button on a pane's titlebar opens `ShowGroupMenu` directly below the button. When `show_pane_title_bar` is disabled, you can still access it via **Grouping...** in [`ShowContextMenu`](ShowContextMenu.md) or bind `ShowGroupMenu` to a key or mouse action:

```lua
local act = wezterm.action
config.keys = {
  { key = 'g', mods = 'CTRL|ALT', action = act.ShowGroupMenu },
}
```

### Menu Options

* **New group...** (`PromptNewGroup`): Opens an inline name prompt pre-populated with a random Greek-alphabet name (e.g. `Phi`, `Epsilon`). Press `Enter` to accept or type a custom name.
* **None** (`SetPaneGroup(nil)`) / **&lt;Group Name&gt;** (`SetPaneGroup(name)`): Radio list assigning the target pane to `None` or an existing group.
* **Split to this group** (`ToggleSplitToGroup`): Checkbox controlling whether newly split panes automatically inherit the parent pane's group (config default: [`split_to_group`](../config/split_to_group.md)).
* **Autoclean groups** (`ToggleAutocleanGroups`): Checkbox controlling whether empty groups are automatically removed when their last pane closes (config default: [`autoclean_groups`](../config/autoclean_groups.md)).
* **Group all** (`GroupAll`) / **Ungroup all** (`UngroupAll`): Group or ungroup all panes across the active workspace.
* **Group all in tab** (`GroupTab`) / **Ungroup all in tab** (`UngroupTab`): Shown dynamically when the window has multiple tabs; groups or ungroups all panes in the current tab.
* **Remove group &lt;Name&gt;** (`RemoveGroup(name)`): Unassigns all panes from `<Name>` without closing them.
* **Close group &lt;Name&gt;** (`CloseGroup { group = name, confirm = false }`): Closes all panes in `<Name>`.
* **Remove all groups** (`RemoveAllGroups`): Clears all group assignments across all panes without closing them.
* **Broadcast off** (`SetBroadcastMode 'Off'`) / **Broadcast group** (`SetBroadcastMode 'Group'`) / **Broadcast all** (`SetBroadcastMode 'All'`): Radio list selecting input broadcast scope (config default: [`broadcast_default`](../config/broadcast_default.md)).
* **Insert terminal number** (`InsertTerminalNumber`) / **Insert padded terminal number** (`InsertPaddedTerminalNumber`): Types the 1-based (`1..N`) or zero-padded (`01..N`) terminal index into each broadcast target pane.

### 3-Box Titlebar Button Mouse Actions

| Action | Behavior |
|--------|----------|
| Left-click or Right-click | Open `ShowGroupMenu` |
| `Shift` + Left-click | Edit group assignment for that pane (`PromptEditPaneGroup`) |
| `Ctrl` + Left-click | Toggle that pane into or out of the active pane's group (without changing focus) |
| `Shift` + `Super` + Left-click | Rename that pane's group across all members (`PromptEditGroupName`) |
| `Ctrl` + `Super` + Left-click | Toggle that pane's entire group into or out of the active pane's group (without changing focus) |

### Default Grouping Keybindings

| Shortcut | Action |
|----------|--------|
| `Alt` + `o` | `SetBroadcastMode 'Off'` |
| `Alt` + `g` | `SetBroadcastMode 'Group'` |
| `Alt` + `a` | `SetBroadcastMode 'All'` |
| `Super` + `g` | `GroupAll` |
| `Super` + `Shift` + `g` | `UngroupAll` |
| `Super` + `Shift` + `t` | `UngroupTab` |

Additional actions available for custom keybindings include `GroupAllToggle`, `GroupTab`, `GroupTabToggle`, `PromptNewGroup`, `PromptEditPaneGroup`, `PromptEditGroupName`, `SetPaneGroup`, `RemoveGroup`, `RemoveAllGroups`, `CloseGroup`, `ToggleSplitToGroup`, `ToggleAutocleanGroups`, `InsertTerminalNumber`, and `InsertPaddedTerminalNumber`.

### Menu Navigation

| Action | Input |
|--------|-------|
| Highlight previous item | <kbd>UpArrow</kbd> or <kbd>CTRL</kbd> + <kbd>p</kbd> |
| Highlight next item | <kbd>DownArrow</kbd> or <kbd>CTRL</kbd> + <kbd>n</kbd> |
| Activate highlighted item | Left-click, <kbd>Enter</kbd>, or <kbd>Space</kbd> |
| Dismiss menu | Click outside, right-click, <kbd>Esc</kbd>, or <kbd>CTRL</kbd> + <kbd>g</kbd> |

See also:

* [`broadcast_default`](../config/broadcast_default.md)
* [`split_to_group`](../config/split_to_group.md)
* [`autoclean_groups`](../config/autoclean_groups.md)
* [`show_pane_title_bar`](../config/show_pane_title_bar.md)
* [`ShowContextMenu`](ShowContextMenu.md)
