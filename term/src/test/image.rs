//! Tests for inline image protocol handling

use super::*;
use k9::assert_equal as assert_eq;
use wezterm_cell::image::{ImageCell, ImageDataType};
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

/// A kitty virtual placement (`U=1`) must not display anything at the
/// cursor position nor move the cursor; the image only shows where the
/// application prints U+10EEEE placeholder cells.
/// <https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders>
#[test]
fn kitty_virtual_placement_is_not_displayed_at_cursor() {
    let mut term = TestTerm::new(3, 10, 0);

    let seq = format!(
        "\x1b_Ga=T,U=1,i=42,c=2,r=2,t=d,f=100;{}\x1b\\",
        TINY_PNG_BASE64
    );
    term.print(seq.as_bytes());

    term.print("ok");
    assert_visible_contents(&term, file!(), line!(), &["ok", "", ""]);

    let no_images = term.screen().visible_lines()[0]
        .visible_cells()
        .all(|c| c.attrs().images().is_none());
    assert_eq!(no_images, true);
}

/// Placeholder cells reference a tile of a virtual placement through
/// their diacritics (row, column) and foreground color (image id), and
/// must resolve to that slice of the image rather than render as text.
#[test]
fn kitty_unicode_placeholder_shows_image_tiles() {
    let mut term = TestTerm::new(3, 10, 0);

    let seq = format!(
        "\x1b_Ga=T,U=1,i=42,c=2,r=2,t=d,f=100;{}\x1b\\",
        TINY_PNG_BASE64
    );
    term.print(seq.as_bytes());

    // Image id 42 encoded in the foreground color; row 0 in the first
    // diacritic; columns 0 and 1 in the second.
    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}");

    let lines = term.screen().visible_lines();
    let cells: Vec<_> = lines[0].visible_cells().collect();

    for (x, expected_left) in [(0usize, 0.0f32), (1usize, 0.5f32)] {
        // The placeholder text must not remain in the cell; it would
        // otherwise be subjected to font rendering
        assert_eq!(cells[x].str(), " ");
        let images = cells[x].attrs().images().expect("image tile attached");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].image_id(), Some(42));
        assert_eq!(images[0].top_left().x.into_inner(), expected_left);
        assert_eq!(images[0].top_left().y.into_inner(), 0.0);
        assert_eq!(images[0].bottom_right().x.into_inner(), expected_left + 0.5);
        assert_eq!(images[0].bottom_right().y.into_inner(), 0.5);
    }
}

/// Placeholders that omit the diacritics continue from the placeholder
/// cell to their left.
#[test]
fn kitty_unicode_placeholder_infers_omitted_diacritics() {
    let mut term = TestTerm::new(3, 10, 0);

    let seq = format!(
        "\x1b_Ga=T,U=1,i=42,c=2,r=2,t=d,f=100;{}\x1b\\",
        TINY_PNG_BASE64
    );
    term.print(seq.as_bytes());

    // Second cell has no diacritics at all: row continues, column advances
    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{30d}\u{305}\u{10eeee}");

    let lines = term.screen().visible_lines();
    let cells: Vec<_> = lines[0].visible_cells().collect();

    let first = &cells[0].attrs().images().expect("image tile attached")[0];
    assert_eq!(first.top_left().x.into_inner(), 0.0);
    assert_eq!(first.top_left().y.into_inner(), 0.5);

    let second = &cells[1].attrs().images().expect("image tile attached")[0];
    assert_eq!(second.top_left().x.into_inner(), 0.5);
    assert_eq!(second.top_left().y.into_inner(), 0.5);
}

/// A placeholder that doesn't reference any known virtual placement is
/// not ours to interpret; it must pass through as regular text.
#[test]
fn kitty_unicode_placeholder_without_placement_is_text() {
    let mut term = TestTerm::new(3, 10, 0);

    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{305}\u{305}");

    let lines = term.screen().visible_lines();
    let cell = lines[0].visible_cells().next().unwrap();
    assert_eq!(cell.str(), "\u{10eeee}\u{305}\u{305}");
    assert_eq!(cell.attrs().images().is_none(), true);
}

