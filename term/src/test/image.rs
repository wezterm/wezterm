//! Tests for inline image protocol handling

use super::*;
use wezterm_cell::image::ImageDataType;
use wezterm_surface::change::ImageData;

/// A tiny but valid 11x11 PNG, base64 encoded.
/// Taken from the reproduction in <https://github.com/wezterm/wezterm/issues/6344>.
const TINY_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAsAAAALCAYAAACprHcmAAAACXBIWXMAAAGKAAABigEzlzBYAAAAOUlEQVQYlZXOwQ0AMAzCQEdi7yaT0xWAN7JuDCac2PQKYxflycOoICOKtPIuqFCg4/LzKxiz6xjyAYh9DR1sLUN1AAAAAElFTkSuQmCC";

/// Feeding a Kitty graphics escape that requests a zero-sized placement (here `r=0,h=0`)
/// must not panic the terminal.
/// Prior to the fix for <https://github.com/wezterm/wezterm/issues/6344> this divided by zero
/// while computing the per-cell pixel deltas and took down the whole pane.
#[test]
fn kitty_zero_dimension_image_does_not_panic() {
    let mut term = TestTerm::new(3, 10, 0);

    // a=T: transmit and display, t=d: data is directly embedded,
    // f=100: PNG, r=0/h=0: zero rows / zero source height.
    let seq = format!("\x1b_Gr=0,h=0,a=T,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());

    // The image is refused, so the cursor never moved;
    // Printing normal text and observing it confirms we recovered rather than crashing.
    term.print(b"ok");
    assert_visible_contents(&term, file!(), line!(), &["ok", "", ""]);
}

/// A well-formed Kitty graphic with non-zero dimensions should continue to be accepted.
/// The test passes as long as processing the image does not panic and the terminal remains usable.
#[test]
fn kitty_valid_image_is_accepted() {
    let mut term = TestTerm::new(3, 10, 0);

    let seq = format!("\x1b_Ga=T,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());

    // Printing normal text and observing it shifted confirms the terminal is usable.
    term.print(b"ok");
    assert_visible_contents(&term, file!(), line!(), &["  ok", "", ""]);
}

/// When the pty has no pixel size, `cell_pixel_width`/`cell_pixel_height` are zero.
/// Displaying an image sized in cells (ie: without explicit `c=`/`r=`) must not divide by zero.
/// This is a distinct crash from the zero-dimension image above and is not caught by that guard.
/// See <https://github.com/wezterm/wezterm/issues/6344>.
#[test]
fn kitty_image_with_zero_pixel_dimensions_does_not_panic() {
    let mut term = Terminal::new(
        TerminalSize {
            rows: 3,
            cols: 80,
            // No pixel size!
            pixel_width: 0,
            pixel_height: 0,
            dpi: 0,
        },
        Arc::new(TestTermConfig { scrollback: 0 }),
        "WezTerm",
        "O_o",
        Box::new(Vec::new()),
    );

    // No `c=`/`r=`, so the placement is computed from the (zero) cell pixel
    // size, exercising the divide that previously panicked.
    let seq = format!("\x1b_Ga=T,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.advance_bytes(seq.as_bytes());

    // The image is refused, so the cursor never moved;
    // Printing normal text and observing it confirms we recovered rather than crashing.
    term.advance_bytes(b"ok");
    assert_visible_contents(&term, file!(), line!(), &["ok", "", ""]);
}

/// A 2x2 RGBA image, base64 encoded.
const TINY_RGBA_BASE64: &str = "AQID/wQFBv8HCAn/CgsM/w==";

/// The image data attached to the first cell that carries one.
fn first_image(term: &TestTerm) -> Arc<ImageData> {
    for line in term.screen().visible_lines().iter() {
        for cell in line.visible_cells() {
            if let Some(im) = cell
                .attrs()
                .images()
                .and_then(|images| images.into_iter().next())
            {
                return Arc::clone(im.image_data());
            }
        }
    }
    panic!("no image was attached to the screen");
}

/// An Rgba8 stores the hash of its pixels and `compute_hash` reports it without
/// recomputing, so a kitty frame transmission that edits those pixels in place
/// must leave the stored hash describing what is now there.
#[test]
fn kitty_frame_edit_keeps_the_stored_hash_current() {
    let mut term = TestTerm::new(3, 10, 0);

    // a=T: transmit and display, f=32: RGBA, s/v: 2x2 pixels.
    let seq = format!("\x1b_Ga=T,t=d,f=32,s=2,v=2,i=1;{}\x1b\\", TINY_RGBA_BASE64);
    term.advance_bytes(seq.as_bytes());
    let transmitted_hash = first_image(&term).data().compute_hash();

    // a=f: transmit a frame, r=1: edit frame 1 in place, painting the top left
    // pixel opaque red over the 0x01,0x02,0x03 it arrived with.
    term.advance_bytes(b"\x1b_Ga=f,t=d,f=32,s=1,v=1,i=1,r=1,x=0,y=0;/wAA/w==\x1b\\");

    let image = first_image(&term);
    let image = image.data();
    let edited_hash = image.compute_hash();

    match &*image {
        ImageDataType::Rgba8 { data, .. } => {
            // Asserted on the pixels rather than on the hash, so a blit that
            // did nothing cannot be mistaken for a hash that went stale.
            k9::assert_equal!(&data[0..4], &[0xff, 0x00, 0x00, 0xff][..]);
            k9::assert_equal!(edited_hash, ImageDataType::hash_bytes(data));
        }
        other => panic!("expected Rgba8, got {:?}", other),
    }

    assert_ne!(edited_hash, transmitted_hash);
}

struct SharedWriter {
    buf: Arc<Mutex<Vec<u8>>>,
    flushed: std::sync::mpsc::Sender<()>,
}

impl std::io::Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buf.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let _ = self.flushed.send(());
        Ok(())
    }
}

fn kitty_test_term() -> (Terminal, Arc<Mutex<Vec<u8>>>, std::sync::mpsc::Receiver<()>) {
    let output = Arc::new(Mutex::new(Vec::new()));
    let (tx, rx) = std::sync::mpsc::channel();
    let term = Terminal::new(
        TerminalSize {
            rows: 5,
            cols: 20,
            pixel_width: 20 * 8,
            pixel_height: 5 * 16,
            dpi: 0,
        },
        Arc::new(TestTermConfig { scrollback: 0 }),
        "WezTerm",
        "O_o",
        Box::new(SharedWriter {
            buf: Arc::clone(&output),
            flushed: tx,
        }),
    );
    (term, output, rx)
}

fn wait_for_output(
    output: &Arc<Mutex<Vec<u8>>>,
    flushed: &std::sync::mpsc::Receiver<()>,
) -> String {
    flushed
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("timed out waiting for kitty response flush");
    while flushed.try_recv().is_ok() {}
    let bytes = std::mem::take(&mut *output.lock().unwrap());
    String::from_utf8(bytes).expect("valid utf-8 response")
}

fn finish_and_take_output(
    term: Terminal,
    output: Arc<Mutex<Vec<u8>>>,
    flushed: std::sync::mpsc::Receiver<()>,
) -> String {
    drop(term);
    loop {
        match flushed.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(()) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                panic!("timed out waiting for kitty writer thread to drain");
            }
        }
    }
    let bytes = std::mem::take(&mut *output.lock().unwrap());
    String::from_utf8(bytes).expect("valid utf-8 response")
}

