//! Scanner work on pictures, in pure Rust on the CPU: find the page in a
//! photo, flatten it, straighten it, take off shadows and coloured ink,
//! and give it a clean look before it becomes a PDF page.
//!
//! No models and no GPU: every step is a classic image method. Picture
//! coordinates are pixels from the top-left corner; nothing here depends
//! on the reading direction of the text on the page.

mod background;
pub mod curve;
pub mod edges;
pub mod export;
pub mod filters;
pub mod layout;
mod lines;
pub mod marks;
mod place;
pub mod warp;

use std::path::Path;

use hc_core::{ComponentInfo, Readiness};
use image::{DynamicImage, GrayImage, RgbImage};

pub use edges::{Quad, find_page};
pub use filters::Filter;
pub use marks::Colours;
pub use place::{Place, Shape};
pub use warp::Paper;

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-imaging",
        purpose: "scan geometry, deskew, rotation, filters and image conversion",
        phase: 4,
        readiness: Readiness::Beta,
    }
}

/// What went wrong with a picture.
#[derive(Debug)]
pub enum ImagingError {
    /// The picture could not be read.
    Open(String),
    /// The result could not be written.
    Save(String),
}

impl std::fmt::Display for ImagingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImagingError::Open(e) => write!(f, "could not read the picture: {e}"),
            ImagingError::Save(e) => write!(f, "could not save the picture: {e}"),
        }
    }
}

impl std::error::Error for ImagingError {}

/// Reads a picture, turned upright the way the camera saved it.
pub fn open(path: &Path) -> Result<RgbImage, ImagingError> {
    use image::ImageDecoder;
    let err = |e: &dyn std::fmt::Display| ImagingError::Open(format!("{}: {e}", path.display()));
    let reader = image::ImageReader::open(path)
        .map_err(|e| err(&e))?
        .with_guessed_format()
        .map_err(|e| err(&e))?;
    let mut decoder = reader.into_decoder().map_err(|e| err(&e))?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| err(&e))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(on_white(img))
}

/// The picture without its transparency, as it looks on white paper.
fn on_white(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let img = img.to_rgba8();
    RgbImage::from_fn(img.width(), img.height(), |x, y| {
        let [r, g, b, a] = img.get_pixel(x, y).0;
        let a = u32::from(a);
        image::Rgb([r, g, b].map(|c| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8))
    })
}

/// A finished page, ready to save.
#[derive(Clone, Debug)]
pub enum Page {
    /// Colour.
    Colour(RgbImage),
    /// Shades of grey.
    Grey(GrayImage),
    /// Only black and white pixels, stored at one bit each.
    Bits(GrayImage),
}

impl Page {
    /// Width and height in pixels.
    pub fn size(&self) -> (u32, u32) {
        match self {
            Page::Colour(i) => i.dimensions(),
            Page::Grey(i) | Page::Bits(i) => i.dimensions(),
        }
    }

    /// The page as an ordinary picture.
    pub fn to_dynamic(&self) -> DynamicImage {
        match self {
            Page::Colour(i) => DynamicImage::ImageRgb8(i.clone()),
            Page::Grey(i) | Page::Bits(i) => DynamicImage::ImageLuma8(i.clone()),
        }
    }

    /// Saves as PNG, or as JPEG when the name ends in .jpg or .jpeg.
    pub fn save(&self, path: &Path) -> Result<(), ImagingError> {
        let jpeg = path
            .extension()
            .is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "jpg" | "jpeg"));
        let res = if jpeg {
            hc_core::files::write(path, export::jpeg(self, 85)).map_err(|e| e.to_string())
        } else {
            self.to_dynamic().save(path).map_err(|e| e.to_string())
        };
        res.map_err(|e| ImagingError::Save(format!("{}: {e}", path.display())))
    }
}

