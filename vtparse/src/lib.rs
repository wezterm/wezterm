//! An implementation of the state machine described by
//! [DEC ANSI Parser](https://vt100.net/emu/dec_ansi_parser), modified to support UTF-8.
//!
//! This is sufficient to broadly categorize ANSI/ECMA-48 escape sequences that are
//! commonly used in terminal emulators.  It does not ascribe semantic meaning to
//! those escape sequences; for example, if you wish to parse the SGR sequence
//! that makes text bold, you will need to know which codes correspond to bold
//! in your implementation of `VTActor`.
//!
//! You may wish to use `termwiz::escape::parser::Parser` in the
//! [termwiz](https://docs.rs/termwiz/) crate if you don't want to have to research
//! all those possible escape sequences for yourself.

#![allow(clippy::upper_case_acronyms)]
#![cfg_attr(not(feature = "std"), no_std)]

use utf8parse::Parser as Utf8Parser;
mod enums;
use crate::enums::*;
mod transitions;

#[cfg(any(feature = "std", feature = "alloc"))]
extern crate alloc;

#[cfg(any(feature = "std", feature = "alloc"))]
use alloc::vec::Vec;
#[cfg(all(not(feature = "std"), not(feature = "alloc")))]
use heapless::Vec;

use transitions::{ENTRY, EXIT, TRANSITIONS};

#[inline(always)]
fn lookup(state: State, b: u8) -> (Action, State) {
    let v = unsafe {
        TRANSITIONS
            .get_unchecked(state as usize)
            .get_unchecked(b as usize)
    };
    (Action::from_u16(v >> 8), State::from_u16(v & 0xff))
}

#[inline(always)]
#[cfg(not(test))]
fn lookup_entry(state: State) -> Action {
    unsafe { *ENTRY.get_unchecked(state as usize) }
}

#[inline(always)]
#[cfg(test)]
fn lookup_entry(state: State) -> Action {
    *ENTRY
        .get(state as usize)
        .unwrap_or_else(|| panic!("State {:?} has no entry in ENTRY", state))
}

#[inline(always)]
#[cfg(test)]
fn lookup_exit(state: State) -> Action {
    *EXIT
        .get(state as usize)
        .unwrap_or_else(|| panic!("State {:?} has no entry in EXIT", state))
}

#[inline(always)]
#[cfg(not(test))]
fn lookup_exit(state: State) -> Action {
    unsafe { *EXIT.get_unchecked(state as usize) }
}

/// `VTActor` is a trait that allows the host application to process
/// the different kinds of sequence as they are parsed from the input
/// stream.
///
/// The functions defined by this trait correspond to the actions defined
/// in the [state machine](https://vt100.net/emu/dec_ansi_parser).
///
/// ## Terminology:
/// An intermediate is a character in the range 0x20-0x2f that
/// occurs before the final character in an escape sequence.
///
/// `ignored_excess_intermediates` is a boolean that is set in the case
/// where there were more than two intermediate characters; no standard
/// defines any codes with more than two.  Intermediates after
/// the second will set this flag and are discarded.
///
/// `params` in most of the functions of this trait are decimal integer parameters in escape
/// sequences.  They are separated by semicolon characters.  An omitted parameter is returned in
/// this interface as a zero, which represents the default value for that parameter.
///
/// Other jargon used here is defined in
/// [ECMA-48](http://www.ecma-international.org/publications/files/ECMA-ST/ECMA-48,%202nd%20Edition,%20August%201979.pdf).
pub trait VTActor {
    /// The current code should be mapped to a glyph according to the character set mappings and
    /// shift states in effect, and that glyph should be displayed.
    ///
    /// If the input was UTF-8 then it will have been mapped to a unicode code point.  Invalid
    /// sequences are represented here using the unicode REPLACEMENT_CHARACTER.
    ///
    /// Otherwise the parameter will be a 7-bit printable value and may be subject to mapping
    /// depending on other state maintained by the embedding application.
    ///
    /// ## Some commentary from the state machine documentation:
    /// GL characters (20 to 7F) are
    /// printed. 20 (SP) and 7F (DEL) are included in this area, although both codes have special
    /// behaviour. If a 94-character set is mapped into GL, 20 will cause a space to be displayed,
    /// and 7F will be ignored. When a 96-character set is mapped into GL, both 20 and 7F may cause
    /// a character to be displayed. Later models of the VT220 included the DEC Multinational
    /// Character Set (MCS), which has 94 characters in its supplemental set (i.e. the characters
    /// supplied in addition to ASCII), so terminals only claiming VT220 compatibility can always
    /// ignore 7F. The VT320 introduced ISO Latin-1, which has 96 characters in its supplemental
    /// set, so emulators with a VT320 compatibility mode need to treat 7F as a printable
    /// character.
    fn print(&mut self, b: char);

    /// The C0 or C1 control function should be executed, which may have any one of a variety of
    /// effects, including changing the cursor position, suspending or resuming communications or
    /// changing the shift states in effect.
    ///
    /// See [ECMA-48](http://www.ecma-international.org/publications/files/ECMA-ST/ECMA-48,%202nd%20Edition,%20August%201979.pdf)
    /// for more information on C0 and C1 control functions.
    fn execute_c0_or_c1(&mut self, control: u8);

    /// invoked when a final character arrives in the first part of a device control string. It
    /// determines the control function from the private marker, intermediate character(s) and
    /// final character, and executes it, passing in the parameter list. It also selects a handler
    /// function for the rest of the characters in the control string.
    ///
    /// See [ECMA-48](http://www.ecma-international.org/publications/files/ECMA-ST/ECMA-48,%202nd%20Edition,%20August%201979.pdf)
    /// for more information on device control strings.
    fn dcs_hook(
        &mut self,
        mode: u8,
        params: &[i64],
        intermediates: &[u8],
        ignored_excess_intermediates: bool,
    );

    /// This action passes characters from the data string part of a device control string to a
    /// handler that has previously been selected by the dcs_hook action. C0 controls are also
    /// passed to the handler.
    ///
    /// See [ECMA-48](http://www.ecma-international.org/publications/files/ECMA-ST/ECMA-48,%202nd%20Edition,%20August%201979.pdf)
    /// for more information on device control strings.
    fn dcs_put(&mut self, byte: u8);

    /// When a device control string is terminated by ST, CAN, SUB or ESC, this action calls the
    /// previously selected handler function with an “end of data” parameter. This allows the
    /// handler to finish neatly.
    ///
    /// See [ECMA-48](http://www.ecma-international.org/publications/files/ECMA-ST/ECMA-48,%202nd%20Edition,%20August%201979.pdf)
    /// for more information on device control strings.
    fn dcs_unhook(&mut self);