#[test]
fn kitty_transmit_and_display_with_image_id_responds_ok() {
    let (mut term, output, flushed) = kitty_test_term();

    let seq = format!("\x1b_Ga=T,t=d,f=32,s=2,v=2,i=42;{}\x1b\\", TINY_RGBA_BASE64);
    term.advance_bytes(seq.as_bytes());
    k9::assert_equal!(wait_for_output(&output, &flushed), "\x1b_Gi=42;OK\x1b\\");

    // p=0 must be omitted from the response
    let seq_zero_placement = format!(
        "\x1b_Ga=T,t=d,f=32,s=2,v=2,i=44,p=0;{}\x1b\\",
        TINY_RGBA_BASE64
    );
    term.advance_bytes(seq_zero_placement.as_bytes());
    k9::assert_equal!(wait_for_output(&output, &flushed), "\x1b_Gi=44;OK\x1b\\");

    let seq_with_placement = format!(
        "\x1b_Ga=T,t=d,f=32,s=2,v=2,i=43,p=7;{}\x1b\\",
        TINY_RGBA_BASE64
    );
    term.advance_bytes(seq_with_placement.as_bytes());
    k9::assert_equal!(
        wait_for_output(&output, &flushed),
        "\x1b_Gi=43,p=7;OK\x1b\\"
    );
    k9::assert_equal!(finish_and_take_output(term, output, flushed), "");
}

