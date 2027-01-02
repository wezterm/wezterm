use crate::parser::ParsedFont;
use crate::units::*;
use config::FontRasterizerSelection;
use image::{ImageBuffer, Rgba};

/// The amount, as a number in [0,1], to horizontally skew a glyph when rendering synthetic
/// italics
pub(crate) const FAKE_ITALIC_SKEW: f64 = 0.2;

pub mod colr;
pub mod freetype;
pub mod harfbuzz;

/// A bitmap representation of a glyph.
/// The data is stored as pre-multiplied RGBA 32bpp.
#[derive(Debug)]
pub struct RasterizedGlyph {
    pub data: Vec<u8>,
    pub height: usize,
    pub width: usize,
    pub bearing_x: PixelLength,
    pub bearing_y: PixelLength,
    pub has_color: bool,
    /// if true, glyphcache shouldn't need to scale the
    /// glyph to match metrics
    pub is_scaled: bool,
}

/// Rasterizes the specified glyph index in the associated font
/// and returns the generated bitmap
pub trait FontRasterizer {
    fn rasterize_glyph(
        &self,
        glyph_pos: u32,
        size: f64,
        dpi: u32,
    ) -> anyhow::Result<RasterizedGlyph>;
}

pub fn new_rasterizer(
    rasterizer: FontRasterizerSelection,
    handle: &ParsedFont,
    pixel_geometry: config::DisplayPixelGeometry,
) -> anyhow::Result<Box<dyn FontRasterizer>> {
    match rasterizer {
        FontRasterizerSelection::FreeType => Ok(Box::new(
            freetype::FreeTypeRasterizer::from_locator(handle, pixel_geometry)?,
        )),
        FontRasterizerSelection::Harfbuzz => Ok(Box::new(
            harfbuzz::HarfbuzzRasterizer::from_locator(handle)?,
        )),
    }
}

pub(crate) fn swap_red_and_blue<Container: std::ops::Deref<Target = [u8]> + std::ops::DerefMut>(
    image: &mut ImageBuffer<Rgba<u8>, Container>,
) {
    for pixel in image.pixels_mut() {
        let red = pixel[0];
        pixel[0] = pixel[2];
        pixel[2] = red;
    }
}

pub(crate) fn crop_to_non_transparent<Container>(
    image: &ImageBuffer<Rgba<u8>, Container>,
    bitmap_left: i32,
    bitmap_top: i32,
) -> (image::RgbaImage, PixelLength, PixelLength)
where
    Container: std::ops::Deref<Target = [u8]> + 'static,
{
    let (width, height) = image.dimensions();
    let (mut left, mut top) = (width, height);
    let (mut right, mut bottom) = (0, 0);
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel[3] != 0 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }

    if right == 0 {
        (left, top, right, bottom) = (0, 0, width, height);
    }

    let cropped = image::imageops::crop_imm(image, left, top, right - left, bottom - top);
    // FreeType measures up from the baseline, while bitmap rows increase downwards.
    (
        cropped.to_image(),
        PixelLength::new(f64::from(bitmap_left) + f64::from(left)),
        PixelLength::new(f64::from(bitmap_top) - f64::from(top)),
    )
}

#[test]
fn asymmetric_crop_preserves_glyph_position_and_edge_pixels() {
    let mut bitmap = image::RgbaImage::new(10, 8);
    bitmap.put_pixel(3, 1, Rgba([255; 4]));
    bitmap.put_pixel(5, 4, Rgba([1; 4]));

    let (cropped, x, y) = crop_to_non_transparent(&bitmap, -2, 6);
    assert_eq!((x.get(), y.get()), (1.0, 5.0));
    assert_eq!(cropped.dimensions(), (3, 4));
    assert_eq!(cropped[(0, 0)], Rgba([255; 4]));
    assert_eq!(cropped[(2, 3)], Rgba([1; 4]));
}

#[test]
fn single_ink_pixel_survives_cropping() {
    let mut bitmap = image::RgbaImage::new(4, 3);
    bitmap.put_pixel(3, 2, Rgba([255; 4]));
    let (cropped, x, y) = crop_to_non_transparent(&bitmap, 0, 1);
    assert_eq!(cropped.dimensions(), (1, 1));
    assert_eq!((x.get(), y.get()), (3.0, -1.0));
}

#[test]
fn fully_transparent_bitmap_keeps_its_bounds() {
    let bitmap = image::RgbaImage::new(4, 3);
    let (cropped, x, y) = crop_to_non_transparent(&bitmap, -1, 2);
    assert_eq!(cropped, bitmap);
    assert_eq!((x.get(), y.get()), (-1.0, 2.0));
}
