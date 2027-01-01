use slint::{Color, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer};

pub fn software(graphics_chip: bool, backend: Option<&str>) -> bool {
    match backend {
        None => !graphics_chip,
        Some(name) => matches!(
            name.to_ascii_lowercase().as_str(),
            "software" | "sw" | "winit-software" | "winit-sw"
        ),
    }
}

/// OpenGL filters the original three-pixel bars. Software needs an exact
/// horizontal pixel grid, with the loudest peak retained in each interval.
pub fn waveform(bars: ModelRc<i32>, width: i32, scale: f32) -> Image {
    const HEIGHT: usize = 58;
    let len = bars.row_count();
    if len == 0 {
        return Image::default();
    }
    let (width, step) = if width > 0 {
        (width as usize, (3. * scale).round().max(3.) as usize)
    } else {
        (len * 3, 3)
    };
    let count = width / step;
    let gap = (step + 1) / 3;
    let offset = (width % step + gap) / 2;
    let mut image = SharedPixelBuffer::<Rgba8Pixel>::new(width as u32, HEIGHT as u32);
    let data = image.make_mut_slice();
    for i in 0..count {
        let start = i * len / count;
        let end = ((i + 1) * len / count).max(start + 1);
        let peak = (start..end)
            .filter_map(|j| bars.row_data(j))
            .max()
            .unwrap_or(0);
        let half = (peak as usize * (HEIGHT / 2 - 3) / 255).max(1);
        for y in HEIGHT / 2 - half..HEIGHT / 2 + half {
            let x = y * width + offset + i * step;
            data[x..x + step - gap].fill(Rgba8Pixel::new(255, 255, 255, 255));
        }
    }
    Image::from_rgba8(image)
}

/// Draw the grooves at device resolution. Only the image position changes
/// during a fade, so Slint can keep using the same pixels.
pub fn record(size: i32, scale: f32, accent: Color, lit: bool, dot: bool) -> Image {
    let size = size.max(1) as u32;
    let mut image = SharedPixelBuffer::<Rgba8Pixel>::new(size, size);
    let radius = size as f32 / 2.;
    let vinyl = Color::from_rgb_u8(23, 7, 15);
    let groove = Color::from_rgb_u8(255, 255, 255).mix(&vinyl, 46. / 255.);
    let label = if lit {
        accent
    } else {
        Color::from_rgb_u8(58, 34, 51)
    };
    let rim = if lit {
        accent
    } else {
        accent.mix(&vinyl, 0.45)
    };
    for (i, pixel) in image.make_mut_slice().iter_mut().enumerate() {
        let x = (i as u32 % size) as f32 + 0.5 - radius;
        let y = (i as u32 / size) as f32 + 0.5 - radius;
        let distance = (x * x + y * y).sqrt();
        let inside = |r: f32| (r - distance + 0.5).clamp(0., 1.);
        let mut color = vinyl.mix(&rim, inside(radius - scale.max(radius / 11.)));
        for ring in [0.80, 0.66] {
            let r = ring * radius;
            color = groove.mix(&color, inside(r) - inside(r - scale));
        }
        color = label.mix(&color, inside(radius * 0.52));
        if dot {
            color = vinyl.mix(&color, inside(radius * 0.13));
        }
        *pixel = Rgba8Pixel::new(
            color.red(),
            color.green(),
            color.blue(),
            (inside(radius) * 255.).round() as u8,
        );
    }
    Image::from_rgba8(image)
}

#[test]
fn renderer_overrides() {
    assert!(software(false, None));
    assert!(!software(true, None));
    assert!(software(true, Some("winit-software")));
    assert!(!software(false, Some("winit-femtovg")));
}