    /// The final character of an escape sequence has arrived, so determine the control function
    /// to be executed from the intermediate character(s) and final character, and execute it.
    ///
    /// See [ECMA-48](http://www.ecma-international.org/publications/files/ECMA-ST/ECMA-48,%202nd%20Edition,%20August%201979.pdf)
    /// for more information on escape sequences.
    fn esc_dispatch(
        &mut self,
        params: &[i64],
        intermediates: &[u8],
        ignored_excess_intermediates: bool,
        byte: u8,
    );

    /// A final character of a Control Sequence Initiator has arrived, so determine the control function to be executed from
    /// private marker, intermediate character(s) and final character, and execute it, passing in
    /// the parameter list.
    ///
    /// See [ECMA-48](http://www.ecma-international.org/publications/files/ECMA-ST/ECMA-48,%202nd%20Edition,%20August%201979.pdf)
    /// for more information on control functions.
    fn csi_dispatch(&mut self, params: &[CsiParam], parameters_truncated: bool, byte: u8);

    /// Called when an OSC string is terminated by ST, CAN, SUB or ESC.
    ///
    /// `params` is an array of byte strings (which may also be valid utf-8)
    /// that were passed as semicolon separated parameters to the operating
    /// system command.
    fn osc_dispatch(&mut self, params: &[&[u8]]);

    /// Called when an APC string is terminated by ST
    /// `data` is the data contained within the APC sequence.
    #[cfg(any(feature = "std", feature = "alloc"))]
    fn apc_dispatch(&mut self, data: Vec<u8>);
}

/// `VTAction` is an alternative way to work with the parser; rather
/// than implementing the VTActor trait you can use `CollectingVTActor`
/// to capture the sequence of events into a `Vec<VTAction>`.
#[cfg(any(feature = "std", feature = "alloc"))]
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum VTAction {
    Print(char),
    ExecuteC0orC1(u8),
    DcsHook {
        params: Vec<i64>,
        intermediates: Vec<u8>,
        ignored_excess_intermediates: bool,
        byte: u8,
    },
    DcsPut(u8),
    DcsUnhook,
    EscDispatch {
        params: Vec<i64>,
        intermediates: Vec<u8>,
        ignored_excess_intermediates: bool,
        byte: u8,
    },
    CsiDispatch {
        params: Vec<CsiParam>,
        parameters_truncated: bool,
        byte: u8,
    },
    OscDispatch(Vec<Vec<u8>>),
    ApcDispatch(Vec<u8>),
}

/// This is an implementation of `VTActor` that captures the events
/// into an internal vector.
/// It can be iterated via `into_iter` or have the internal
/// vector extracted via `into_vec`.
#[cfg(any(feature = "std", feature = "alloc"))]
#[derive(Default)]
pub struct CollectingVTActor {
    actions: Vec<VTAction>,
}

#[cfg(any(feature = "std", feature = "alloc"))]
impl IntoIterator for CollectingVTActor {
    type Item = VTAction;
    type IntoIter = alloc::vec::IntoIter<VTAction>;

    fn into_iter(self) -> Self::IntoIter {
        self.actions.into_iter()
    }
}

#[cfg(any(feature = "std", feature = "alloc"))]
impl CollectingVTActor {
    pub fn into_vec(self) -> Vec<VTAction> {
        self.actions
    }
}

#[cfg(any(feature = "std", feature = "alloc"))]
impl VTActor for CollectingVTActor {
    fn print(&mut self, b: char) {
        self.actions.push(VTAction::Print(b));
    }

    fn execute_c0_or_c1(&mut self, control: u8) {
        self.actions.push(VTAction::ExecuteC0orC1(control));
    }

    fn dcs_hook(
        &mut self,
        byte: u8,
        params: &[i64],
        intermediates: &[u8],
        ignored_excess_intermediates: bool,
    ) {
        self.actions.push(VTAction::DcsHook {
            byte,
            params: params.to_vec(),
            intermediates: intermediates.to_vec(),
            ignored_excess_intermediates,
        });
    }

    fn dcs_put(&mut self, byte: u8) {
        self.actions.push(VTAction::DcsPut(byte));
    }

    fn dcs_unhook(&mut self) {
        self.actions.push(VTAction::DcsUnhook);
    }

    fn esc_dispatch(
        &mut self,
        params: &[i64],
        intermediates: &[u8],
        ignored_excess_intermediates: bool,
        byte: u8,
    ) {
        self.actions.push(VTAction::EscDispatch {
            params: params.to_vec(),
            intermediates: intermediates.to_vec(),
            ignored_excess_intermediates,
            byte,
        });
    }

    fn csi_dispatch(&mut self, params: &[CsiParam], parameters_truncated: bool, byte: u8) {
        self.actions.push(VTAction::CsiDispatch {
            params: params.to_vec(),
            parameters_truncated,
            byte,
        });
    }

    fn osc_dispatch(&mut self, params: &[&[u8]]) {
        self.actions.push(VTAction::OscDispatch(
            params.iter().map(|i| i.to_vec()).collect(),
        ));
    }

    fn apc_dispatch(&mut self, data: Vec<u8>) {
        self.actions.push(VTAction::ApcDispatch(data));
    }
}

const MAX_INTERMEDIATES: usize = 2;
const MAX_OSC: usize = 64;
const MAX_PARAMS: usize = 256;

/// Maximum buffer capacity retained across escape sequences for `osc.buffer`
/// and `apc_data`. Sequences up to 4 KiB reuse their warm allocation instead
/// of calling `shrink_to_fit()` on every ESC/CSI/OSC/APC transition, while
/// oversized payloads (such as inline images) still release heap memory.
#[cfg(any(feature = "std", feature = "alloc"))]
const MAX_RETAINED_BUFFER_CAPACITY: usize = 4096;

#[cfg(any(feature = "std", feature = "alloc"))]
#[inline(always)]
fn clear_and_trim(buf: &mut Vec<u8>) {
    buf.clear();
    if buf.capacity() > MAX_RETAINED_BUFFER_CAPACITY {
        buf.shrink_to_fit();
    }
}

#[inline(always)]
fn is_printable_ascii(b: u8) -> bool {
    // 0x20..=0x7f: subtracting 0x20 wraps 0x00..=0x1f to 0xe0..=0xff (>= 0x60)
    // and maps 0x20..=0x7f to 0x00..=0x5f (< 0x60).
    b.wrapping_sub(0x20) < 0x60
}

#[inline(always)]
fn is_osc_ascii(b: u8) -> bool {
    is_printable_ascii(b) && b != b';'
}