#[test]
fn kitty_transmit_and_display_placement_responses() {
    let (mut term, output, flushed) = kitty_test_term();

    // Transmit only with explicit i=
    let transmit = format!("\x1b_Ga=t,t=d,f=32,s=2,v=2,i=10;{}\x1b\\", TINY_RGBA_BASE64);
    term.advance_bytes(transmit.as_bytes());
    k9::assert_equal!(wait_for_output(&output, &flushed), "\x1b_Gi=10;OK\x1b\\");

    // Display previously transmitted image with placement id (a=p,i=10,p=3)
    term.advance_bytes(b"\x1b_Ga=p,i=10,p=3\x1b\\");
    k9::assert_equal!(
        wait_for_output(&output, &flushed),
        "\x1b_Gi=10,p=3;OK\x1b\\"
    );

    // Display existing image with invalid placement geometry (r=0,h=0) -> EINVAL
    term.advance_bytes(b"\x1b_Ga=p,i=10,p=6,r=0,h=0\x1b\\");
    let einval_resp = wait_for_output(&output, &flushed);
    assert!(
        einval_resp.starts_with("\x1b_Gi=10,p=6;EINVAL:") && einval_resp.ends_with("\x1b\\"),
        "expected EINVAL response for invalid placement on existing image, got {:?}",
        einval_resp
    );

    // Display non-existent image should return ENOENT with i= and p=
    term.advance_bytes(b"\x1b_Ga=p,i=999,p=4\x1b\\");
    let err_resp = wait_for_output(&output, &flushed);
    assert!(
        err_resp.starts_with("\x1b_Gi=999,p=4;ENOENT:") && err_resp.ends_with("\x1b\\"),
        "expected ENOENT response for missing image, got {:?}",
        err_resp
    );

    // Specifying both i= and I= in Display must return EINVAL
    term.advance_bytes(b"\x1b_Ga=p,i=10,I=5,p=8\x1b\\");
    let both_resp = wait_for_output(&output, &flushed);
    assert!(
        both_resp.starts_with("\x1b_Gi=10,I=5,p=8;EINVAL:") && both_resp.ends_with("\x1b\\"),
        "expected EINVAL response when both i= and I= are specified, got {:?}",
        both_resp
    );

    k9::assert_equal!(finish_and_take_output(term, output, flushed), "");
}

#[test]
fn kitty_transmit_with_image_number_and_placement_responds_once() {
    let (mut term, output, flushed) = kitty_test_term();

    let seq = format!(
        "\x1b_Ga=T,t=d,f=32,s=2,v=2,I=5,p=2;{}\x1b\\",
        TINY_RGBA_BASE64
    );
    term.advance_bytes(seq.as_bytes());
    k9::assert_equal!(
        wait_for_output(&output, &flushed),
        "\x1b_Gi=1,I=5,p=2;OK\x1b\\"
    );

    // Display by image number (including i=0,I=5) resolves to image id 1
    term.advance_bytes(b"\x1b_Ga=p,i=0,I=5,p=9\x1b\\");
    k9::assert_equal!(
        wait_for_output(&output, &flushed),
        "\x1b_Gi=1,I=5,p=9;OK\x1b\\"
    );

    // Display missing image number returns ENOENT with I=
    term.advance_bytes(b"\x1b_Ga=p,I=77\x1b\\");
    let missing_no = wait_for_output(&output, &flushed);
    assert!(
        missing_no.starts_with("\x1b_GI=77;ENOENT:") && missing_no.ends_with("\x1b\\"),
        "expected ENOENT response for missing image number, got {:?}",
        missing_no
    );

    // Transmit+Display where placement fails (r=0,h=0) must emit a single EINVAL response
    let bad_place = format!(
        "\x1b_Ga=T,t=d,f=32,s=2,v=2,i=50,p=1,r=0,h=0;{}\x1b\\",
        TINY_RGBA_BASE64
    );
    term.advance_bytes(bad_place.as_bytes());
    let bad_place_resp = wait_for_output(&output, &flushed);
    assert!(
        bad_place_resp.starts_with("\x1b_Gi=50,p=1;EINVAL:") && bad_place_resp.ends_with("\x1b\\"),
        "expected single EINVAL response when placement fails, got {:?}",
        bad_place_resp
    );

    k9::assert_equal!(finish_and_take_output(term, output, flushed), "");
}

