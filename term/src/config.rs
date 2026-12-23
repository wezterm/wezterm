use crate::color::ColorPalette;
use downcast_rs::{impl_downcast, Downcast};
use wezterm_bidi::ParagraphDirectionHint;
use wezterm_cell::UnicodeVersion;
use wezterm_dynamic::{FromDynamic, FromDynamicOptions, ToDynamic, Value};
use wezterm_surface::{Line, SequenceNo};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewlineCanon {
    None,
    LineFeed,
    CarriageReturn,
    CarriageReturnAndLineFeed,
}

impl NewlineCanon {
    fn target(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::LineFeed => Some("\n"),
            Self::CarriageReturn => Some("\r"),
            Self::CarriageReturnAndLineFeed => Some("\r\n"),
        }
    }

    pub fn canonicalize(self, text: &str) -> String {
        let target = self.target();
        let mut buf = String::new();
        let mut iter = text.chars().peekable();
        while let Some(c) = iter.next() {
            match target {
                None => buf.push(c),
                Some(canon) => {
                    if c == '\n' {
                        buf.push_str(canon);
                    } else if c == '\r' {
                        buf.push_str(canon);
                        if let Some('\n') = iter.peek() {
                            // Paired with the \r, so consume this one
                            iter.next();
                        }
                    } else {
                        buf.push(c);
                    }
                }
            }
        }
        buf
    }
}

#[cfg(test)]
#[test]
fn test_canon() {
    assert_eq!(
        "hello\nthere",
        NewlineCanon::None.canonicalize("hello\nthere")
    );
    assert_eq!(
        "hello\r\nthere",
        NewlineCanon::CarriageReturnAndLineFeed.canonicalize("hello\nthere")
    );
    assert_eq!(
        "hello\rthere",
        NewlineCanon::CarriageReturn.canonicalize("hello\nthere")
    );
    assert_eq!(
        "hello\nthere",
        NewlineCanon::LineFeed.canonicalize("hello\nthere")
    );
    assert_eq!(
        "hello\nthere",
        NewlineCanon::LineFeed.canonicalize("hello\r\nthere")
    );
    assert_eq!(
        "hello\nthere",
        NewlineCanon::LineFeed.canonicalize("hello\rthere")
    );
    assert_eq!(
        "hello\n\nthere",
        NewlineCanon::LineFeed.canonicalize("hello\r\rthere")
    );
    assert_eq!(
        "hello\n\nthere",
        NewlineCanon::LineFeed.canonicalize("hello\r\n\rthere")
    );
    assert_eq!(
        "hello\n\nthere",
        NewlineCanon::LineFeed.canonicalize("hello\r\n\nthere")
    );
    assert_eq!(
        "hello\n\nthere",
        NewlineCanon::LineFeed.canonicalize("hello\r\n\r\nthere")
    );
    assert_eq!(
        "hello\n\n\nthere",
        NewlineCanon::LineFeed.canonicalize("hello\r\r\n\nthere")
    );
}

impl Default for NewlineCanon {
    fn default() -> Self {
        // This is a bit horrible; in general we try to stick with unix line
        // endings as the one-true representation because using canonical
        // CRLF can result in excess blank lines during a paste operation.
        // On Windows we're in a bit of a frustrating situation: pasting into
        // Windows console programs requires CRLF otherwise there is no newline
        // at all, but when in WSL, pasting with CRLF gives excess blank lines.
        //
        // To come to a compromise, if wezterm is running on Windows then we'll
        // use canonical CRLF unless the embedded application has enabled
        // bracketed paste: we can use bracketed paste mode as a signal that
        // the application will prefer newlines.
        //
        // In practice this means that unix shells and vim will get the
        // unix newlines in their pastes (which is the UX I want) and
        // cmd.exe will get CRLF.
        if cfg!(windows) {
            Self::CarriageReturnAndLineFeed
        } else {
            // For compatibility with the `nano` editor, which unfortunately
            // treats \n as a shortcut that justifies text
            // <https://savannah.gnu.org/bugs/?49176>, we default to
            // \r which is typically fine.
            // <https://github.com/wezterm/wezterm/issues/1575>
            Self::CarriageReturn
        }
    }
}

/// How the alternate-screen emulation turns one scroll axis into arrow-key presses per scroll event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScrollEmulationAxisMode {
    /// Repeat the primary screen's scroll amount.
    #[default]
    MatchPrimary,
    /// Always generate this many presses; `Count(0)` disables the axis.
    Count(u8),
}

