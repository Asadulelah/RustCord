use egui::epaint::Mesh;
use egui::{pos2, Color32, ColorImage, Rect};

use super::*;

/// The Mac's card, or none: some of GitHub's machines have no Metal. (There
/// RustCord draws with OpenGL.)
fn painter() -> Option<Painter> {
    if card().is_none() {
        assert!(std::env::var_os("RUSTCORD_NEEDS_METAL").is_none(), "this Mac has no Metal");
        eprintln!("not tested: this Mac has no Metal");
        return None;
    }
    let device = Device::new().unwrap();
    eprintln!("{}", device.describe());
    Some(Painter::new(device).unwrap())
}

/// A surface without a window: those are for the main thread, which tests
/// don't run on.
fn surface(device: &Device, size: [u32; 2]) -> Surface {
    let mut surface = device.surface_on(WindowLayer::new(Weak::default()));
    surface.resize(size);
    surface
}

/// A quad with one colour, or a texture tinted with it.
fn quad(at: Rect, clip: Rect, texture: TextureId, color: Color32) -> ClippedPrimitive {
    let mut mesh = Mesh::with_texture(texture);
    mesh.add_rect_with_uv(at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), color);
    ClippedPrimitive { clip_rect: clip, primitive: Primitive::Mesh(mesh) }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), egui::vec2(w, h))
}

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// What is drawn is where and as egui wants it: in points, over what is there,
/// cut to its clip rectangle, with the texture's own pixels.
#[test]
fn a_frame() {
    let Some(mut painter) = painter() else { return };
    let size = [40, 20];
    let mut surface = surface(&painter.device, size);
    let picture = TextureId::User(1);
    let colors = [Color32::from_rgb(10, 200, 30), Color32::from_rgb(1, 2, 3), Color32::from_rgb(250, 128, 90), Color32::WHITE];
    let image = |size: [usize; 2], pixels: &[Color32]| ImageData::Color(std::sync::Arc::new(ColorImage { size, pixels: pixels.to_vec() }));
    painter.set_texture(picture, &ImageDelta { image: image([2, 2], &colors), options: TextureOptions::NEAREST, pos: None });
    // One of its pixels changes later.
    painter.set_texture(picture, &ImageDelta { image: image([1, 1], &[Color32::from_rgb(77, 88, 99)]), options: TextureOptions::NEAREST, pos: Some([1, 0]) });

    let everywhere = rect(0.0, 0.0, 20.0, 10.0);
    let frame = [
        // Two pixels per point: the texture's pixels are four wide here.
        quad(rect(1.0, 1.0, 4.0, 4.0), everywhere, picture, Color32::WHITE),
        // Cut in half.
        quad(rect(10.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 2.0, 4.0), picture, Color32::WHITE),
        // Half see-through, over the background.
        quad(rect(1.0, 6.0, 2.0, 2.0), everywhere, picture, Color32::from_rgba_premultiplied(0, 0, 0, 128)),
    ];
    // The same again after the window grew.
    let red = [1.0, 0.0, 0.0, 1.0];
    for size in [size, [60, 30]] {
        painter.paint(&mut surface, size, 2.0, red, &frame);
        let drawn = painter.read(&surface).unwrap();
        assert_eq!(drawn.size, size.map(|side| side as usize));
        let near = |x: usize, y: usize, wanted: Color32| {
            let got = drawn[(x, y)];
            let off = got.to_array().iter().zip(wanted.to_array()).map(|(a, b)| a.abs_diff(b)).max().unwrap();
            assert!(off <= 1, "{got:?} at {x}, {y} instead of {wanted:?}");
        };
        near(0, 0, Color32::RED);
        near(2, 2, colors[0]);
        near(5, 5, colors[0]);
        near(6, 5, Color32::from_rgb(77, 88, 99));
        near(5, 6, colors[2]);
        near(9, 9, colors[3]);
        near(10, 9, Color32::RED);
        near(23, 1, colors[0]);
        near(24, 1, Color32::RED);
        near(3, 13, Color32::from_rgb(127, 0, 0));
        assert_eq!(surface.present(), Presented::Shown);
    }
}

