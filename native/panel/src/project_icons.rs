use base64::Engine;
use fltk::{enums::ColorDepth, image::RgbImage};
use fltk_omarchy::{
    gfx::Color,
    icon::Svg,
    media::{self, Fit, Limits, Target},
    theme::Rgb,
};

pub fn decode(source: &str, color: Rgb, size: i32) -> Option<RgbImage> {
    let (header, encoded) = source.split_once(',')?;
    if encoded.len() > 350000 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let (width, height, rgba) = if header == "data:image/svg+xml;base64" {
        let svg = Svg::parse(std::str::from_utf8(&bytes).ok()?).ok()?;
        (
            size,
            size,
            svg.rasterize(
                size as usize,
                size as usize,
                Color::rgba(
                    color.r() as f32 / 255.,
                    color.g() as f32 / 255.,
                    color.b() as f32 / 255.,
                    1.,
                ),
            ),
        )
    } else if matches!(
        header,
        "data:image/x-icon;base64" | "data:image/vnd.microsoft.icon;base64"
    ) {
        super::ico::decode(&bytes, size as u32)?
    } else {
        let limits = Limits {
            max_input_bytes: 262144,
            max_pixels: 4_000_000,
            max_frames: 1,
            max_output_bytes: 1 << 20,
        };
        let decoded = media::decode(
            &bytes,
            Target::new(size as u32, size as u32, Fit::Contain),
            &limits,
            &|| false,
        )
        .ok()?;
        let bitmap = decoded.first();
        (
            bitmap.width as i32,
            bitmap.height as i32,
            bitmap.rgba().to_vec(),
        )
    };
    RgbImage::new(&rgba, width, height, ColorDepth::Rgba8).ok()
}

pub fn lucide(name: &str, color: Rgb, size: i32) -> Option<RgbImage> {
    let source = include_str!("../assets/lucide-icons.tsv")
        .lines()
        .find_map(|line| {
            let (key, svg) = line.split_once('\t')?;
            (key == name).then_some(svg)
        })?;
    let svg = Svg::cached(source).ok()?;
    let rgba = svg.rasterize(
        size as usize,
        size as usize,
        Color::rgba(
            color.r() as f32 / 255.,
            color.g() as f32 / 255.,
            color.b() as f32 / 255.,
            1.,
        ),
    );
    RgbImage::new(&rgba, size, size, ColorDepth::Rgba8).ok()
}