#[test]
fn kitty_chunked_transmit_and_display_responses_and_quiet() {
    let (mut term, output, flushed) = kitty_test_term();
    let (first, second) = TINY_RGBA_BASE64.split_at(8);

    // Multi-chunk a=T with i= and p= sends one OK response after the final chunk
    term.advance_bytes(format!("\x1b_Ga=T,t=d,f=32,s=2,v=2,i=20,p=5,m=1;{first}\x1b\\").as_bytes());
    term.advance_bytes(format!("\x1b_Gm=0;{second}\x1b\\").as_bytes());
    k9::assert_equal!(
        wait_for_output(&output, &flushed),
        "\x1b_Gi=20,p=5;OK\x1b\\"
    );

    // Corrupt base64 in a continuation chunk must still return EINVAL instead of hanging
    term.advance_bytes(format!("\x1b_Ga=T,t=d,f=32,s=2,v=2,i=22,p=6,m=1;{first}\x1b\\").as_bytes());
    term.advance_bytes(b"\x1b_Gm=0;***not-base64***\x1b\\");
    let bad_chunk_resp = wait_for_output(&output, &flushed);
    assert!(
        bad_chunk_resp.starts_with("\x1b_Gi=22,p=6;EINVAL:") && bad_chunk_resp.ends_with("\x1b\\"),
        "expected EINVAL for corrupt chunked base64, got {:?}",
        bad_chunk_resp
    );

    // Multi-chunk with q=1 on the first chunk suppresses OK even when final chunk omits q=
    term.advance_bytes(format!("\x1b_Ga=T,t=d,f=32,s=2,v=2,i=21,q=1,m=1;{first}\x1b\\").as_bytes());
    term.advance_bytes(format!("\x1b_Gm=0;{second}\x1b\\").as_bytes());

    // 3-chunk transfer with q=1 on the middle chunk also suppresses OK
    let (mid, tail) = second.split_at(8);
    term.advance_bytes(format!("\x1b_Ga=T,t=d,f=32,s=2,v=2,i=23,m=1;{first}\x1b\\").as_bytes());
    term.advance_bytes(format!("\x1b_Gq=1,m=1;{mid}\x1b\\").as_bytes());
    term.advance_bytes(format!("\x1b_Gm=0;{tail}\x1b\\").as_bytes());

    k9::assert_equal!(finish_and_take_output(term, output, flushed), "");
}

#[test]
fn kitty_anonymous_and_quiet_response_rules() {
    let (mut term, output, flushed) = kitty_test_term();

    // Anonymous images (no i=/I=, i=0, or I=0) send no response
    let anon = format!("\x1b_Ga=T,t=d,f=32,s=2,v=2;{}\x1b\\", TINY_RGBA_BASE64);
    term.advance_bytes(anon.as_bytes());
    let zero_id = format!("\x1b_Ga=T,t=d,f=32,s=2,v=2,i=0;{}\x1b\\", TINY_RGBA_BASE64);
    term.advance_bytes(zero_id.as_bytes());
    let zero_no = format!("\x1b_Ga=T,t=d,f=32,s=2,v=2,I=0;{}\x1b\\", TINY_RGBA_BASE64);
    term.advance_bytes(zero_no.as_bytes());
    term.advance_bytes(b"\x1b_Ga=p,I=0\x1b\\");

    // q=1 suppresses OK on transmit, but still reports errors
    let quiet_ok = format!(
        "\x1b_Ga=t,t=d,f=32,s=2,v=2,i=30,q=1;{}\x1b\\",
        TINY_RGBA_BASE64
    );
    term.advance_bytes(quiet_ok.as_bytes());

    term.advance_bytes(b"\x1b_Ga=p,i=998,q=1\x1b\\");
    let q1_err = wait_for_output(&output, &flushed);
    assert!(
        q1_err.starts_with("\x1b_Gi=998;ENOENT:") && q1_err.ends_with("\x1b\\"),
        "q=1 must still report ENOENT (and no prior OK responses), got {:?}",
        q1_err
    );

    // q=2 suppresses both OK and errors
    term.advance_bytes(b"\x1b_Ga=p,i=998,q=2\x1b\\");
    k9::assert_equal!(finish_and_take_output(term, output, flushed), "");
}