/// A window gets what was drawn, as many frames as it wants of each size, and
/// one nobody sees doesn't keep RustCord waiting.
#[test]
fn a_window_s_frames() {
    let Some(mut painter) = painter() else { return };
    let mut window = surface(&painter.device, [30, 20]);
    let start = std::time::Instant::now();
    assert!(painter.paint(&mut window, [30, 20], 1.0, BLACK, &[]), "the first frame comes before the window is shown");
    for i in 0..20 {
        let size = [30 + i / 5, 20];
        assert!(!painter.paint(&mut window, size, 1.0, BLACK, &[]), "nobody sees the window");
        assert!(!painter.paint_again(&mut window, size, 1.0, BLACK));
    }
    assert!(start.elapsed().as_millis() < 900, "{:?}", start.elapsed());

    // Hidden for a while, and back.
    window.rest();
    assert_eq!(window.layer.drawableSize().width, 1.0);
    window.unseen = 0;
    assert!(painter.paint(&mut window, [30, 20], 1.0, BLACK, &[]));
    assert_eq!(window.layer.drawableSize(), CGSize { width: 30.0, height: 20.0 });

    // The layer itself hands out both of its pictures, of the size asked for,
    // and has no more than them.
    let layer = CAMetalLayer::new();
    layer.setDevice(Some(&painter.device.device));
    layer.setMaximumDrawableCount(2);
    assert_eq!(layer.maximumDrawableCount(), 2);
    layer.setDrawableSize(CGSize { width: 50.0, height: 40.0 });
    let on = layer.nextDrawable().expect("something to draw on").texture();
    assert_eq!((on.width(), on.height(), on.pixelFormat()), (50, 40, WINDOW));
}

/// When there was nothing to draw on, the frames right after don't wait for it
/// as well.
#[test]
fn nothing_to_draw_on() {
    let Some(mut painter) = painter() else { return };
    let size = [8, 8];
    let mut window = surface(&painter.device, size);
    window.refused = Some(Instant::now());
    assert!(!painter.paint(&mut window, size, 1.0, BLACK, &[]));
    assert!(!painter.paint_again(&mut window, size, 1.0, BLACK));
    window.refused = Instant::now().checked_sub(2 * AFTER_REFUSAL);
    assert!(painter.paint(&mut window, size, 1.0, BLACK, &[]));
}

/// Small copies of a picture are made for places where it is small, and made
/// again when it changes.
#[test]
fn mipmaps() {
    let Some(mut painter) = painter() else { return };
    let size = [8, 8];
    let window = surface(&painter.device, size);
    let options = TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR };
    // Black and white by turns: small, that is a gray of half the light.
    let stripes = |other: Color32| {
        let pixels = (0..64 * 64).map(|i| if i % 2 == 0 { Color32::WHITE } else { other }).collect();
        ImageData::Color(std::sync::Arc::new(ColorImage { size: [64, 64], pixels }))
    };
    let everywhere = rect(0.0, 0.0, 8.0, 8.0);
    let mut window = window;
    for (other, wanted) in [(Color32::BLACK, 188), (Color32::WHITE, 255)] {
        painter.set_texture(TextureId::User(1), &ImageDelta { image: stripes(other), options, pos: None });
        painter.paint(&mut window, size, 1.0, BLACK, &[quad(everywhere, everywhere, TextureId::User(1), Color32::WHITE)]);
        let got = painter.read(&window).unwrap()[(4, 4)].r();
        assert!(got.abs_diff(wanted) <= 2, "{got} instead of {wanted}");
    }
}

/// A frame of a video, in the format it was decoded into, has the colours it
/// would have on a renderer that only takes those.
#[test]
fn a_video() {
    let Some(mut painter) = painter() else { return };
    let size = [16, 8];
    let mut window = surface(&painter.device, size);
    let everywhere = rect(0.0, 0.0, 16.0, 8.0);
    let video = |first: u8, size: [usize; 2]| {
        let [width, height] = size;
        let brightness = (0..width * height).map(|i| (i * 7) as u8 ^ first);
        // Each pair of rows has one colour, so filtering finds nothing to mix.
        let chroma = (0..height / 2).flat_map(|row| [(row * 60) as u8 ^ first, 255 - (row * 50) as u8].repeat(width / 2));
        VideoImage { size, format: VideoFormat::Nv12(VideoColors::BT601), bytes: std::sync::Arc::new(brightness.chain(chroma).collect()) }
    };
    let options = TextureOptions::NEAREST;
    let set = |painter: &mut Painter, image: ImageData| painter.set_texture(TextureId::User(1), &ImageDelta { image, options, pos: None });
    // Then the next frame, one of another size, and an ordinary picture.
    for (first, size_now) in [(0, [16, 8]), (91, [16, 8]), (91, [8, 4]), (5, [16, 8])] {
        let frame = video(first, size_now);
        set(&mut painter, frame.clone().into());
        let mesh = quad(everywhere, everywhere, TextureId::User(1), Color32::WHITE);
        painter.paint(&mut window, size, 1.0, BLACK, &[mesh]);
        let (drawn, wanted) = (painter.read(&window).unwrap(), frame.to_color_image());
        for (i, got) in drawn.pixels.iter().enumerate() {
            let (x, y) = (i % 16 * size_now[0] / 16, i / 16 * size_now[1] / 8);
            let want = wanted[(x, y)];
            let off = got.to_array().iter().zip(want.to_array()).map(|(a, b)| a.abs_diff(b)).max().unwrap();
            assert!(off <= 1, "{got:?} at {x}, {y} instead of {want:?}");
        }
        set(&mut painter, ImageData::Color(std::sync::Arc::new(ColorImage::new([2, 2], Color32::GOLD))));
        assert_eq!(painter.read(&window).unwrap()[(3, 3)], Color32::GOLD);
    }
}