/// Clients like nvim's snacks.image create the virtual placement with an
/// explicit placement id (a=p,p=NN,U=1), but never emit the underline
/// color, so their placeholder cells don't encode a placement id. As in
/// kitty, such placeholders resolve to any virtual placement of the image.
#[test]
fn kitty_unicode_placeholder_without_placement_id_matches_any_placement() {
    let mut term = TestTerm::new(3, 10, 0);

    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,U=1,i=42,p=7,C=1,c=2,r=2\x1b\\");

    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{305}\u{305}");

    let lines = term.screen().visible_lines();
    let cells: Vec<_> = lines[0].visible_cells().collect();
    assert_eq!(cells[0].str(), " ");
    let images = cells[0].attrs().images().expect("image tile attached");
    assert_eq!(images[0].image_id(), Some(42));
}

/// Under tmux passthrough the graphics APC and the placeholder text
/// travel on independent paths and can arrive in either order. Cells
/// printed before the image and placement exist must resolve once both
/// have arrived.
#[test]
fn kitty_unicode_placeholder_resolves_when_placement_arrives_late() {
    let mut term = TestTerm::new(3, 10, 0);

    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{305}\u{305}");
    {
        let lines = term.screen().visible_lines();
        let cell = lines[0].visible_cells().next().unwrap();
        assert_eq!(cell.attrs().images().is_none(), true);
    }

    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=2,r=2\x1b\\");

    let lines = term.screen().visible_lines();
    let cells: Vec<_> = lines[0].visible_cells().collect();
    assert_eq!(cells[0].str(), " ");
    let images = cells[0].attrs().images().expect("resolved tile");
    assert_eq!(images[0].image_id(), Some(42));
}

/// Prints the first two tiles of a 2x2 placement of image 42, the placement
/// created with the given extra keys.
fn placeholder_tiles(rows: usize, scrollback: usize, placement_keys: &str) -> TestTerm {
    let mut term = TestTerm::new(rows, 10, scrollback);
    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print(format!("\x1b_Ga=p,U=1,i=42,C=1,c=2,r=2{}\x1b\\", placement_keys).as_bytes());
    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}");
    term
}

fn tile_left(line: &Line, x: usize) -> f32 {
    let cell = line.visible_cells().nth(x).unwrap();
    cell.attrs().images().expect("image tile attached")[0]
        .top_left()
        .x
        .into_inner()
}

/// The image is fit into the placement's grid when rendering, so that it
/// keeps its aspect ratio however the client sized the grid.
#[test]
fn kitty_unicode_placeholder_tiles_fit_to_grid() {
    let term = placeholder_tiles(3, 0, "");
    let lines = term.screen().visible_lines();
    let cell = lines[0].visible_cells().next().unwrap();
    let images = cell.attrs().images().expect("image tile attached");
    assert_eq!(images[0].fits_to_grid(), true);
}

/// A client that replaces a virtual placement, for example to redraw it at
/// a new size, must see existing placeholder cells cut from the new grid.
#[test]
fn kitty_unicode_placeholder_rebinds_to_replaced_placement() {
    let mut term = placeholder_tiles(3, 0, "");
    assert_eq!(tile_left(&term.screen().visible_lines()[0], 1), 0.5);

    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=4,r=4\x1b\\");

    assert_eq!(tile_left(&term.screen().visible_lines()[0], 1), 0.25);
}

/// neovim doesn't emit the underline color that encodes a placement id, so
/// placeholders of a placement with an explicit id must rebind as well.
#[test]
fn kitty_unicode_placeholder_rebinds_without_encoded_placement_id() {
    let mut term = placeholder_tiles(3, 0, ",p=7");

    term.print("\x1b_Ga=p,U=1,i=42,p=7,C=1,c=4,r=4\x1b\\");

    assert_eq!(tile_left(&term.screen().visible_lines()[0], 1), 0.25);
}

