use std::path::{Path, PathBuf};

use image::{Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};

/// The side of the drawing the system scales the icon down from.
const SIDE: u32 = 1024;

/// Draws `assets/app-icon.svg`, which places the app's mark on the system's icon tile, into
/// the PNG file named by the first argument.
fn main() {
    let output = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("the PNG file to write is the first argument"),
    );
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let drawing = std::fs::read(assets.join("app-icon.svg")).expect("the icon's drawing is read");
    let options = usvg::Options {
        resources_dir: Some(assets),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(&drawing, &options).expect("the icon's drawing is valid");
    assert_eq!(
        tree.size().to_int_size(),
        tiny_skia::IntSize::from_wh(SIDE, SIDE).expect("the side is not zero"),
        "the drawing is as large as the icon"
    );
    let mut pixmap = tiny_skia::Pixmap::new(SIDE, SIDE).expect("the side is not zero");
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    RgbaImage::from_fn(SIDE, SIDE, |x, y| {
        let pixel = pixmap
            .pixel(x, y)
            .expect("the pixel is inside the icon")
            .demultiply();
        Rgba([pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()])
    })
    .save(&output)
    .expect("the icon can be written");
}