/// A frame drawn again shows what its textures hold by then, on the same
/// window only.
#[test]
fn a_frame_again() {
    let Some(mut painter) = painter() else { return };
    let size = [8, 8];
    let (mut window, mut other) = (surface(&painter.device, size), surface(&painter.device, size));
    let picture = |painter: &mut Painter, color| {
        let image = ImageData::Color(std::sync::Arc::new(ColorImage::new([2, 2], color)));
        painter.set_texture(TextureId::User(1), &ImageDelta { image, options: TextureOptions::NEAREST, pos: None });
    };
    assert!(!painter.paint_again(&mut window, size, 1.0, BLACK), "nothing was drawn yet");
    assert!(painter.read(&window).is_err());
    picture(&mut painter, Color32::RED);
    painter.paint(&mut window, size, 1.0, BLACK, &[quad(rect(2.0, 2.0, 4.0, 4.0), rect(0.0, 0.0, 5.0, 8.0), TextureId::User(1), Color32::WHITE)]);
    let seen = |painter: &mut Painter, window: &Surface| {
        let drawn = painter.read(window).unwrap();
        [drawn[(1, 3)], drawn[(3, 3)], drawn[(5, 3)]]
    };
    assert_eq!(seen(&mut painter, &window), [Color32::BLACK, Color32::RED, Color32::BLACK]);
    picture(&mut painter, Color32::GREEN);
    // (As if somebody saw it.)
    window.unseen = 0;
    assert!(painter.paint_again(&mut window, size, 1.0, BLACK));
    assert_eq!(seen(&mut painter, &window), [Color32::BLACK, Color32::GREEN, Color32::BLACK]);

    assert!(!painter.paint_again(&mut other, size, 1.0, BLACK));
    assert!(!painter.paint_again(&mut window, size, 2.0, BLACK));
    painter.paint(&mut other, size, 1.0, BLACK, &[]);
    window.unseen = 0;
    assert!(!painter.paint_again(&mut window, size, 1.0, BLACK), "the other window's frame came after");
}

/// Frames the card is still busy with keep their corners and textures.
#[test]
fn frames_that_overlap() {
    let Some(mut painter) = painter() else { return };
    let size = [4, 4];
    let everywhere = rect(0.0, 0.0, 4.0, 4.0);
    let color = |i: u8| Color32::from_rgb(20 * i, 255 - 20 * i, 7);
    // (None is looked at before the last is on its way.)
    let frames: Vec<_> = (0..12)
        .map(|i| {
            let image = ImageData::Color(Arc::new(ColorImage::new([1, 1], color(i))));
            let picture = TextureId::User(i.into());
            painter.set_texture(picture, &ImageDelta { image, options: TextureOptions::NEAREST, pos: None });
            painter.take(size, 1.0, &[quad(everywhere, everywhere, picture, Color32::WHITE)]).unwrap();
            let (frame, commands) = painter.draw_to_read(Drawn { window: 0, size, pixels_per_point: 1.0 }).unwrap();
            painter.at_work.push((painter.last, commands));
            painter.free_texture(picture);
            frame
        })
        .collect();
    painter.wait();
    for (i, frame) in (0..).zip(&frames) {
        assert_eq!(pixels(frame)[(1, 1)], color(i));
    }
    assert!(painter.meshes.len() <= 3, "{} frames' corners are kept", painter.meshes.len());
    painter.rest();
    assert!(painter.meshes.is_empty() && painter.at_work.is_empty());
    assert!(!painter.device.lost.load(Relaxed));
}