/// Replacing a placement must reach placeholders that have scrolled away.
#[test]
fn kitty_unicode_placeholder_in_scrollback_rebinds_to_replaced_placement() {
    let mut term = placeholder_tiles(3, 10, "");
    term.print("\x1b[39m\r\n\n\n\n");
    assert_eq!(term.screen().scrollback_rows() > 3, true);

    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=4,r=4\x1b\\");

    assert_eq!(tile_left(&term.screen().all_lines()[0], 1), 0.25);
}

/// As in kitty, a placeholder outside the grid shows nothing, but keeps
/// its place: shrinking a placement and growing it back shows it again.
#[test]
fn kitty_unicode_placeholder_outside_the_grid_shows_when_it_grows() {
    let mut term = placeholder_tiles(3, 0, "");

    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=1,r=2\x1b\\");
    assert_eq!(tile_left(&term.screen().visible_lines()[0], 1), 1.0);

    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=2,r=2\x1b\\");
    assert_eq!(tile_left(&term.screen().visible_lines()[0], 1), 0.5);
}

/// The same holds for a placeholder printed outside the grid.
#[test]
fn kitty_unicode_placeholder_printed_outside_the_grid_shows_when_it_grows() {
    let mut term = placeholders_of(42, "\u{10eeee}\u{305}\u{30e}");
    assert_eq!(tile_at(&term, 0).top_left().x.into_inner(), 1.0);

    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=4,r=2\x1b\\");
    assert_eq!(tile_at(&term, 0).top_left().x.into_inner(), 0.5);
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

/// Clients swap what a placeholder grid shows (a video frame, a before /
/// after toggle) by retransmitting under the same image id and leaving the
/// placeholder cells alone, which are unchanged text to them. As in kitty,
/// the cells must show the new image without being reprinted.
#[test]
fn kitty_unicode_placeholder_follows_retransmitted_image() {
    let mut term = TestTerm::new(3, 10, 0);

    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,U=1,i=42,c=2,r=2\x1b\\");
    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}");
    let printed = first_image(&term).hash();
    let seqno_before = term.screen().visible_lines()[0].current_seqno();

    let seq = format!("\x1b_Ga=t,i=42,t=d,f=32,s=2,v=2;{}\x1b\\", TINY_RGBA_BASE64);
    term.print(seq.as_bytes());

    let lines = term.screen().visible_lines();
    for cell in lines[0].visible_cells().take(2) {
        let images = cell.attrs().images().expect("image tile attached");
        assert_ne!(images[0].image_data().hash(), printed);
    }
    // The line must be marked changed, or the gui never repaints it
    assert_ne!(lines[0].current_seqno(), seqno_before);
}

/// Prints a 2x1 placeholder grid for image 42 on the first row, then
/// pushes it into scrollback with ordinary output.
fn placeholders_scrolled_into_scrollback() -> TestTerm {
    let mut term = TestTerm::new(3, 10, 10);

    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,U=1,i=42,c=2,r=1\x1b\\");
    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}");
    term.print("\x1b[39m\r\n\n\n\n");

    let first_line = &term.screen().all_lines()[0];
    assert_eq!(term.screen().scrollback_rows() > 3, true);
    assert_eq!(
        first_line
            .visible_cells()
            .next()
            .unwrap()
            .attrs()
            .images()
            .is_some(),
        true
    );
    term
}

/// Updating an image must reach placeholders that have since scrolled
/// out of view, as kitty resolves them by id however far back they are.
#[test]
fn kitty_unicode_placeholder_in_scrollback_follows_retransmitted_image() {
    let mut term = placeholders_scrolled_into_scrollback();
    let printed = term.screen().all_lines()[0]
        .visible_cells()
        .next()
        .and_then(|cell| cell.attrs().images())
        .expect("image tile attached")[0]
        .image_data()
        .hash();

    let seq = format!("\x1b_Ga=t,i=42,t=d,f=32,s=2,v=2;{}\x1b\\", TINY_RGBA_BASE64);
    term.print(seq.as_bytes());

    let lines = term.screen().all_lines();
    for cell in lines[0].visible_cells().take(2) {
        let images = cell.attrs().images().expect("image tile attached");
        assert_ne!(images[0].image_data().hash(), printed);
    }
}

