//! Pictures of a page as the person asks for them: what is on screen, or the
//! whole page as far down as one picture may reach.

use zephium_core::geometry::Rect;

/// The longest side of a picture, in its own pixels.
pub const MAX_SHOT_SIDE: f64 = 16_384.0;
/// The most memory a picture may take once decoded, four bytes a pixel. A page
/// that never ends stops here.
pub const MAX_SHOT_BYTES: f64 = 64.0 * 1024.0 * 1024.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotArea {
    Visible,
    Full,
    /// What is on screen as a small, quick picture: only to be dimmed behind
    /// something of the browser's own.
    Backdrop,
}

#[derive(Clone, Debug)]
pub struct PageShot {
    /// The encoded picture: a PNG, or a JPEG for a backdrop.
    pub png: Vec<u8>,
    /// Where the page stands in the window, in the interface's own pixels.
    pub frame: Rect,
    /// The page went on below what the picture holds.
    pub clamped: bool,
}

/// How much of a page of `size` CSS pixels fits in one picture at `scale`
/// picture pixels each, and whether anything was left out.
pub(crate) fn full_page(size: (f64, f64), scale: f64) -> Option<(f64, f64, bool)> {
    let (width, height) = size;
    if ![width, height, scale].into_iter().all(f64::is_finite)
        || width < 1.0
        || height < 1.0
        || !(0.1..=16.0).contains(&scale)
    {
        return None;
    }
    let wide = (width * scale).ceil().min(MAX_SHOT_SIDE);
    // One row less, so rounding up in the page cannot pass the limit.
    let most = (MAX_SHOT_BYTES / 4.0 / wide).floor().min(MAX_SHOT_SIDE) - 1.0;
    let tall = (height * scale).ceil();
    let shown = (
        (wide / scale).min(width),
        if tall > most { most / scale } else { height },
    );
    Some((shown.0, shown.1, tall > most || width * scale > wide))
}

/// The physical rectangle of a page's window in the interface's pixels.
pub(crate) fn frame_of(rect: (i32, i32, i32, i32), scale: f64) -> Option<Rect> {
    let (x, y, width, height) = rect;
    (scale.is_finite() && scale > 0.0 && width > 0 && height > 0).then(|| {
        Rect::new(
            f64::from(x) / scale,
            f64::from(y) / scale,
            f64::from(width) / scale,
            f64::from(height) / scale,
        )
    })
}

/// Where a picture of what is on screen has to be drawn to lie on the page
/// pixel for pixel. The renderer rounds a page of broken size up, so its
/// picture can be a pixel larger than the page's window.
pub(crate) fn drawn_over(frame: Rect, picture: (u32, u32), scale: f64) -> Rect {
    let side = |own: f64, pixels: u32| {
        let exact = f64::from(pixels) / scale;
        if (exact - own).abs() * scale <= 2.0 {
            exact
        } else {
            own
        }
    };
    Rect::new(
        frame.x,
        frame.y,
        side(frame.width, picture.0),
        side(frame.height, picture.1),
    )
}

/// Width and height from a PNG's own header.
pub(crate) fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let word = |at: usize| {
        let bytes = png.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    };
    png.starts_with(b"\x89PNG\r\n\x1a\n")
        .then(|| Some((word(16)?, word(20)?)))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_lies_on_the_page_pixel_for_pixel() {
        let frame = Rect::new(10.0, 20.0, 1184.0 / 1.25, 761.0 / 1.25);
        let drawn = drawn_over(frame, (1185, 762), 1.25);
        assert_eq!((drawn.x, drawn.y), (10.0, 20.0));
        assert_eq!((drawn.width * 1.25, drawn.height * 1.25), (1185.0, 762.0));
        // A picture of something else is fitted, not trusted.
        assert_eq!(drawn_over(frame, (300, 200), 1.25), frame);
        assert_eq!(png_size(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(png_size(b"GIF89a"), None);
    }

    #[test]
    fn a_page_that_fits_is_taken_whole_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            assert_eq!(
                full_page((1280.0, 3000.0), scale),
                Some((1280.0, 3000.0, false)),
                "{scale}"
            );
        }
    }

    #[test]
    fn an_endless_page_stops_within_memory_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let (width, height, clamped) = full_page((1280.0, 5_000_000.0), scale).unwrap();
            assert!(clamped, "{scale}");
            let pixels = ((width * scale).ceil(), (height * scale).ceil());
            assert!(pixels.1 <= MAX_SHOT_SIDE, "{scale}");
            assert!(pixels.0 * pixels.1 * 4.0 <= MAX_SHOT_BYTES, "{scale}");
        }
        assert!(full_page((100_000.0, 100.0), 1.0).unwrap().2);
        for size in [(0.0, 10.0), (f64::NAN, 10.0), (10.0, f64::INFINITY)] {
            assert_eq!(full_page(size, 1.0), None);
        }
        assert_eq!(full_page((10.0, 10.0), 0.0), None);
    }

    #[test]
    fn the_frame_is_where_the_interface_draws_it() {
        for scale in [1.0, 1.25, 1.5] {
            let physical = |value: f64| (value * scale) as i32;
            let frame = frame_of(
                (
                    physical(240.0),
                    physical(80.0),
                    physical(1000.0),
                    physical(720.0),
                ),
                scale,
            );
            assert_eq!(
                frame,
                Some(Rect::new(240.0, 80.0, 1000.0, 720.0)),
                "{scale}"
            );
        }
        assert_eq!(frame_of((0, 0, 0, 10), 1.0), None);
        assert_eq!(frame_of((0, 0, 10, 10), 0.0), None);
    }
}