/// Everything that is done to one photo, in the order it is done.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The page's corners; `None` finds them, and falls back to the whole
    /// picture when no page is found.
    pub corners: Option<Quad>,
    /// Pull the page flat from its corners.
    pub flatten: bool,
    /// Take out a small tilt, measured on the text lines.
    pub straighten: bool,
    /// Straighten text lines that bend (a curled page or an open book):
    /// `None` does it when the lines clearly bend, `Some` always or never.
    pub curved: Option<bool>,
    /// Quarter turns clockwise.
    pub quarter_turns: u8,
    /// Mirror left to right.
    pub flip: bool,
    /// Coloured ink to turn into paper.
    pub remove_ink: Option<Colours>,
    /// Turn faint grey marks (watermarks) into paper.
    pub remove_faint: bool,
    /// Turn handwriting (any pen colour) into paper, where a finder is
    /// set ([`marks::set_handwriting_finder`]).
    pub remove_handwriting: bool,
    /// Shapes to paint over with the paper around them, in the photo's own
    /// pixels, so they stay on the same marks when the page is turned or
    /// cropped again ([`Place::shape_under`] makes one from a box on the
    /// finished page).
    pub erase: Vec<Shape>,
    /// The look.
    pub filter: Filter,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            corners: None,
            flatten: true,
            straighten: true,
            curved: None,
            quarter_turns: 0,
            flip: false,
            remove_ink: None,
            remove_faint: false,
            remove_handwriting: false,
            erase: Vec::new(),
            filter: Filter::Clean,
        }
    }
}

/// What a photo became.
#[derive(Clone, Debug)]
pub struct Scanned {
    /// The page.
    pub page: Page,
    /// The corners used (found or given).
    pub corners: Quad,
    /// True when no page was found and the whole picture was used.
    pub whole: bool,
    /// The paper size the page's shape matched, if any.
    pub paper: Option<Paper>,
    /// The tilt taken out, in degrees.
    pub tilt: f32,
    /// The bend of the text lines was taken out.
    pub curved: bool,
    /// Where each point of the photo landed.
    pub place: Place,
}

/// Turns a photo into a clean page.
pub fn scan(photo: &RgbImage, s: &Settings) -> Scanned {
    let (w, h) = photo.dimensions();
    let (corners, whole) = match s.corners {
        // Corners on the picture's own edges need no flattening, which
        // would only soften the page.
        Some(q) => (q, q.is_whole(w, h)),
        None => match find_page(photo) {
            Some(q) => (q, false),
            None => (Quad::whole(w, h), true),
        },
    };
    let (mut img, paper, flat) = if s.flatten && !whole {
        warp::flatten_placed(photo, &corners)
    } else {
        (photo.clone(), None, None)
    };
    let mut place = Place {
        flat,
        size: img.dimensions(),
        turns: s.quarter_turns % 4,
        flip: s.flip,
        ..Place::default()
    };
    let mut tilt = 0.0;
    if s.straighten {
        tilt = warp::tilt(&img);
        if tilt.abs() >= 0.2 {
            img = warp::rotate(&img, -tilt);
            place.level = -tilt;
        } else {
            tilt = 0.0;
        }
    }
    let mut curved = false;
    if s.curved != Some(false)
        && let Some(bend) = curve::measure(&img)
        && (s.curved == Some(true) || bend.is_curved())
        && bend.amount > 1.0
    {
        img = curve::unbend(&img, &bend);
        place.bend = Some(bend);
        curved = true;
    }
    img = warp::turn(&img, s.quarter_turns);
    if s.flip {
        image::imageops::flip_horizontal_in_place(&mut img);
    }
    if s.remove_handwriting
        && let Some(out) = marks::remove_handwriting(&img)
    {
        img = out;
    }
    if let Some(c) = s.remove_ink {
        img = marks::remove_ink(&img, c);
    }
    if s.remove_faint {
        img = marks::remove_faint(&img);
    }
    for shape in &s.erase {
        place.erase(&mut img, shape);
    }
    let paper = match s.quarter_turns % 2 {
        0 => paper,
        _ => paper.map(Paper::turned),
    };
    Scanned {
        page: s.filter.apply(&img),
        corners,
        whole,
        paper,
        tilt,
        curved,
        place,
    }
}

#[cfg(test)]
mod tests {
    /// A picture with a see-through background looks as it does on paper.
    #[test]
    fn a_see_through_background_is_white() {
        let mut img = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 0, 0]));
        img.put_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        img.put_pixel(3, 3, image::Rgba([0, 0, 0, 128]));
        let path = std::env::temp_dir().join(format!("hc-clear-{}.png", std::process::id()));
        img.save(&path).unwrap();
        let seen = super::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(seen.get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(seen.get_pixel(2, 2).0, [10, 20, 30]);
        assert_eq!(seen.get_pixel(3, 3).0, [127, 127, 127]);
    }

    #[test]
    fn info_names_this_crate() {
        assert_eq!(super::info().name, env!("CARGO_PKG_NAME"));
    }
}