/// Deleting an image must detach it from placeholders in scrollback too,
/// or scrolling back shows an image the client has deleted.
#[test]
fn kitty_unicode_placeholder_in_scrollback_is_detached_on_delete() {
    let mut term = placeholders_scrolled_into_scrollback();

    term.print("\x1b_Ga=d,d=I,i=42\x1b\\");

    let lines = term.screen().all_lines();
    for cell in lines[0].visible_cells().take(2) {
        assert_eq!(cell.attrs().images().is_none(), true);
    }
}

/// Whether any cell on the primary screen still shows the given image.
fn primary_screen_shows(term: &TestTerm, image_id: u32) -> bool {
    term.screen().all_lines().iter().any(|line| {
        line.visible_cells().any(|cell| {
            cell.attrs().images().map_or(false, |images| {
                images.iter().any(|im| im.image_id() == Some(image_id))
            })
        })
    })
}

/// Updating an image while a fullscreen app holds the alternate screen
/// must still reach placeholders on the primary screen, or they show the
/// old image once the app exits.
#[test]
fn kitty_unicode_placeholder_on_inactive_screen_follows_retransmitted_image() {
    let mut term = TestTerm::new(3, 10, 0);

    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,U=1,i=42,c=2,r=1\x1b\\");
    term.print("\x1b[38;2;0;0;42m");
    term.print("\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}");
    term.print("\x1b[39m");
    let printed = first_image(&term).hash();

    term.print("\x1b[?1049h");
    let seq = format!("\x1b_Ga=t,i=42,t=d,f=32,s=2,v=2;{}\x1b\\", TINY_RGBA_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b[?1049l");

    assert_ne!(first_image(&term).hash(), printed);
}

/// Deleting an image while the alternate screen is active must detach it
/// from the primary screen as well, for placeholders and for regular
/// placements alike.
#[test]
fn kitty_delete_reaches_inactive_screen() {
    let mut term = TestTerm::new(3, 10, 0);

    // A regular placement of image 7, and a placeholder of image 42
    let seq = format!(
        "\x1b_Ga=T,i=7,c=1,r=1,C=1,t=d,f=100;{}\x1b\\",
        TINY_PNG_BASE64
    );
    term.print(seq.as_bytes());
    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,U=1,i=42,c=1,r=1\x1b\\");
    term.print("\r\n\x1b[38;2;0;0;42m\u{10eeee}\u{305}\u{305}\x1b[39m");
    assert_eq!(primary_screen_shows(&term, 7), true);
    assert_eq!(primary_screen_shows(&term, 42), true);

    term.print("\x1b[?1049h");
    term.print("\x1b_Ga=d,d=I,i=7\x1b\\");
    term.print("\x1b_Ga=d,d=I,i=42\x1b\\");
    term.print("\x1b[?1049l");

    assert_eq!(primary_screen_shows(&term, 7), false);
    assert_eq!(primary_screen_shows(&term, 42), false);
}

/// Resizing drops blank lines between the cursor and the bottom of the
/// screen. A line of image cells is spaces with images attached, and must
/// survive even when the cursor has moved above it, as TUIs do.
#[test]
fn image_lines_below_the_cursor_survive_resize() {
    let mut term = TestTerm::new(4, 10, 0);
    term.print("top\r\n");
    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,U=1,i=42,c=2,r=1\x1b\\");
    term.print("\x1b[38;2;0;0;42m\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}\x1b[39m");
    term.print("\x1b[1;1H");

    term.resize(TerminalSize {
        rows: 6,
        cols: 10,
        pixel_width: 0,
        pixel_height: 0,
        dpi: 0,
    });

    let lines = term.screen().visible_lines();
    let cell = lines[1].visible_cells().next().unwrap();
    assert_eq!(cell.attrs().images().is_some(), true);
}

/// Image `image_id` with a 2x2 virtual placement, then `text` printed in
/// the foreground color that encodes the id's low 24 bits.
fn placeholders_of(image_id: u32, text: &str) -> TestTerm {
    let mut term = TestTerm::new(3, 10, 0);
    let seq = format!(
        "\x1b_Ga=t,i={},t=d,f=100;{}\x1b\\",
        image_id, TINY_PNG_BASE64
    );
    term.print(seq.as_bytes());
    term.print(format!("\x1b_Ga=p,U=1,i={},C=1,c=2,r=2\x1b\\", image_id).as_bytes());
    let low = image_id & 0xff_ffff;
    term.print(
        format!(
            "\x1b[38;2;{};{};{}m",
            low >> 16,
            (low >> 8) & 0xff,
            low & 0xff
        )
        .as_bytes(),
    );
    term.print(text);
    term
}

fn tile_at(term: &TestTerm, x: usize) -> ImageCell {
    let lines = term.screen().visible_lines();
    let cell = lines[0].visible_cells().nth(x).unwrap();
    cell.attrs().images().expect("image tile attached")[0].clone()
}

/// As in kitty, a combining mark that isn't in the diacritics table counts
/// as omitted, and marks beyond the third are ignored.
#[test]
fn kitty_unicode_placeholder_ignores_unknown_and_extra_diacritics() {
    // U+0300 isn't in the table: the column continues from the left
    let term = placeholders_of(42, "\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{300}");
    assert_eq!(tile_at(&term, 1).top_left().x.into_inner(), 0.5);

    let term = placeholders_of(42, "\u{10eeee}\u{305}\u{305}\u{305}\u{30d}");
    assert_eq!(tile_at(&term, 0).image_id(), Some(42));
}

/// The high byte of the image id continues from the left like row and
/// column do, so a client only needs to give it on the first cell.
#[test]
fn kitty_unicode_placeholder_infers_the_image_id_high_byte() {
    let image_id = (1 << 24) | 42;
    let term = placeholders_of(image_id, "\u{10eeee}\u{305}\u{305}\u{30d}\u{10eeee}");
    assert_eq!(tile_at(&term, 0).image_id(), Some(image_id));
    assert_eq!(tile_at(&term, 1).image_id(), Some(image_id));
    assert_eq!(tile_at(&term, 1).top_left().x.into_inner(), 0.5);
}

/// A placeholder whose row differs from the one to its left starts a new
/// run, and its omitted column is 0, not the next column.
#[test]
fn kitty_unicode_placeholder_on_another_row_starts_a_new_run() {
    let term = placeholders_of(42, "\u{10eeee}\u{305}\u{305}\u{10eeee}\u{30d}");
    let tile = tile_at(&term, 1);
    assert_eq!(tile.top_left().x.into_inner(), 0.0);
    assert_eq!(tile.top_left().y.into_inner(), 0.5);
}

/// As in kitty, a placeholder that encodes a placement id refers to
/// exactly that placement, not to the image's placement without an id.
#[test]
fn kitty_unicode_placeholder_with_placement_id_needs_that_placement() {
    // Underline color 7 encodes placement id 7; only an id-less one exists
    let term = placeholders_of(42, "\x1b[58;2;0;0;7m\u{10eeee}\u{305}\u{305}");
    let lines = term.screen().visible_lines();
    let cell = lines[0].visible_cells().next().unwrap();
    assert_eq!(cell.attrs().images().is_none(), true);
}

/// Retransmitting an image updates its placeholder tiles, but not a
/// regular placement of the same image on a row in between.
#[test]
fn kitty_retransmit_leaves_regular_placements_alone() {
    let mut term = TestTerm::new(6, 10, 0);
    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=2,r=1\x1b\\");
    let placeholders = "\x1b[38;2;0;0;42m\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}\x1b[39m";
    term.print(placeholders);
    term.print("\r\n\x1b_Ga=p,i=42,p=5,C=1,c=2,r=1\x1b\\\r\n");
    term.print(placeholders);

    let hash_at = |term: &TestTerm, y: usize| {
        let lines = term.screen().visible_lines();
        let cell = lines[y].visible_cells().next().unwrap();
        cell.attrs().images().expect("image attached")[0]
            .image_data()
            .hash()
    };
    let printed = hash_at(&term, 1);

    let seq = format!("\x1b_Ga=t,i=42,t=d,f=32,s=2,v=2;{}\x1b\\", TINY_RGBA_BASE64);
    term.print(seq.as_bytes());

    assert_ne!(hash_at(&term, 0), printed);
    assert_ne!(hash_at(&term, 2), printed);
    assert_eq!(hash_at(&term, 1), printed);
}

/// Placeholders that encode no placement id resolve to a placement that has
/// one; deleting that placement must detach their tiles too.
#[test]
fn kitty_delete_reaches_placeholders_without_encoded_placement_id() {
    for delete in [
        "\x1b_Ga=d,d=i,i=42,p=5\x1b\\",
        "\x1b_Ga=d,d=i,i=42\x1b\\",
        "\x1b_Ga=d\x1b\\",
    ] {
        let mut term = placeholder_tiles(3, 0, ",p=5");
        assert_eq!(tile_left(&term.screen().visible_lines()[0], 1), 0.5);

        term.print(delete);

        let lines = term.screen().visible_lines();
        for cell in lines[0].visible_cells().take(2) {
            assert_eq!(cell.attrs().images().is_none(), true);
        }
    }
}

/// A regular put without a placement id replaces the image's regular
/// placements only; its placeholders keep showing, as in kitty.
#[test]
fn kitty_regular_put_leaves_placeholders_alone() {
    let mut term = placeholder_tiles(4, 0, "");

    term.print("\x1b[39m\r\n\x1b_Ga=p,i=42,C=1,c=2,r=1\x1b\\");

    let lines = term.screen().visible_lines();
    for cell in lines[0].visible_cells().take(2) {
        assert_eq!(cell.attrs().images().is_some(), true);
    }
}

/// A placement id names one placement: a virtual put with the id of a
/// regular placement replaces it, as in kitty.
#[test]
fn kitty_virtual_put_replaces_the_regular_placement_it_names() {
    let mut term = TestTerm::new(4, 10, 0);
    let seq = format!("\x1b_Ga=t,i=42,t=d,f=100;{}\x1b\\", TINY_PNG_BASE64);
    term.print(seq.as_bytes());
    term.print("\x1b_Ga=p,i=42,p=2,C=1,c=2,r=1\x1b\\");
    {
        let lines = term.screen().visible_lines();
        let cell = lines[0].visible_cells().next().unwrap();
        assert_eq!(cell.attrs().images().is_some(), true);
    }

    term.print("\x1b_Ga=p,U=1,i=42,p=2,c=2,r=1\x1b\\");

    let lines = term.screen().visible_lines();
    let cell = lines[0].visible_cells().next().unwrap();
    assert_eq!(cell.attrs().images().is_none(), true);
}

/// Placeholder tiles are recut when their placement is replaced even if
/// the image also has a regular placement without an id, the id their
/// tiles carry as well.
#[test]
fn kitty_rebind_ignores_regular_placements_of_the_image() {
    let mut term = placeholder_tiles(4, 0, "");
    term.print("\x1b[39m\r\n\x1b_Ga=p,i=42,C=1,c=2,r=1\x1b\\");

    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=4,r=4\x1b\\");

    assert_eq!(tile_left(&term.screen().visible_lines()[0], 1), 0.25);
}

/// A replaced placement may move its tiles to another z-index; a cell
/// holding a regular placement's slice too must stay in z-index order.
#[test]
fn kitty_rebind_keeps_a_cells_images_in_z_order() {
    let mut term = placeholder_tiles(4, 0, ",z=-1");
    term.print("\x1b[H\x1b_Ga=p,i=42,p=9,C=1,c=2,r=1,z=0\x1b\\");

    term.print("\x1b_Ga=p,U=1,i=42,C=1,c=2,r=2,z=5\x1b\\");

    let lines = term.screen().visible_lines();
    let cell = lines[0].visible_cells().next().unwrap();
    let z: Vec<i32> = cell
        .attrs()
        .images()
        .expect("images attached")
        .iter()
        .map(|im| im.z_index())
        .collect();
    assert_eq!(z, vec![0, 5]);
}
