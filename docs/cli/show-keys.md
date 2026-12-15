# `wezterm show-keys`

{{since('20220624-141144-bd1b7c5d')}}


Prints the complete set of key assignments based on your config file.

The command shows each key table as well as the set of mouse bindings.

A truncated example of the output is shown below.


```
Default key table
-----------------

        CTRL                 Tab                ->   ActivateTabRelative(1)
        SHIFT | CTRL         Tab                ->   ActivateTabRelative(-1)
        ...

Key Table: copy_mode
--------------------

                Tab          ->   CopyMode(MoveForwardWord)
        SHIFT   Tab          ->   CopyMode(MoveBackwardWord)
        SHIFT   $            ->   CopyMode(MoveToEndOfLineContent)
        ...

Key Table: search_mode
----------------------

               Enter       ->   CopyMode(PriorMatch)
               Escape      ->   CopyMode(Close)
        CTRL   n           ->   CopyMode(NextMatch)
        ...

Mouse
-----

                       Down { streak: 1, button: Left }     ->   SelectTextAtMouseCursor(Cell)
        SHIFT          Down { streak: 1, button: Left }     ->   ExtendSelectionToMouseCursor(None)
        ALT            Down { streak: 1, button: Left }     ->   SelectTextAtMouseCursor(Block)
        ...
```

## Inspect a key table in Lua

Use `--lua` to find individual assignments to copy into your configuration.
Put ordinary bindings in `config.keys` and named tables in `config.key_tables`.
These are separate fields of the configuration object.

For example, to inspect the default bindings for copy mode, run

```console
wezterm -n show-keys --lua --key-table copy_mode
```

The `-n` option skips your configuration. Omit it to inspect your configured
bindings. With `--key-table copy_mode`, the output contains only the
`copy_mode` table under `key_tables`.

## Synopsis

```console
{% include "../examples/cmd-synopsis-wezterm-show-keys--help.txt" %}
```
