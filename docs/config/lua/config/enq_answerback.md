# `enq_answerback = ""`

{{since('20210814-124438-54e29167')}}

Specifies the answerback string that wezterm sends to the application
when it receives the `ENQ` (Enquiry, `0x05`) control code.

The default is an empty string, which means that wezterm does not
respond to `ENQ` at all.

```lua
config.enq_answerback = 'wezterm'
```

The string is sent as-is, so it shouldn't contain anything that you
wouldn't want typed into the running program.