/// A rounded rectangle worked out by the pixel shader.
#[test]
fn a_rounded_rectangle() {
    let Some(mut painter) = painter() else { return };
    let mut surface = surface(&painter.device, [40, 40]);
    let white = ImageData::Color(std::sync::Arc::new(ColorImage::new([1, 1], Color32::WHITE)));
    painter.set_texture(TextureId::User(1), &ImageDelta { image: white, options: TextureOptions::LINEAR, pos: None });
    // 20 by 20 with corners of 10 (a circle), on a quad a pixel wider all round.
    let at = rect(9.0, 9.0, 22.0, 22.0);
    let mut circle = quad(at, rect(0.0, 0.0, 40.0, 40.0), TextureId::User(1), Color32::WHITE);
    let Primitive::Mesh(mesh) = &mut circle.primitive else { unreachable!() };
    for vertex in &mut mesh.vertices {
        let (right, down) = ((vertex.pos.x > at.center().x) as u16, (vertex.pos.y > at.center().y) as u16);
        vertex.shape = GpuShape { extent: at.size() / 2.0, radius: 160, code: GpuShape::KIND_FILL | right << 2 | down << 3 };
    }
    painter.paint(&mut surface, [40, 40], 1.0, BLACK, &[circle]);
    let drawn = painter.read(&surface).unwrap();
    let covered: f32 = drawn.pixels.iter().map(|p| p.r() as f32 / 255.0).sum();
    let circle = std::f32::consts::PI * 100.0;
    assert!((covered - circle).abs() < 1.5, "{covered} pixels are covered, not {circle}");
    assert_eq!((drawn[(20, 20)], drawn[(11, 11)], drawn[(11, 20)], drawn[(9, 20)]), (Color32::WHITE, Color32::BLACK, Color32::WHITE, Color32::BLACK));
}

/// A glyph from the font texture looks the same on every row, also the
/// topmost ones of the texture (whose neighbours aren't glyphs) and on odd
/// rows (cards work on two at a time).
#[test]
fn a_glyph() {
    let Some(mut painter) = painter() else { return };
    let mut surface = surface(&painter.device, [20, 20]);
    // Two pixels wide, three texels each, with a stem of four texels.
    let start = TextureAtlas::GLYPH_START_Y;
    let mut font = egui::FontImage::new([32, start + 8]);
    for (y, x) in (start..start + 4).flat_map(|y| (4..8).map(move |x| (y, x))) {
        font.set((x, y), 1.0);
    }
    let [w, h] = font.size.map(|side| side as f32);
    painter.set_texture(TextureId::default(), &ImageDelta { image: ImageData::Font(font), options: TextureOptions::LINEAR, pos: None });
    let glyph = |x: f32, y: f32| {
        let mut mesh = Mesh::with_texture(TextureId::default());
        mesh.add_rect_with_uv(rect(x, y, 4.0, 4.0), Rect::from_min_max(pos2(0.0, start as f32 / h), pos2(12.0 / w, (start + 4) as f32 / h)), Color32::WHITE);
        ClippedPrimitive { clip_rect: rect(0.0, 0.0, 20.0, 20.0), primitive: Primitive::Mesh(mesh) }
    };
    painter.paint(&mut surface, [20, 20], 1.0, BLACK, &[glyph(2.0, 2.0), glyph(11.0, 11.0)]);
    let drawn = painter.read(&surface).unwrap();
    for at in [2, 11] {
        for y in at..at + 4 {
            // (Two thirds of the pixels in the middle: 255 * (2 / 3) ^ 0.4,
            // give or take the dithering.)
            let row = [0, 1, 2, 3].map(|x| drawn[(at + x, y)].g());
            assert!(row[0] == 0 && row[3] == 0 && row[1].abs_diff(217) <= 1 && row[2].abs_diff(217) <= 1, "row {y}: {row:?}");
        }
    }
}

#[test]
fn clip_rectangles_stay_in_the_window() {
    let to = |clip| {
        let r = scissor([100, 50], 1.5, clip);
        (r.x, r.y, r.width, r.height)
    };
    assert_eq!(to(rect(10.0, 10.0, 10.0, 10.0)), (15, 15, 15, 15));
    assert_eq!(to(Rect::EVERYTHING), (0, 0, 100, 50));
    assert_eq!(to(rect(-20.0, -20.0, 5.0, 500.0)), (0, 0, 0, 50));
    // Upside down, as egui's "nothing" is.
    assert_eq!(to(Rect::NOTHING), (100, 50, 0, 0));
}