/// Returns the length of the maximal leading prefix of `bytes` whose bytes all
/// lie in the GL printable ASCII range `0x20..=0x7f`.
#[inline]
fn scan_printable_ascii(bytes: &[u8]) -> usize {
    let len = bytes.len();
    let mut i = 0;

    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        use core::arch::x86_64::{
            __m128i, _mm_cmpgt_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8,
        };
        // In two's-complement i8, 0x20..=0x7f are 32..=127 (> 31),
        // 0x00..=0x1f are 0..=31 (<= 31), and 0x80..=0xff are -128..=-1 (<= 31).
        // SAFETY: SSE2 is guaranteed by `target_feature = "sse2"`.
        let lo = unsafe { _mm_set1_epi8(0x1f) };
        while i + 16 <= len {
            // SAFETY: `i + 16 <= len`, so `bytes.as_ptr().add(i)` is valid for a
            // 16-byte unaligned read.
            let chunk = unsafe { _mm_loadu_si128(bytes.as_ptr().add(i) as *const __m128i) };
            let mask = unsafe { _mm_movemask_epi8(_mm_cmpgt_epi8(chunk, lo)) } as u32;
            if mask != 0xffff {
                return i + ((!mask) as u16).trailing_zeros() as usize;
            }
            i += 16;
        }
    }

    // Portable carry-free 8-byte SWAR scan for 0x20..=0x7f:
    // For each lane byte `b` in 0..=255:
    // - `(b & 0x7f) + 0x60` lies in 0x60..=0xdf <= 0xff (no cross-lane carry),
    //   with bit 7 set iff `(b & 0x7f) >= 0x20`.
    // - Masking with `!b & 0x80` requires bit 7 of `b` to be 0 (`b <= 0x7f`).
    // Thus lane `k` of `valid` is 0x80 iff `0x20 <= b_k <= 0x7f` (0x00 otherwise),
    // and `(valid ^ HI).trailing_zeros() >> 3` yields the first invalid lane 0..8.
    const HI: u64 = 0x8080_8080_8080_8080;
    const LO: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    const ADD60: u64 = 0x6060_6060_6060_6060;
    while i + 8 <= len {
        let w = u64::from_le_bytes([
            bytes[i],
            bytes[i + 1],
            bytes[i + 2],
            bytes[i + 3],
            bytes[i + 4],
            bytes[i + 5],
            bytes[i + 6],
            bytes[i + 7],
        ]);
        let valid = !w & ((w & LO) + ADD60) & HI;
        if valid != HI {
            return i + ((valid ^ HI).trailing_zeros() >> 3) as usize;
        }
        i += 8;
    }

    while i < len && is_printable_ascii(bytes[i]) {
        i += 1;
    }
    i
}

/// Returns the length of the maximal leading prefix of `bytes` whose bytes all
/// lie in `0x20..=0x7f` and are not `b';'` (0x3b).
#[inline]
fn scan_osc_ascii(bytes: &[u8]) -> usize {
    let len = bytes.len();
    let mut i = 0;

    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        use core::arch::x86_64::{
            __m128i, _mm_andnot_si128, _mm_cmpeq_epi8, _mm_cmpgt_epi8, _mm_loadu_si128,
            _mm_movemask_epi8, _mm_set1_epi8,
        };
        // SAFETY: SSE2 is guaranteed by `target_feature = "sse2"`.
        let lo = unsafe { _mm_set1_epi8(0x1f) };
        let semi = unsafe { _mm_set1_epi8(b';' as i8) };
        while i + 16 <= len {
            // SAFETY: `i + 16 <= len`, so `bytes.as_ptr().add(i)` is valid for a
            // 16-byte unaligned read.
            let chunk = unsafe { _mm_loadu_si128(bytes.as_ptr().add(i) as *const __m128i) };
            let printable = unsafe { _mm_cmpgt_epi8(chunk, lo) };
            let is_semi = unsafe { _mm_cmpeq_epi8(chunk, semi) };
            let valid = unsafe { _mm_andnot_si128(is_semi, printable) };
            let mask = unsafe { _mm_movemask_epi8(valid) } as u32;
            if mask != 0xffff {
                return i + ((!mask) as u16).trailing_zeros() as usize;
            }
            i += 16;
        }
    }

    // Portable carry-free 8-byte SWAR scan for `0x20..=0x7f` excluding `b';'`:
    // `valid` checks `0x20..=0x7f` as above. For `z = w ^ SEMI`, each lane has
    // `(z & 0x7f) + 0x7f <= 0xfe` (carry-free), and bit 7 of `((z & 0x7f) + 0x7f) | z`
    // is 0 iff `z == 0` (i.e. `b == b';'`). Inverting and masking with `HI` sets bit 7
    // exclusively on semicolon lanes.
    const HI: u64 = 0x8080_8080_8080_8080;
    const LO: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    const ADD60: u64 = 0x6060_6060_6060_6060;
    const SEMI: u64 = 0x3b3b_3b3b_3b3b_3b3b;
    while i + 8 <= len {
        let w = u64::from_le_bytes([
            bytes[i],
            bytes[i + 1],
            bytes[i + 2],
            bytes[i + 3],
            bytes[i + 4],
            bytes[i + 5],
            bytes[i + 6],
            bytes[i + 7],
        ]);
        let valid = !w & ((w & LO) + ADD60) & HI;
        let z = w ^ SEMI;
        let is_semi = !(((z & LO) + LO) | z) & HI;
        let bad = (valid ^ HI) | is_semi;
        if bad != 0 {
            return i + (bad.trailing_zeros() >> 3) as usize;
        }
        i += 8;
    }

    while i < len && is_osc_ascii(bytes[i]) {
        i += 1;
    }
    i
}

struct OscState {
    #[cfg(any(feature = "std", feature = "alloc"))]
    buffer: Vec<u8>,
    #[cfg(not(any(feature = "std", feature = "alloc")))]
    buffer: heapless::Vec<u8, { MAX_OSC * 16 }>,
    param_indices: [usize; MAX_OSC],
    num_params: usize,
    full: bool,
}

impl OscState {
    #[inline]
    fn put_ascii_bytes(&mut self, bytes: &[u8]) {
        if self.full || bytes.is_empty() {
            return;
        }

        #[cfg(any(feature = "std", feature = "alloc"))]
        {
            self.buffer.extend_from_slice(bytes);
            if self.num_params == 0 {
                self.num_params = 1;
            }
        }

        #[cfg(all(not(feature = "std"), not(feature = "alloc")))]
        {
            // Match byte-at-a-time `put()` truncation semantics on fixed-capacity
            // `heapless::Vec`: fill any remaining capacity before setting `full`.
            let avail = self.buffer.capacity() - self.buffer.len();
            if bytes.len() <= avail {
                let _ = self.buffer.extend_from_slice(bytes);
                if self.num_params == 0 {
                    self.num_params = 1;
                }
            } else {
                if avail > 0 {
                    let _ = self.buffer.extend_from_slice(&bytes[..avail]);
                    if self.num_params == 0 {
                        self.num_params = 1;
                    }
                }
                self.full = true;
            }
        }
    }

