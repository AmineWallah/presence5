//! The presence5 logo, built into the program.

pub const LOGO_PNG: &[u8] = include_bytes!("../../../assets/presence5-512.png");

/// The logo as RGBA pixels, `size` × `size`.
pub fn rgba(size: u32) -> (Vec<u8>, u32, u32) {
    let img = image::load_from_memory(LOGO_PNG).expect("the built-in logo is a PNG");
    let img = img.resize_exact(size, size, image::imageops::FilterType::Lanczos3).to_rgba8();
    let (w, h) = img.dimensions();
    (img.into_raw(), w, h)
}