impl FromDynamic for ScrollEmulationAxisMode {
    fn from_dynamic(
        value: &Value,
        options: FromDynamicOptions,
    ) -> Result<Self, wezterm_dynamic::Error> {
        match value {
            // An absent key is reported as a missing field, not a conversion error.
            Value::Null => Err(wezterm_dynamic::Error::NoConversion {
                source_type: "Null".to_string(),
                dest_type: "ScrollEmulationAxisMode",
            }),
            Value::I64(_) | Value::U64(_) => Ok(Self::Count(u8::from_dynamic(value, options)?)),
            Value::String(s) if s == "match-primary" => Ok(Self::MatchPrimary),
            other => Err(wezterm_dynamic::Error::Message(format!(
                "expected either a number or the string \"match-primary\", but got {}",
                other.variant_name()
            ))),
        }
    }
}

impl ToDynamic for ScrollEmulationAxisMode {
    fn to_dynamic(&self) -> Value {
        match self {
            Self::MatchPrimary => "match-primary".to_dynamic(),
            Self::Count(n) => n.to_dynamic(),
        }
    }
}

/// Per-axis override for how many arrow-key presses the alternate-screen emulation generates per scroll event.
///
/// Accepts either a table that sets both `vertical` and `horizontal`, or a single value applied to both axes.
/// Each axis is a number, or the string `"match-primary"` to repeat the primary screen's scroll amount.
#[derive(Debug, Clone, Copy, Default, FromDynamic, ToDynamic)]
#[dynamic(fallback = "ScrollEmulationAxisMode")]
pub struct ScrollEmulation {
    /// Up/down scroll: a count, or `"match-primary"` to follow the primary screen's scroll amount.
    pub vertical: ScrollEmulationAxisMode,
    /// Left/right scroll: a count, or `"match-primary"` to follow the primary screen's scroll amount.
    pub horizontal: ScrollEmulationAxisMode,
}

impl From<ScrollEmulationAxisMode> for ScrollEmulation {
    fn from(mode: ScrollEmulationAxisMode) -> Self {
        Self {
            vertical: mode,
            horizontal: mode,
        }
    }
}

/// TerminalConfiguration allows for the embedding application to pass configuration
/// information to the Terminal.
/// The configuration can be changed at runtime; provided that the implementation
/// increments the generation counter appropriately, the changes will be detected
/// and applied at the next appropriate opportunity.
pub trait TerminalConfiguration: Downcast + std::fmt::Debug + Send + Sync {
    /// Returns a generation counter for the active
    /// configuration.  If the implementation may be
    /// changed at runtime, it must increment the generation
    /// number with each change so that any caches maintained
    /// by the terminal can be flushed.
    fn generation(&self) -> usize {
        0
    }

    /// Returns the size of the scrollback in terms of the number of rows.
    fn scrollback_size(&self) -> usize {
        3500
    }

    /// Return true if the embedding application wants to use CSI-u encoding
    /// for keys that would otherwise be ambiguous.
    /// <http://www.leonerd.org.uk/hacks/fixterms/>
    fn enable_csi_u_key_encoding(&self) -> bool {
        false
    }

    /// Returns the default color palette for the application.
    /// Various escape sequences can dynamically modify the effective
    /// color palette for a terminal instance at runtime, but this method
    /// defines the initial palette.
    fn color_palette(&self) -> ColorPalette;

    fn canonicalize_pasted_newlines(&self) -> NewlineCanon {
        NewlineCanon::default()
    }

    /// Overrides how many arrow-keys the alternate-screen emulation generates per scroll event.
    /// An axis set to `ScrollEmulationAxisMode::MatchPrimary` repeats the primary screen's scroll amount for that axis.
    fn alternate_buffer_scroll_emulation(&self) -> ScrollEmulation {
        ScrollEmulation::default()
    }

    fn enq_answerback(&self) -> String {
        "".to_string()
    }

    fn enable_kitty_graphics(&self) -> bool {
        false
    }

    fn enable_kitty_keyboard(&self) -> bool {
        false
    }

    /// The default unicode version to assume.
    /// This affects how the width of certain sequences is interpreted.
    /// At the time of writing, we default to 9 even though the current
    /// version of unicode is 14.  14 introduced emoji presentation selectors
    /// that also alter the width of certain sequences, and that is too
    /// new for most deployed applications.
    // Coupled with config/src/lib.rs:default_unicode_version
    fn unicode_version(&self) -> UnicodeVersion {
        UnicodeVersion {
            version: 9,
            ambiguous_are_wide: false,
            cell_widths: None,
        }
    }