    fn put(&mut self, param: char) {
        if param == ';' {
            match self.num_params {
                MAX_OSC => {
                    self.full = true;
                }
                num => {
                    self.param_indices[num.saturating_sub(1)] = self.buffer.len();
                    self.num_params += 1;
                }
            }
        } else if !self.full {
            let mut buf = [0u8; 8];
            let extend_result = self
                .buffer
                .extend_from_slice(param.encode_utf8(&mut buf).as_bytes());

            #[cfg(all(not(feature = "std"), not(feature = "alloc")))]
            {
                if extend_result.is_err() {
                    self.full = true;
                    return;
                }
            }

            let _ = extend_result;

            if self.num_params == 0 {
                self.num_params = 1;
            }
        }
    }
}

/// The virtual terminal parser.  It works together with an implementation of `VTActor`.
pub struct VTParser {
    state: State,

    intermediates: [u8; MAX_INTERMEDIATES],
    num_intermediates: usize,
    ignored_excess_intermediates: bool,

    osc: OscState,

    params: [CsiParam; MAX_PARAMS],
    num_params: usize,
    current_param: Option<CsiParam>,
    params_full: bool,
    #[cfg(any(feature = "std", feature = "alloc"))]
    apc_data: Vec<u8>,

    utf8_parser: Utf8Parser,
    utf8_return_state: State,
}

/// Represents a parameter to a CSI-based escaped sequence.
///
/// CSI escapes typically have the form: `CSI 3 m`, but can also
/// bundle multiple values together: `CSI 3 ; 4 m`.  In both
/// of those examples the parameters are simple integer values
/// and latter of which would be expressed as a slice containing
/// `[CsiParam::Integer(3), CsiParam::Integer(4)]`.
///
/// There are some escape sequences that use colons to subdivide and
/// extend the meaning.  For example: `CSI 4:3 m` is a sequence used
/// to denote a curly underline.  That would be represented as:
/// `[CsiParam::ColonList(vec![Some(4), Some(3)])]`.
///
/// Later: reading ECMA 48, CSI is defined as:
/// CSI P ... P  I ... I  F
/// Where P are parameter bytes in the range 0x30-0x3F [0-9:;<=>?]
/// and I are intermediate bytes in the range 0x20-0x2F
/// and F is the final byte in the range 0x40-0x7E
///
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub enum CsiParam {
    Integer(i64),
    P(u8),
}

impl core::fmt::Debug for CsiParam {
    fn fmt(&self, fmt: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::Integer(i) => write!(fmt, "Integer({i})"),
            Self::P(n) => write!(fmt, "P({})", char::from(*n)),
        }
    }
}

impl Default for CsiParam {
    fn default() -> Self {
        Self::Integer(0)
    }
}

impl CsiParam {
    pub fn as_integer(&self) -> Option<i64> {
        match self {
            Self::Integer(i) => Some(*i),
            _ => None,
        }
    }
}

impl core::fmt::Display for CsiParam {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            CsiParam::Integer(v) => {
                write!(f, "{}", v)?;
            }
            CsiParam::P(p) => {
                write!(f, "{}", *p as char)?;
            }
        }
        Ok(())
    }
}

impl VTParser {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let param_indices = [0usize; MAX_OSC];