    /// Whether to normalize incoming text runs to
    /// canonical NFC unicode representation
    fn normalize_output_to_unicode_nfc(&self) -> bool {
        false
    }

    fn debug_key_events(&self) -> bool {
        false
    }

    /// Returns (bidi_enabled, direction hint) that should be used
    /// unless an escape sequence has changed the default mode
    fn bidi_mode(&self) -> BidiMode {
        BidiMode {
            enabled: false,
            hint: ParagraphDirectionHint::LeftToRight,
        }
    }

    /// Disabled by default per:
    /// <https://marc.info/?l=bugtraq&m=104612710031920&w=2>
    fn enable_title_reporting(&self) -> bool {
        false
    }

    fn enable_checksum_rectangular_area(&self) -> bool {
        false
    }

    /// When true, `CSI 2 J` (erase the whole display) on the primary
    /// screen first scrolls the screen contents into the scrollback,
    /// rather than erasing them in place.
    /// This is not the behavior described by the spec, so it is
    /// disabled by default.
    fn erase_display_scrolls_into_scrollback(&self) -> bool {
        false
    }

    fn log_unknown_escape_sequences(&self) -> bool {
        false
    }
}
impl_downcast!(TerminalConfiguration);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BidiMode {
    pub enabled: bool,
    pub hint: ParagraphDirectionHint,
}

impl BidiMode {
    pub fn apply_to_line(&self, line: &mut Line, seqno: SequenceNo) {
        line.set_bidi_info(self.enabled, self.hint, seqno);
    }
}

#[cfg(test)]
mod alternate_buffer_emulated_keys_test {
    use super::*;
    use std::collections::BTreeMap;

    fn obj(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
        Value::Object(
            pairs
                .into_iter()
                .map(|(k, v)| (Value::String(k.to_string()), v))
                .collect::<BTreeMap<_, _>>()
                .into(),
        )
    }

    fn parse(value: Value) -> ScrollEmulation {
        ScrollEmulation::from_dynamic(&value, Default::default()).unwrap()
    }

    #[test]
    fn scalar_applies_to_both_axes() {
        let keys = parse(Value::I64(3));
        assert_eq!(keys.vertical, ScrollEmulationAxisMode::Count(3));
        assert_eq!(keys.horizontal, ScrollEmulationAxisMode::Count(3));
    }

    #[test]
    fn scalar_token_applies_to_both_axes() {
        let keys = parse(Value::String("match-primary".to_string()));
        assert_eq!(keys.vertical, ScrollEmulationAxisMode::MatchPrimary);
        assert_eq!(keys.horizontal, ScrollEmulationAxisMode::MatchPrimary);
    }

    #[test]
    fn table_sets_axes_independently() {
        let keys = parse(obj([
            ("vertical", Value::I64(2)),
            ("horizontal", Value::I64(1)),
        ]));
        assert_eq!(keys.vertical, ScrollEmulationAxisMode::Count(2));
        assert_eq!(keys.horizontal, ScrollEmulationAxisMode::Count(1));
    }

    #[test]
    fn table_requires_both_axes() {
        let value = obj([("horizontal", Value::I64(1))]);
        assert!(ScrollEmulation::from_dynamic(&value, Default::default()).is_err());
    }

    #[test]
    fn zero_disables_axis() {
        let keys = parse(obj([
            ("vertical", Value::I64(0)),
            ("horizontal", Value::I64(1)),
        ]));
        assert_eq!(keys.vertical, ScrollEmulationAxisMode::Count(0));
        assert_eq!(keys.horizontal, ScrollEmulationAxisMode::Count(1));
    }

    #[test]
    fn named_token_means_match_primary() {
        let keys = parse(obj([
            ("vertical", Value::String("match-primary".to_string())),
            ("horizontal", Value::I64(1)),
        ]));
        assert_eq!(keys.vertical, ScrollEmulationAxisMode::MatchPrimary);
        assert_eq!(keys.horizontal, ScrollEmulationAxisMode::Count(1));
    }

    #[test]
    fn unknown_token_rejected() {
        let value = obj([
            ("vertical", Value::String("nope".to_string())),
            ("horizontal", Value::I64(1)),
        ]);
        assert!(ScrollEmulation::from_dynamic(&value, Default::default()).is_err());
    }
}