        Self {
            state: State::Ground,
            utf8_return_state: State::Ground,

            intermediates: [0, 0],
            num_intermediates: 0,
            ignored_excess_intermediates: false,

            osc: OscState {
                buffer: Vec::new(),
                param_indices,
                num_params: 0,
                full: false,
            },

            params: [CsiParam::default(); MAX_PARAMS],
            num_params: 0,
            params_full: false,
            current_param: None,

            utf8_parser: Utf8Parser::new(),
            #[cfg(any(feature = "std", feature = "alloc"))]
            apc_data: Vec::new(),
        }
    }

    /// Returns if the state machine is in the ground state,
    /// i.e. there is no pending state held by the state machine.
    pub fn is_ground(&self) -> bool {
        self.state == State::Ground
    }

    fn as_integer_params(&self) -> [i64; MAX_PARAMS] {
        let mut res = [0i64; MAX_PARAMS];
        let mut i = 0;
        for src in &self.params[0..self.num_params] {
            if let CsiParam::Integer(value) = src {
                res[i] = *value;
            } else if let CsiParam::P(b';') = src {
                i += 1;
            }
        }
        res
    }

    fn finish_param(&mut self) {
        if let Some(val) = self.current_param.take() {
            if self.num_params < MAX_PARAMS {
                self.params[self.num_params] = val;
                self.num_params += 1;
            }
        }
    }

    /// Promote early intermediates to parameters.
    /// This is handle sequences such as DECSET that use `?`
    /// prior to other numeric parameters.
    /// `?` is technically in the intermediate range and shouldn't
    /// appear in the parameter position according to ECMA 48
    fn promote_intermediates_to_params(&mut self) {
        if self.num_intermediates > 0 {
            for &p in &self.intermediates[..self.num_intermediates] {
                if self.num_params >= MAX_PARAMS {
                    self.ignored_excess_intermediates = true;
                    break;
                }
                self.params[self.num_params] = CsiParam::P(p);
                self.num_params += 1;
            }
            self.num_intermediates = 0;
        }
    }

    fn action(&mut self, action: Action, param: u8, actor: &mut dyn VTActor) {
        match action {
            Action::None | Action::Ignore => {}
            Action::Print => actor.print(param as char),
            Action::Execute => actor.execute_c0_or_c1(param),
            Action::Clear => {
                self.num_intermediates = 0;
                self.ignored_excess_intermediates = false;
                self.osc.num_params = 0;
                self.osc.full = false;
                self.num_params = 0;
                self.params_full = false;
                self.current_param.take();
                #[cfg(any(feature = "std", feature = "alloc"))]
                {
                    clear_and_trim(&mut self.apc_data);
                    clear_and_trim(&mut self.osc.buffer);
                }
            }
            Action::Collect => {
                if self.num_intermediates < MAX_INTERMEDIATES {
                    self.intermediates[self.num_intermediates] = param;
                    self.num_intermediates += 1;
                } else {
                    self.ignored_excess_intermediates = true;
                }
            }
            Action::Param => {
                if self.params_full {
                    return;
                }

                self.promote_intermediates_to_params();

                match param {
                    b'0'..=b'9' => match self.current_param.take() {
                        Some(CsiParam::Integer(i)) => {
                            self.current_param.replace(CsiParam::Integer(
                                i.saturating_mul(10).saturating_add((param - b'0') as i64),
                            ));
                        }
                        Some(_) => unreachable!(),
                        None => {
                            self.current_param
                                .replace(CsiParam::Integer((param - b'0') as i64));
                        }
                    },
                    p => {
                        self.finish_param();

                        if self.num_params + 1 > MAX_PARAMS {
                            self.params_full = true;
                        } else {
                            self.params[self.num_params] = CsiParam::P(p);
                            self.num_params += 1;
                        }
                    }
                }
            }
            Action::Hook => {
                self.finish_param();
                actor.dcs_hook(
                    param,
                    &self.as_integer_params()[0..self.num_params],
                    &self.intermediates[0..self.num_intermediates],
                    self.ignored_excess_intermediates,
                );
            }
            Action::Put => actor.dcs_put(param),
            Action::EscDispatch => {
                self.finish_param();
                if self.num_params == 0 {
                    actor.esc_dispatch(
                        &[],
                        &self.intermediates[0..self.num_intermediates],
                        self.ignored_excess_intermediates,
                        param,
                    );
                } else {
                    actor.esc_dispatch(
                        &self.as_integer_params()[0..self.num_params],
                        &self.intermediates[0..self.num_intermediates],
                        self.ignored_excess_intermediates,
                        param,
                    );
                }
            }
            Action::CsiDispatch => {
                self.finish_param();
                self.promote_intermediates_to_params();
                actor.csi_dispatch(
                    &self.params[0..self.num_params],
                    self.ignored_excess_intermediates,
                    param,
                );
            }
            Action::Unhook => actor.dcs_unhook(),
            Action::OscStart => {
                #[cfg(any(feature = "std", feature = "alloc"))]
                clear_and_trim(&mut self.osc.buffer);
                #[cfg(all(not(feature = "std"), not(feature = "alloc")))]
                self.osc.buffer.clear();
                self.osc.num_params = 0;
                self.osc.full = false;
            }
            Action::OscPut => self.osc.put(param as char),

            Action::OscEnd => {
                if self.osc.num_params == 0 {
                    actor.osc_dispatch(&[]);
                } else {
                    let mut params: [&[u8]; MAX_OSC] = [b""; MAX_OSC];
                    let mut offset = 0usize;
                    let mut slice = self.osc.buffer.as_slice();
                    let limit = self.osc.num_params.min(MAX_OSC);
                    #[allow(clippy::needless_range_loop)]
                    for i in 0..limit - 1 {
                        let (a, b) = slice.split_at(self.osc.param_indices[i] - offset);
                        params[i] = a;
                        slice = b;
                        offset = self.osc.param_indices[i];
                    }
                    params[limit - 1] = slice;
                    actor.osc_dispatch(&params[0..limit]);
                }
                #[cfg(any(feature = "std", feature = "alloc"))]
                if self.osc.buffer.capacity() > MAX_RETAINED_BUFFER_CAPACITY {
                    self.osc.buffer.clear();
                    self.osc.buffer.shrink_to_fit();
                }
            }

            Action::ApcStart => {
                #[cfg(any(feature = "std", feature = "alloc"))]
                clear_and_trim(&mut self.apc_data);
            }
            Action::ApcPut => {
                #[cfg(any(feature = "std", feature = "alloc"))]
                self.apc_data.push(param);
            }
            Action::ApcEnd => {
                #[cfg(any(feature = "std", feature = "alloc"))]
                actor.apc_dispatch(core::mem::take(&mut self.apc_data));
            }

            Action::Utf8 => self.next_utf8(actor, param),
        }
    }

    // Process a utf-8 multi-byte sequence.
    // The state tables emit Action::Utf8 to initiate a multi-byte
    // sequence, and once we're in the utf-8 state we'll defer to
    // this method for each byte until the Decode struct is signalled
    // that we're done.
    // We use the REPLACEMENT_CHARACTER for invalid sequences.
    // We return to the ground state after each codepoint, successful
    // or otherwise.
    fn next_utf8(&mut self, actor: &mut dyn VTActor, byte: u8) {
        struct Decoder {
            codepoint: Option<char>,
        }

        impl utf8parse::Receiver for Decoder {
            fn codepoint(&mut self, c: char) {
                self.codepoint.replace(c);
            }

            fn invalid_sequence(&mut self) {
                self.codepoint(char::REPLACEMENT_CHARACTER);
            }
        }

        let mut decoder = Decoder { codepoint: None };

        self.utf8_parser.advance(&mut decoder, byte);
        if let Some(c) = decoder.codepoint {
            // Slightly gross special cases C1 controls that were
            // encoded as UTF-8 rather than emitted as raw 8-bit.
            // If the decoded value is in the byte range, and that
            // value would cause a state transition, then we process
            // that state transition rather than performing the default
            // string accumulation.
            if c as u32 <= 0xff {
                let byte = ((c as u32) & 0xff) as u8;

                let (action, state) = lookup(self.utf8_return_state, byte);
                if action == Action::Execute
                    || (state != self.utf8_return_state && state != State::Utf8Sequence)
                {
                    self.action(lookup_exit(self.utf8_return_state), 0, actor);
                    self.action(action, byte, actor);
                    self.action(lookup_entry(state), 0, actor);
                    self.utf8_return_state = self.state;
                    self.state = state;
                    return;
                }
            }

            match self.utf8_return_state {
                State::Ground => actor.print(c),
                State::OscString => self.osc.put(c),
                state => panic!("unreachable state {:?}", state),
            };
            self.state = self.utf8_return_state;
        }
    }

    /// Parse a single byte.  This may result in a call to one of the
    /// methods on the provided `actor`.
    #[inline(always)]
    pub fn parse_byte(&mut self, byte: u8, actor: &mut dyn VTActor) {
        // While in utf-8 parsing mode, co-opt the vt state
        // table and instead use the utf-8 state table from the
        // parser.  It will drop us back into the Ground state
        // after each recognized (or invalid) codepoint.
        if self.state == State::Utf8Sequence {
            self.next_utf8(actor, byte);
            return;
        }

        let (action, state) = lookup(self.state, byte);

        if state != self.state {
            if state != State::Utf8Sequence {
                self.action(lookup_exit(self.state), 0, actor);
            }
            self.action(action, byte, actor);
            self.action(lookup_entry(state), byte, actor);
            self.utf8_return_state = self.state;
            self.state = state;
        } else {
            self.action(action, byte, actor);
        }
    }

    /// Parse a sequence of bytes.  The sequence need not be complete.
    /// This may result in some number of calls to the methods on the
    /// provided `actor`.
    pub fn parse(&mut self, bytes: &[u8], actor: &mut dyn VTActor) {
        let mut i = 0;
        let len = bytes.len();
        while i < len {
            match self.state {
                State::Ground => {
                    while i < len && is_printable_ascii(bytes[i]) {
                        actor.print(bytes[i] as char);
                        i += 1;
                    }
                    if i < len {
                        self.parse_byte(bytes[i], actor);
                        i += 1;
                    }
                }
                State::OscString => {
                    let run = scan_osc_ascii(&bytes[i..]);
                    if run > 0 {
                        self.osc.put_ascii_bytes(&bytes[i..i + run]);
                        i += run;
                        if i == len {
                            break;
                        }
                    }
                    self.parse_byte(bytes[i], actor);
                    i += 1;
                }
                State::ApcString => {
                    let run = scan_printable_ascii(&bytes[i..]);
                    if run > 0 {
                        #[cfg(any(feature = "std", feature = "alloc"))]
                        self.apc_data.extend_from_slice(&bytes[i..i + run]);
                        i += run;
                        if i == len {
                            break;
                        }
                    }
                    self.parse_byte(bytes[i], actor);
                    i += 1;
                }
                _ => {
                    self.parse_byte(bytes[i], actor);
                    i += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use k9::assert_equal as assert_eq;

    fn parse_as_vec(bytes: &[u8]) -> Vec<VTAction> {
        let mut parser = VTParser::new();
        let mut actor = CollectingVTActor::default();
        parser.parse(bytes, &mut actor);
        actor.into_vec()
    }

    #[test]
    fn test_mixed() {
        assert_eq!(
            parse_as_vec(b"yo\x07\x1b[32mwoot\x1b[0mdone"),
            vec![
                VTAction::Print('y'),
                VTAction::Print('o'),
                VTAction::ExecuteC0orC1(0x07,),
                VTAction::CsiDispatch {
                    params: vec![CsiParam::Integer(32)],
                    parameters_truncated: false,
                    byte: b'm',
                },
                VTAction::Print('w',),
                VTAction::Print('o',),
                VTAction::Print('o',),
                VTAction::Print('t',),
                VTAction::CsiDispatch {
                    params: vec![CsiParam::Integer(0)],
                    parameters_truncated: false,
                    byte: b'm',
                },
                VTAction::Print('d',),
                VTAction::Print('o',),
                VTAction::Print('n',),
                VTAction::Print('e',),
            ]
        );
    }

    #[test]
    fn test_print() {
        assert_eq!(
            parse_as_vec(b"yo"),
            vec![VTAction::Print('y'), VTAction::Print('o')]
        );
    }

    #[test]
    fn test_osc_with_c1_st() {
        assert_eq!(
            parse_as_vec(b"\x1b]0;there\x9c"),
            vec![VTAction::OscDispatch(vec![
                b"0".to_vec(),
                b"there".to_vec()
            ])]
        );
    }

    #[test]
    fn test_osc_with_bel_st() {
        assert_eq!(
            parse_as_vec(b"\x1b]0;hello\x07"),
            vec![VTAction::OscDispatch(vec![
                b"0".to_vec(),
                b"hello".to_vec()
            ])]
        );
    }

    #[test]
    fn test_decset() {
        assert_eq!(
            parse_as_vec(b"\x1b[?1l"),
            vec![VTAction::CsiDispatch {
                params: vec![CsiParam::P(b'?'), CsiParam::Integer(1)],
                parameters_truncated: false,
                byte: b'l',
            },]
        );
    }

    #[test]
    fn test_osc_too_many_params() {
        let fields = (0..MAX_OSC + 2)
            .into_iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>();
        let input = format!("\x1b]{}\x07", fields.join(";"));
        let actions = parse_as_vec(input.as_bytes());
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            VTAction::OscDispatch(parsed_fields) => {
                let fields: Vec<_> = fields.into_iter().map(|s| s.as_bytes().to_vec()).collect();
                assert_eq!(parsed_fields.as_slice(), &fields[0..MAX_OSC]);
            }
            other => panic!("Expected OscDispatch but got {:?}", other),
        }
    }

    #[test]
    fn test_osc_with_no_params() {
        assert_eq!(
            parse_as_vec(b"\x1b]\x07"),
            vec![VTAction::OscDispatch(vec![])]
        );
    }

    #[test]
    fn test_osc_with_esc_sequence_st() {
        // This case isn't the same as the other OSC cases; even though
        // `ESC \` is the long form escape sequence for ST, the ESC on its
        // own breaks out of the OSC state and jumps into the ESC state,
        // and that leaves the `\` character to be dispatched there in
        // the calling application.
        assert_eq!(
            parse_as_vec(b"\x1b]woot\x1b\\"),
            vec![
                VTAction::OscDispatch(vec![b"woot".to_vec()]),
                VTAction::EscDispatch {
                    params: vec![],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                    byte: b'\\'
                }
            ]
        );
    }

    #[test]
    fn test_fancy_underline() {
        assert_eq!(
            parse_as_vec(b"\x1b[4m"),
            vec![VTAction::CsiDispatch {
                params: vec![CsiParam::Integer(4)],
                parameters_truncated: false,
                byte: b'm'
            }]
        );

        assert_eq!(
            // This is the kitty curly underline sequence.
            parse_as_vec(b"\x1b[4:3m"),
            vec![VTAction::CsiDispatch {
                params: vec![
                    CsiParam::Integer(4),
                    CsiParam::P(b':'),
                    CsiParam::Integer(3)
                ],
                parameters_truncated: false,
                byte: b'm'
            }]
        );
    }

    #[test]
    fn test_colon_rgb() {
        assert_eq!(
            parse_as_vec(b"\x1b[38:2::128:64:192m"),
            vec![VTAction::CsiDispatch {
                params: vec![
                    CsiParam::Integer(38),
                    CsiParam::P(b':'),
                    CsiParam::Integer(2),
                    CsiParam::P(b':'),
                    CsiParam::P(b':'),
                    CsiParam::Integer(128),
                    CsiParam::P(b':'),
                    CsiParam::Integer(64),
                    CsiParam::P(b':'),
                    CsiParam::Integer(192),
                ],
                parameters_truncated: false,
                byte: b'm'
            }]
        );
    }

    #[test]
    fn test_csi_omitted_param() {
        assert_eq!(
            parse_as_vec(b"\x1b[;1m"),
            vec![VTAction::CsiDispatch {
                params: vec![CsiParam::P(b';'), CsiParam::Integer(1)],
                parameters_truncated: false,
                byte: b'm'
            }]
        );
    }

    #[test]
    fn test_csi_too_many_params() {
        // Due to the much higher CSI element limit,
        // we must construct this test differently.
        let mut input = "\x1b[0".to_string();
        let mut params = vec![CsiParam::default()];

        for n in 1..=127 {
            input.push_str(&format!(";{n}"));
            params.push(CsiParam::P(b';'));
            params.push(CsiParam::Integer(n));
        }
        input.push_str(";128");

        input.push('p');
        params.push(CsiParam::P(b';'));

        assert_eq!(
            parse_as_vec(input.as_bytes()),
            vec![VTAction::CsiDispatch {
                params: params,
                parameters_truncated: false,
                byte: b'p'
            }]
        );
    }

    #[test]
    fn test_csi_intermediates() {
        assert_eq!(
            parse_as_vec(b"\x1b[1 p"),
            vec![VTAction::CsiDispatch {
                params: vec![CsiParam::Integer(1), CsiParam::P(b' ')],
                parameters_truncated: false,
                byte: b'p'
            }]
        );
        assert_eq!(
            parse_as_vec(b"\x1b[1 !p"),
            vec![VTAction::CsiDispatch {
                params: vec![CsiParam::Integer(1), CsiParam::P(b' '), CsiParam::P(b'!')],
                parameters_truncated: false,
                byte: b'p'
            }]
        );
        assert_eq!(
            parse_as_vec(b"\x1b[1 !#p"),
            vec![VTAction::CsiDispatch {
                // Note that the `#` was discarded
                params: vec![CsiParam::Integer(1), CsiParam::P(b' '), CsiParam::P(b'!')],
                parameters_truncated: true,
                byte: b'p'
            }]
        );
    }

    #[test]
    fn osc_utf8() {
        assert_eq!(
            parse_as_vec("\x1b]\u{af}\x07".as_bytes()),
            vec![VTAction::OscDispatch(vec!["\u{af}".as_bytes().to_vec()])]
        );
    }

    #[test]
    fn osc_fedora_vte() {
        assert_eq!(
            parse_as_vec("\u{9d}777;preexec\u{9c}".as_bytes()),
            vec![VTAction::OscDispatch(vec![
                b"777".to_vec(),
                b"preexec".to_vec(),
            ])]
        );
    }

    #[test]
    fn print_utf8() {
        assert_eq!(
            parse_as_vec("\u{af}".as_bytes()),
            vec![VTAction::Print('\u{af}')]
        );
    }

    #[test]
    fn utf8_control() {
        assert_eq!(
            parse_as_vec("\u{8d}".as_bytes()),
            vec![VTAction::ExecuteC0orC1(0x8d)]
        );
    }

    #[test]
    fn tmux_control() {
        assert_eq!(
            parse_as_vec("\x1bP1000phello\x1b\\".as_bytes()),
            vec![
                VTAction::DcsHook {
                    byte: b'p',
                    params: vec![1000],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                },
                VTAction::DcsPut(b'h'),
                VTAction::DcsPut(b'e'),
                VTAction::DcsPut(b'l'),
                VTAction::DcsPut(b'l'),
                VTAction::DcsPut(b'o'),
                VTAction::DcsUnhook,
                VTAction::EscDispatch {
                    params: vec![],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                    byte: b'\\',
                }
            ]
        );
    }

    #[test]
    fn tmux_passthru() {
        // I'm not convinced that we *should* represent this tmux sequence
        // in this way, but it is how it currently maps.
        // It's worth noting that we see this as final byte `t` here, which
        // collides with decVT105G in https://vt100.net/emu/dcsseq_dec.html
        assert_eq!(
            parse_as_vec("\x1bPtmux;data\x1b\\".as_bytes()),
            vec![
                VTAction::DcsHook {
                    byte: b't',
                    params: vec![],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                },
                VTAction::DcsPut(b'm'),
                VTAction::DcsPut(b'u'),
                VTAction::DcsPut(b'x'),
                VTAction::DcsPut(b';'),
                VTAction::DcsPut(b'd'),
                VTAction::DcsPut(b'a'),
                VTAction::DcsPut(b't'),
                VTAction::DcsPut(b'a'),
                VTAction::DcsUnhook,
                VTAction::EscDispatch {
                    params: vec![],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                    byte: b'\\',
                }
            ]
        );
    }

    #[test]
    fn kitty_img() {
        assert_eq!(
            parse_as_vec("\x1b_Gf=24,s=10,v=20;payload\x1b\\".as_bytes()),
            vec![
                VTAction::ApcDispatch(b"Gf=24,s=10,v=20;payload".to_vec()),
                VTAction::EscDispatch {
                    params: vec![],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                    byte: b'\\',
                }
            ]
        );
    }

    #[test]
    fn sixel() {
        assert_eq!(
            parse_as_vec("\x1bPqhello\x1b\\".as_bytes()),
            vec![
                VTAction::DcsHook {
                    byte: b'q',
                    params: vec![],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                },
                VTAction::DcsPut(b'h'),
                VTAction::DcsPut(b'e'),
                VTAction::DcsPut(b'l'),
                VTAction::DcsPut(b'l'),
                VTAction::DcsPut(b'o'),
                VTAction::DcsUnhook,
                VTAction::EscDispatch {
                    params: vec![],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                    byte: b'\\',
                }
            ]
        );
    }

    #[test]
    fn test_ommitted_dcs_param() {
        assert_eq!(
            parse_as_vec("\x1bP;1q\x1b\\".as_bytes()),
            vec![
                VTAction::DcsHook {
                    byte: b'q',
                    params: vec![0, 1],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                },
                VTAction::DcsUnhook,
                VTAction::EscDispatch {
                    params: vec![],
                    intermediates: vec![],
                    ignored_excess_intermediates: false,
                    byte: b'\\',
                }
            ]
        );
    }

    #[test]
    fn test_scan_printable_ascii_exhaustive() {
        assert_eq!(scan_printable_ascii(b""), 0);

        // Check every byte value 0..=255 at every offset across SSE2 (16B),
        // SWAR (8B), and scalar tail boundaries.
        let mut buf = [b'A'; 64];
        for pos in 0..=33 {
            for b in 0u8..=255 {
                buf[pos] = b;
                let expected = if (0x20..=0x7f).contains(&b) { 64 } else { pos };
                assert_eq!(
                    scan_printable_ascii(&buf),
                    expected,
                    "pos={} byte=0x{:02x}",
                    pos,
                    b
                );
            }
            buf[pos] = b'A';
        }

        // Check all slice lengths 0..=36 (full printable and trailing stop byte).
        for len in 0..=36 {
            let mut v = vec![b'~'; len];
            assert_eq!(scan_printable_ascii(&v), len);
            if len > 0 {
                v[len - 1] = 0x1f;
                assert_eq!(scan_printable_ascii(&v), len - 1);
                v[len - 1] = 0x80;
                assert_eq!(scan_printable_ascii(&v), len - 1);
                v[len - 1] = 0x20;
                assert_eq!(scan_printable_ascii(&v), len);
                v[len - 1] = 0x7f;
                assert_eq!(scan_printable_ascii(&v), len);
            }
        }
    }

    #[test]
    fn test_scan_osc_ascii_exhaustive() {
        assert_eq!(scan_osc_ascii(b""), 0);

        let mut buf = [b'A'; 64];
        for pos in 0..=33 {
            for b in 0u8..=255 {
                buf[pos] = b;
                let expected = if (0x20..=0x7f).contains(&b) && b != b';' {
                    64
                } else {
                    pos
                };
                assert_eq!(
                    scan_osc_ascii(&buf),
                    expected,
                    "pos={} byte=0x{:02x}",
                    pos,
                    b
                );
            }
            buf[pos] = b'A';
        }

        for len in 0..=36 {
            let mut v = vec![b'x'; len];
            assert_eq!(scan_osc_ascii(&v), len);
            if len > 0 {
                v[len - 1] = b';';
                assert_eq!(scan_osc_ascii(&v), len - 1);
                v[len - 1] = b':';
                assert_eq!(scan_osc_ascii(&v), len);
                v[len - 1] = b'<';
                assert_eq!(scan_osc_ascii(&v), len);
            }
        }
    }

    #[test]
    fn test_parse_matches_parse_byte_all_states_and_chunks() {
        let mut stream = Vec::new();
        for b in 0u8..=255 {
            stream.push(b);
            stream.extend_from_slice(&[0x1b, b]);
            stream.extend_from_slice(&[0x1b, b'[', b'1', b';', b, b'm']);
            stream.extend_from_slice(&[0x1b, b']', b'0', b';', b, 0x07]);
            stream.extend_from_slice(&[0x1b, b'_', b'G', b, 0x1b, b'\\']);
            stream.extend_from_slice(&[0x1b, b'P', b'q', b, 0x1b, b'\\']);
        }
        // Long runs crossing 8/16/32/64 byte boundaries in Ground, OSC, and APC
        for len in [0usize, 1, 7, 8, 9, 15, 16, 17, 31, 32, 33, 64] {
            stream.resize(stream.len() + len, b'a');
            stream.extend_from_slice(b"\x1b]8;;");
            stream.resize(stream.len() + len, b'u');
            stream.extend_from_slice(b"\x1b\\");
            stream.extend_from_slice(b"\x1b_G");
            stream.resize(stream.len() + len, b'p');
            stream.extend_from_slice(b"\x1b\\");
        }
        // UTF-8 inside Ground and OSC, including C1 ST encoded as UTF-8
        stream.extend_from_slice("\x1b]0;caf\u{e9}\u{9c}hello\u{af}\u{8d}".as_bytes());
        // OSC exceeding MAX_OSC parameters (exercises `full == true` in `put_ascii_bytes`)
        stream.extend_from_slice(b"\x1b]");
        for i in 0..MAX_OSC + 4 {
            if i > 0 {
                stream.push(b';');
            }
            stream.extend_from_slice(b"param_value_long_enough_for_simd");
        }
        stream.push(0x07);

        let mut ref_parser = VTParser::new();
        let mut ref_actor = CollectingVTActor::default();
        for &b in &stream {
            ref_parser.parse_byte(b, &mut ref_actor);
        }
        let expected = ref_actor.into_vec();

        assert_eq!(parse_as_vec(&stream), expected);

        for &chunk_size in &[1usize, 3, 7, 8, 15, 16, 17, 31, 32, 33, 64] {
            let mut parser = VTParser::new();
            let mut actor = CollectingVTActor::default();
            for chunk in stream.chunks(chunk_size) {
                parser.parse(chunk, &mut actor);
            }
            assert_eq!(
                actor.into_vec(),
                expected,
                "chunk_size={} diverged from parse_byte",
                chunk_size
            );
        }
    }

    #[test]
    fn test_buffer_retention_policy() {
        let mut parser = VTParser::new();
        let mut actor = CollectingVTActor::default();

        // Small OSC (<= MAX_RETAINED_BUFFER_CAPACITY) keeps its warm allocation
        // across subsequent ESC/CSI/OSC transitions.
        let small_osc = b"\x1b]8;;https://example.com/path/to/file.rs\x1b\\\x1b[0m";
        parser.parse(small_osc, &mut actor);
        let retained_cap = parser.osc.buffer.capacity();
        assert!(
            retained_cap > 0 && retained_cap <= MAX_RETAINED_BUFFER_CAPACITY,
            "expected retained osc capacity in 1..={}, got {}",
            MAX_RETAINED_BUFFER_CAPACITY,
            retained_cap
        );
        let retained_ptr = parser.osc.buffer.as_ptr();

        // A second same-size OSC reuses the exact same allocation without realloc.
        parser.parse(small_osc, &mut actor);
        assert_eq!(parser.osc.buffer.as_ptr(), retained_ptr);
        assert_eq!(parser.osc.buffer.capacity(), retained_cap);

        // Oversized OSC (> MAX_RETAINED_BUFFER_CAPACITY) releases its heap buffer
        // once completed, both when terminated by BEL and when terminated by ESC \.
        let mut large_osc = Vec::from(&b"\x1b]52;c;"[..]);
        large_osc.resize(large_osc.len() + MAX_RETAINED_BUFFER_CAPACITY + 256, b'A');
        large_osc.push(0x07);
        parser.parse(&large_osc, &mut actor);
        assert_eq!(
            parser.osc.buffer.capacity(),
            0,
            "oversized BEL-terminated OSC buffer should shrink back to 0"
        );

        let mut large_osc_st = Vec::from(&b"\x1b]52;c;"[..]);
        large_osc_st.resize(
            large_osc_st.len() + MAX_RETAINED_BUFFER_CAPACITY + 256,
            b'B',
        );
        large_osc_st.extend_from_slice(b"\x1b\\");
        parser.parse(&large_osc_st, &mut actor);
        assert_eq!(
            parser.osc.buffer.capacity(),
            0,
            "oversized ST-terminated OSC buffer should shrink back to 0"
        );

        // Verify `clear_and_trim` boundary directly at `MAX_RETAINED_BUFFER_CAPACITY`
        // and `MAX_RETAINED_BUFFER_CAPACITY + 1`.
        let mut buf = Vec::with_capacity(MAX_RETAINED_BUFFER_CAPACITY);
        buf.extend_from_slice(b"retained");
        clear_and_trim(&mut buf);
        assert!(buf.is_empty());
        assert_eq!(buf.capacity(), MAX_RETAINED_BUFFER_CAPACITY);

        let mut big = Vec::with_capacity(MAX_RETAINED_BUFFER_CAPACITY + 1);
        big.extend_from_slice(b"trimmed");
        clear_and_trim(&mut big);
        assert!(big.is_empty());
        assert_eq!(big.capacity(), 0);
    }
}
