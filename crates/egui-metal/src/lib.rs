//! Draws egui's windows with Metal, macOS's own graphics interface.
//!
//! The picture is the one `egui_glow` (crates/vendor/egui_glow) draws with
//! OpenGL: the same shaders, blending and rounding. What differs is the
//! memory behind it, which on a Mac is the app's own: Apple's OpenGL keeps
//! every texture twice, and three pictures of the window where two will do.
//!
//! One [`Painter`] holds the textures and draws every window, each through a
//! [`Surface`] of its own. Nothing here is for any thread but the main one.
#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::epaint::{GpuShape, ImageDelta, Primitive, TextureAtlas, Vertex, VideoColors, VideoFormat, VideoImage};
use egui::{ClippedPrimitive, ImageData, TextureFilter, TextureId, TextureOptions, TextureWrapMode};
use egui_glow::painter::{TextGray, CPU_SHAPES, PAINTED, TEXT_LCD};
use objc2::rc::{autoreleasepool, Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread as _, DefinedClass as _};
use objc2_app_kit::{NSView, NSViewLayerContentsRedrawPolicy, NSWindowOcclusionState};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace};
use objc2_foundation::{ns_string, NSError, NSString};
use objc2_metal::*;
use objc2_quartz_core::{CAAutoresizingMask, CAMetalDrawable, CAMetalLayer};

#[cfg(test)]
mod tests;

/// Why something couldn't be made.
#[derive(Debug)]
pub struct Error(String);

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Metal: {}", self.0)
    }
}

impl std::error::Error for Error {}

impl From<Retained<NSError>> for Error {
    fn from(why: Retained<NSError>) -> Self {
        Self(why.localizedDescription().to_string())
    }
}

/// What the system made, or the error that it didn't.
fn made<T>(what: &str, it: Option<T>) -> Result<T> {
    it.ok_or_else(|| Error(format!("no {what}")))
}

/// A [`Device`] that is being made on a thread of its own: the shaders take
/// the system a while, in which there is a window to make.
pub struct Coming(std::thread::JoinHandle<Result<Device>>);

impl Coming {
    /// Starts making one.
    ///
    /// # Errors
    /// When there can be no more threads.
    pub fn start() -> std::io::Result<Self> {
        std::thread::Builder::new().name("graphics-start".into()).spawn(Device::new).map(Self)
    }

    /// Waits for it, and gives the errors [`Device::new`] gives.
    pub fn get(self) -> Result<Device> {
        self.0.join().unwrap_or_else(|_| Device::new())
    }
}

/// The graphics card, what gives it work, and the shaders.
#[derive(Clone)]
pub struct Device {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    /// Where textures are that RustCord writes and the card reads.
    shared: MTLStorageMode,
    /// See [`Presented::CardLost`].
    lost: Arc<AtomicBool>,
}

impl Device {
    /// The Mac's card. An error where there is none that knows Metal (in some
    /// virtual machines).
    pub fn new() -> Result<Self> {
        autoreleasepool(|_| {
            let device = made("graphics card", card())?;
            let queue = made("command queue", device.newCommandQueue())?;
            let library = device.newLibraryWithSource_options_error(&NSString::from_str(include_str!("shader.metal")), None)?;

            let corners = MTLVertexDescriptor::new();
            let shape = offset_of!(Vertex, shape);
            let elements = [
                (MTLVertexFormat::Float2, offset_of!(Vertex, pos)),
                (MTLVertexFormat::Float2, offset_of!(Vertex, uv)),
                (MTLVertexFormat::UChar4Normalized, offset_of!(Vertex, color)),
                (MTLVertexFormat::Float2, shape + offset_of!(GpuShape, extent)),
                (MTLVertexFormat::UShort2, shape + offset_of!(GpuShape, radius)),
            ];
            let desc = MTLRenderPipelineDescriptor::new();
            // SAFETY: there are 31 attributes and layouts and 8 targets, and
            // what is read is within each `Vertex`.
            let target = unsafe {
                for (i, (format, offset)) in elements.into_iter().enumerate() {
                    let element = corners.attributes().objectAtIndexedSubscript(i);
                    element.setFormat(format);
                    element.setOffset(offset);
                    element.setBufferIndex(0);
                }
                corners.layouts().objectAtIndexedSubscript(0).setStride(size_of::<Vertex>());
                desc.colorAttachments().objectAtIndexedSubscript(0)
            };
            desc.setVertexDescriptor(Some(&corners));
            desc.setVertexFunction(Some(&*made("corner_shader", library.newFunctionWithName(ns_string!("corner_shader")))?));
            desc.setFragmentFunction(Some(&*made("pixel_shader", library.newFunctionWithName(ns_string!("pixel_shader")))?));
            target.setPixelFormat(WINDOW);
            target.setBlendingEnabled(true);
            // egui's colours are premultiplied. Each colour channel of the
            // background goes by the shader's second output (its alpha, for
            // everything but LCD text).
            target.setSourceRGBBlendFactor(MTLBlendFactor::One);
            target.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSource1Color);
            target.setSourceAlphaBlendFactor(MTLBlendFactor::OneMinusDestinationAlpha);
            target.setDestinationAlphaBlendFactor(MTLBlendFactor::One);
            let pipeline = device.newRenderPipelineStateWithDescriptor_error(&desc)?;

            // Apple's chips share all memory. Elsewhere the system keeps the
            // card's copy up to date.
            let shared = if device.supportsFamily(MTLGPUFamily::Apple1) { MTLStorageMode::Shared } else { MTLStorageMode::Managed };
            Ok(Self { device, queue, pipeline, shared, lost: Arc::default() })
        })
    }

    /// The card's name, for the log.
    pub fn describe(&self) -> String {
        format!("{}, Metal", self.device.name())
    }

    /// The largest width and height a texture can have.
    pub fn max_texture_side(&self) -> usize {
        // (Every Mac's card; Apple's own chips from the second generation on.)
        16384
    }

    /// What a window of this size (in pixels) is drawn on. `view` is its
    /// NSView, which gets one more layer for that.
    ///
    /// # Errors
    /// When there is no such view.
    ///
    /// # Safety
    /// `view` is null or an NSView, and this is the main thread.
    pub unsafe fn surface(&self, view: *mut c_void, size: [u32; 2]) -> Result<Surface> {
        // SAFETY: that is what the caller promises.
        let view = made("window", unsafe { Retained::retain(view.cast::<NSView>()) })?;
        view.setWantsLayer(true);
        let own = made("layer", view.layer())?;
        // The system has nothing to draw into the view's own layer, and needs
        // no memory for that.
        view.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::Never);
        let mut surface = self.surface_on(WindowLayer::new(Weak::from_retained(&view)));
        // It is as large as the view's, and under the layers of what else is
        // in the view: the web pages.
        surface.layer.setFrame(own.bounds());
        surface.layer.setAutoresizingMask(CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable);
        surface.layer.setZPosition(-1.0);
        own.insertSublayer_atIndex(&surface.layer, 0);
        surface.view = Some(view);
        surface.resize(size);
        Ok(surface)
    }

    fn surface_on(&self, layer: Retained<WindowLayer>) -> Surface {
        layer.setDevice(Some(&self.device));
        layer.setPixelFormat(WINDOW);
        // One is on the screen while the next is drawn. (A third would only
        // add delay, and as much memory again.)
        layer.setMaximumDrawableCount(2);
        // Discord's colours are meant for an sRGB screen; without this, one
        // with more colours would make them stronger than in a browser.
        // SAFETY: the name is one of the system's own.
        let colors = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        layer.setColorspace(colors.as_deref());
        layer.setNeedsDisplayOnBoundsChange(true);
        Surface { device: self.clone(), view: None, layer, next: None, begun: false, unseen: 0, refused: None }
    }
}

/// The card to draw with. Of two, the one inside the processor: the other
/// would be woken up for RustCord alone, and empty the battery. One outside of
/// the Mac only if there is no other: it can be unplugged.
fn card() -> Option<Retained<ProtocolObject<dyn MTLDevice>>> {
    let cards = MTLCopyAllDevices();
    let inside = || cards.iter().filter(|card| !card.isRemovable() && !card.isHeadless());
    let usual = || MTLCreateSystemDefaultDevice();
    inside().find(|card| card.isLowPower()).or_else(|| usual().filter(|card| !card.isRemovable())).or_else(|| inside().next()).or_else(usual)
}

define_class!(
    /// What the system shows in a window.
    // SAFETY: CAMetalLayer has no rules for subclasses, and this one has no Drop.
    #[unsafe(super(CAMetalLayer))]
    #[name = "RustCordWindowLayer"]
    #[ivars = Weak<NSView>]
    struct WindowLayer;

    impl WindowLayer {
        /// The window has another size. Its frame is drawn right now, and
        /// shown together with the change: a frame later, the old one would be
        /// seen stretched for as long.
        #[unsafe(method(display))]
        fn display(&self) {
            if let Some(view) = self.ivars().load() {
                self.setPresentsWithTransaction(true);
                // (winit's view has the app draw its window there.)
                view.drawRect(view.bounds());
                self.setPresentsWithTransaction(false);
            }
        }

        /// Nothing about it fades or glides.
        #[unsafe(method_id(actionForKey:))]
        fn action(&self, _: &NSString) -> Option<Retained<AnyObject>> {
            None
        }
    }
);

impl WindowLayer {
    fn new(view: Weak<NSView>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(view);
        // SAFETY: CAMetalLayer's `init` takes nothing and gives the layer.
        unsafe { msg_send![super(this), init] }
    }
}

/// One window's picture.
pub struct Surface {
    device: Device,
    /// (Tests have none.)
    view: Option<Retained<NSView>>,
    layer: Retained<WindowLayer>,
    /// What the next frame is drawn on, once [`Self::begin`] has asked for it.
    next: Option<Retained<ProtocolObject<dyn CAMetalDrawable>>>,
    begun: bool,
    /// How many frames were shown that nobody could see.
    unseen: u32,
    /// When there was nothing to draw a frame on, after a second's wait.
    refused: Option<Instant>,
}

/// How long nothing is asked for after that: the wait holds up all windows.
const AFTER_REFUSAL: Duration = Duration::from_millis(1500);

/// What became of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presented {
    Shown,
    /// The graphics card is gone (one outside of the Mac can be), or doesn't
    /// draw any more: nothing will be shown before the program starts anew.
    CardLost,
}

impl Surface {
    /// Follows the window to a new size in pixels.
    fn resize(&mut self, size: [u32; 2]) {
        let [width, height] = size.map(|side| f64::from(side.max(1)));
        let size = CGSize { width, height };
        if self.layer.drawableSize() != size {
            (self.next, self.begun) = (None, false);
            self.layer.setDrawableSize(size);
        }
        let Some(view) = &self.view else { return };
        let bounds = view.bounds();
        if self.layer.frame() != bounds {
            self.layer.setFrame(bounds);
        }
        if let Some(window) = view.window() {
            let (scale, opaque) = (window.backingScaleFactor(), window.isOpaque());
            if self.layer.contentsScale() != scale {
                self.layer.setContentsScale(scale);
            }
            if self.layer.isOpaque() != opaque {
                self.layer.setOpaque(opaque);
            }
        }
    }

    /// Whether any of the window can be seen: it isn't behind others, on
    /// another desktop, minimized or hidden.
    pub fn seen(&self) -> bool {
        let window = self.view.as_ref().and_then(|view| view.window());
        window.is_some_and(|window| window.occlusionState().contains(NSWindowOcclusionState::Visible))
    }

    /// Asks for something to draw the next frame on, of this size in pixels.
    /// That can wait for the screen to be done with the frame before the last
    /// one: [`Painter::paint`] does it too, but there it looks like work.
    pub fn begin(&mut self, size: [u32; 2]) {
        autoreleasepool(|_| {
            self.resize(size);
            self.begun = true;
            if self.seen() {
                self.unseen = 0;
            } else if self.unseen > 0 {
                // The screen takes nothing from a window nobody sees: the wait
                // would last a second. (The first frame comes before the
                // window is shown.)
                return;
            }
            if self.next.is_none() && self.refused.is_none_or(|at| at.elapsed() > AFTER_REFUSAL) {
                self.next = self.layer.nextDrawable();
                self.refused = self.next.is_none().then(Instant::now);
            }
        });
    }

    /// Nobody sees the window: the memory its next frames would be drawn in
    /// goes. (What it showed last stays, for the moment it is seen again.)
    pub fn rest(&mut self) {
        (self.next, self.begun) = (None, false);
        let least = CGSize { width: 1.0, height: 1.0 };
        if self.layer.drawableSize() != least {
            autoreleasepool(|_| self.layer.setDrawableSize(least));
        }
    }

    /// A number no other surface has.
    fn id(&self) -> usize {
        Retained::as_ptr(&self.layer) as usize
    }

    /// Has the card draw a frame, and shows it when that is done and the
    /// screen is ready for it.
    fn show(&mut self, on: &ProtocolObject<dyn CAMetalDrawable>, commands: &Commands) {
        if self.layer.presentsWithTransaction() {
            commands.commit();
            commands.waitUntilScheduled();
            on.present();
        } else {
            commands.presentDrawable(ProtocolObject::from_ref(on));
            commands.commit();
        }
        if !self.seen() {
            self.unseen += 1;
        }
    }

    /// What became of the last frame. (It was on its way to the screen when
    /// [`Painter::paint`] was done.)
    pub fn present(&self) -> Presented {
        if self.device.lost.load(Relaxed) {
            Presented::CardLost
        } else {
            Presented::Shown
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
    }
}

/// What the card has to do for one frame.
type Commands = Retained<ProtocolObject<dyn MTLCommandBuffer>>;

struct Texture {
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    filtering: Retained<ProtocolObject<dyn MTLSamplerState>>,
    size: [usize; 2],
    format: MTLPixelFormat,
    mipmaps: bool,
    video: Option<Video>,
}

/// The rest of a texture that is a frame of a video: `Texture::texture` is
/// just its brightness.
struct Video {
    /// The blueness and redness of each two by two pixels.
    chroma: Retained<ProtocolObject<dyn MTLTexture>>,
    colors: VideoColors,
}

/// How a window's picture is stored, egui's pictures, its font texture, which
/// holds nothing but opacities, and the two parts of a video's frame.
const WINDOW: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;
const PICTURE: MTLPixelFormat = MTLPixelFormat::RGBA8Unorm_sRGB;
const ONE_BYTE: MTLPixelFormat = MTLPixelFormat::R8Unorm;
const CHROMA: MTLPixelFormat = MTLPixelFormat::RG8Unorm;

/// The bytes one texel takes.
fn texel(format: MTLPixelFormat) -> usize {
    match format {
        ONE_BYTE => 1,
        CHROMA => 2,
        _ => 4,
    }
}

/// One mesh of a frame.
struct Draw {
    texture: TextureId,
    clip: MTLScissorRect,
    /// How to draw glyphs, if its texture is the font's: shader.metal's
    /// `Mesh::font`.
    glyphs: f32,
    indices: usize,
    first_index: usize,
    first_vertex: isize,
}

/// What [`Painter::draws`] was drawn on.
#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    window: usize,
    size: [u32; 2],
    pixels_per_point: f32,
}

/// A buffer written anew for every frame.
#[derive(Default)]
struct Written {
    buffer: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    room: usize,
}

impl Written {
    /// The room it starts with. Most frames fit.
    const START: usize = 1 << 17;

    /// Has `fill` write `len` bytes. The memory is slow to read: it is only
    /// for writing, from its start to its end. (The card must be done with
    /// what was in it.)
    fn write(&mut self, device: &Device, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<()> {
        // A frame far bigger than the usual doesn't keep its memory.
        if len > self.room || self.room > (8 * len).max(Self::START) {
            let room = len.next_power_of_two().max(Self::START);
            *self = Self::default();
            let options = MTLResourceOptions::StorageModeShared | MTLResourceOptions::CPUCacheModeWriteCombined;
            self.buffer = Some(made("memory for a frame", device.device.newBufferWithLength_options(room, options))?);
            self.room = room;
        }
        if let Some(buffer) = &self.buffer {
            // SAFETY: the buffer has at least `room` bytes, and nobody else
            // uses it now; any bytes will do for a slice of u8.
            fill(unsafe { std::slice::from_raw_parts_mut(buffer.contents().cast().as_ptr(), len) });
        }
        Ok(())
    }
}

/// The corners of a frame, and its triangles.
#[derive(Default)]
struct Meshes {
    vertices: Written,
    indices: Written,
}

/// shader.metal's `Frame`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Frame {
    screen_size: [f32; 2],
    pixels_per_point: f32,
    height: f32,
    glyph_rows: f32,
    unused: f32,
}

/// shader.metal's `Mesh`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct MeshKind {
    font: f32,
    black: f32,
    light: f32,
    level: f32,
    from_chroma: [f32; 4],
}

impl MeshKind {
    fn of(texture: &Texture, glyphs: f32) -> Self {
        let plain: Self = bytemuck::Zeroable::zeroed();
        match &texture.video {
            Some(Video { colors: VideoColors { black, light, red, green: [blueness, redness], blue }, .. }) => {
                Self { font: -1.0, black: *black, light: *light, level: 0.0, from_chroma: [*red, *blueness, *redness, *blue] }
            }
            None if texture.format == ONE_BYTE => Self { font: glyphs, ..plain },
            // Half a level towards the larger mipmap, as in egui_glow: exactly
            // between two, a picture looks soft next to a browser's.
            None if texture.mipmaps => Self { level: -0.5, ..plain },
            None => plain,
        }
    }
}

/// Holds the textures and draws every window.
pub struct Painter {
    device: Device,
    /// The frames the card may still be drawing, each with its place in
    /// `meshes`.
    at_work: Vec<(usize, Commands)>,
    /// The corners and triangles of the last frames: those of `last`, and
    /// those the card may still need.
    meshes: Vec<Meshes>,
    last: usize,
    draws: Vec<Draw>,
    drawn: Option<Drawn>,
    background: [f32; 4],
    filterings: HashMap<TextureOptions, Retained<ProtocolObject<dyn MTLSamplerState>>>,
    textures: HashMap<TextureId, Texture>,
    /// Which of them have mipmaps of what they held before.
    old_mipmaps: Vec<TextureId>,
    font_height: usize,
    /// How many frames in a row the card couldn't draw.
    failed: u32,
}

impl Painter {
    /// # Errors
    /// None. (Direct3D's painter has some.)
    pub fn new(device: Device) -> Result<Self> {
        // The tessellator hands rounded rectangles and shadows to the shader.
        egui::epaint::tessellator::GPU_SHAPES.store(!CPU_SHAPES.load(Relaxed), Relaxed);
        Ok(Self {
            device,
            at_work: Vec::new(),
            meshes: Vec::new(),
            last: 0,
            draws: Vec::new(),
            drawn: None,
            background: [0.0; 4],
            filterings: HashMap::new(),
            textures: HashMap::new(),
            old_mipmaps: Vec::new(),
            font_height: 1,
            failed: 0,
        })
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    /// Draws a window's whole picture, and has it shown. False if that
    /// couldn't be done.
    pub fn paint(&mut self, surface: &mut Surface, size: [u32; 2], pixels_per_point: f32, background: [f32; 4], primitives: &[ClippedPrimitive]) -> bool {
        self.drawn = None;
        if let Err(why) = self.take(size, pixels_per_point, primitives) {
            log::warn!("couldn't draw a frame: {why}");
            return false;
        }
        let drawn = Drawn { window: surface.id(), size, pixels_per_point };
        // (It can be drawn again even if it can't be shown now.)
        self.drawn = Some(drawn);
        self.background = background;
        self.show(surface, drawn)
    }

    /// Draws what [`Self::paint`] drew last once more, with what its textures
    /// hold now. False if that was another window, or at another size, or it
    /// couldn't be done.
    pub fn paint_again(&mut self, surface: &mut Surface, size: [u32; 2], pixels_per_point: f32, background: [f32; 4]) -> bool {
        let drawn = Drawn { window: surface.id(), size, pixels_per_point };
        if self.drawn != Some(drawn) {
            return false;
        }
        PAINTED.again.fetch_add(1, Relaxed);
        self.background = background;
        self.show(surface, drawn)
    }

    fn show(&mut self, surface: &mut Surface, drawn: Drawn) -> bool {
        self.tidy();
        surface.resize(drawn.size);
        if !surface.begun {
            surface.begin(drawn.size);
        }
        surface.begun = false;
        let Some(on) = surface.next.take() else { return false };
        autoreleasepool(|_| match self.draw(&on.texture(), drawn) {
            Ok(commands) => {
                surface.show(&on, &commands);
                self.at_work.push((self.last, commands));
                self.old_mipmaps.clear();
                true
            }
            Err(why) => {
                log::warn!("couldn't draw a frame: {why}");
                false
            }
        })
    }

    /// Forgets the frames the card is done with.
    fn tidy(&mut self) {
        self.at_work.retain(|(_, commands)| match commands.status() {
            MTLCommandBufferStatus::Completed => {
                self.failed = 0;
                false
            }
            MTLCommandBufferStatus::Error => {
                self.failed += 1;
                // (The smaller copies it was to make are missing.)
                self.old_mipmaps = self.textures.iter().filter(|(_, texture)| texture.mipmaps).map(|(id, _)| *id).collect();
                let why = commands.error();
                log::error!("the graphics card couldn't draw a frame: {}", why.as_ref().map(|why| why.localizedDescription().to_string()).unwrap_or_default());
                // (Access is revoked from who makes the card hang.)
                let gone = [MTLCommandBufferError::DeviceRemoved, MTLCommandBufferError::AccessRevoked];
                if self.failed >= 3 || why.is_some_and(|why| gone.iter().any(|gone| why.code() == gone.0 as isize)) {
                    self.device.lost.store(true, Relaxed);
                }
                false
            }
            _ => true,
        });
    }

    /// Waits until the card is done with every frame, before a texture it may
    /// be reading changes. (It nearly always is: a frame takes it a few ms.)
    fn wait(&mut self) {
        self.tidy();
        for (_, commands) in &self.at_work {
            commands.waitUntilCompleted();
        }
        self.tidy();
    }

    /// Somewhere to write a frame's meshes that the card doesn't need any more.
    fn room(&mut self) -> usize {
        self.tidy();
        let free = |i: &usize| self.at_work.iter().all(|(used, _)| used != i);
        if let Some(there) = (0..self.meshes.len()).find(free) {
            return there;
        }
        if self.meshes.len() >= 3 {
            self.wait();
            return 0;
        }
        self.meshes.push(Meshes::default());
        self.meshes.len() - 1
    }

    /// Writes a frame's meshes where the card reads them, and notes how to
    /// draw them.
    fn take(&mut self, size: [u32; 2], pixels_per_point: f32, primitives: &[ClippedPrimitive]) -> Result<()> {
        let meshes = || primitives.iter().filter_map(|p| if let Primitive::Mesh(mesh) = &p.primitive { Some(mesh) } else { None });
        let (vertices, indices) = meshes().fold((0, 0), |(v, i), mesh| (v + mesh.vertices.len(), i + mesh.indices.len()));
        PAINTED.frames.fetch_add(1, Relaxed);
        PAINTED.draws.fetch_add(primitives.len() as u64, Relaxed);
        PAINTED.vertices.fetch_add(vertices as u64, Relaxed);
        self.draws.clear();
        if indices == 0 {
            return Ok(());
        }

        self.last = self.room();
        let to = &mut self.meshes[self.last];
        to.vertices.write(&self.device, vertices * size_of::<Vertex>(), |mut to| {
            for mesh in meshes() {
                let from: &[u8] = bytemuck::cast_slice(&mesh.vertices);
                let (here, rest) = std::mem::take(&mut to).split_at_mut(from.len());
                here.copy_from_slice(from);
                to = rest;
            }
        })?;
        to.indices.write(&self.device, indices * size_of::<u32>(), |mut to| {
            for mesh in meshes() {
                let from: &[u8] = bytemuck::cast_slice(&mesh.indices);
                let (here, rest) = std::mem::take(&mut to).split_at_mut(from.len());
                here.copy_from_slice(from);
                to = rest;
            }
        })?;

        let lcd = f32::from(TEXT_LCD.load(Relaxed).min(2));
        let mut gray = false;
        let (mut next_vertex, mut next_index) = (0, 0);
        for ClippedPrimitive { clip_rect, primitive } in primitives {
            let mesh = match primitive {
                Primitive::Mesh(mesh) => mesh,
                Primitive::Callback(callback) => {
                    match callback.callback.downcast_ref::<TextGray>() {
                        Some(TextGray(on)) => gray = *on,
                        None => log::warn!("a paint callback Metal doesn't know"),
                    }
                    continue;
                }
            };
            let (first_vertex, first_index) = (next_vertex, next_index);
            next_vertex += mesh.vertices.len();
            next_index += mesh.indices.len();
            let clip = scissor(size, pixels_per_point, *clip_rect);
            if mesh.indices.is_empty() || clip.width == 0 || clip.height == 0 {
                continue;
            }
            self.draws.push(Draw {
                texture: mesh.texture_id,
                clip,
                glyphs: 1.0 + if gray { 0.0 } else { lcd },
                indices: mesh.indices.len(),
                first_index,
                first_vertex: first_vertex as isize,
            });
        }
        Ok(())
    }

    /// Writes down what the card has to do to draw [`Self::draws`].
    fn draw(&self, on: &ProtocolObject<dyn MTLTexture>, drawn: Drawn) -> Result<Commands> {
        let commands = made("command buffer", self.device.queue.commandBuffer())?;
        self.make_mipmaps(&commands)?;
        let pass = MTLRenderPassDescriptor::new();
        // SAFETY: there are eight.
        let target = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        let [red, green, blue, alpha] = self.background.map(f64::from);
        target.setTexture(Some(on));
        target.setLoadAction(MTLLoadAction::Clear);
        target.setClearColor(MTLClearColor { red, green, blue, alpha });
        target.setStoreAction(MTLStoreAction::Store);
        let encoder = made("encoder", commands.renderCommandEncoderWithDescriptor(&pass))?;
        if !self.draws.is_empty() {
            self.draw_meshes(&encoder, drawn);
        }
        encoder.endEncoding();
        Ok(commands)
    }

    fn draw_meshes(&self, encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>, drawn: Drawn) {
        let Meshes { vertices, indices: Written { buffer: Some(indices), .. } } = &self.meshes[self.last] else { return };
        let [width, height] = drawn.size.map(|side| side as f32);
        let frame = Frame {
            screen_size: [width / drawn.pixels_per_point, height / drawn.pixels_per_point],
            pixels_per_point: drawn.pixels_per_point,
            height,
            glyph_rows: TextureAtlas::GLYPH_START_Y as f32 / self.font_height as f32,
            unused: 0.0,
        };
        let frame = NonNull::from(&frame).cast();
        encoder.setRenderPipelineState(&self.device.pipeline);
        // SAFETY: the shaders have these at these places, and `frame` is
        // copied.
        unsafe {
            encoder.setVertexBuffer_offset_atIndex(vertices.buffer.as_deref(), 0, 0);
            encoder.setVertexBytes_length_atIndex(frame, size_of::<Frame>(), 1);
            encoder.setFragmentBytes_length_atIndex(frame, size_of::<Frame>(), 0);
        }

        // What the last draw left set, so it isn't set again.
        let (mut clip_now, mut texture_now, mut kind_now) = (None, None, None);
        let mut filtering_now: Option<&Retained<ProtocolObject<dyn MTLSamplerState>>> = None;
        for draw in &self.draws {
            let Some(texture) = self.textures.get(&draw.texture) else {
                log::warn!("no texture {:?}", draw.texture);
                continue;
            };
            let kind = MeshKind::of(texture, draw.glyphs);
            if clip_now != Some(draw.clip) {
                encoder.setScissorRect(draw.clip);
                clip_now = Some(draw.clip);
            }
            // SAFETY: the shader has these at these places (a texture that is
            // no video never reads its second one), `kind` is copied, and the
            // ranges are those `take` has written.
            unsafe {
                if texture_now != Some(draw.texture) {
                    let chroma = texture.video.as_ref().map_or(&texture.texture, |video| &video.chroma);
                    encoder.setFragmentTexture_atIndex(Some(&texture.texture), 0);
                    encoder.setFragmentTexture_atIndex(Some(chroma), 1);
                    texture_now = Some(draw.texture);
                }
                if !filtering_now.is_some_and(|now| std::ptr::eq(&**now, &*texture.filtering)) {
                    encoder.setFragmentSamplerState_atIndex(Some(&texture.filtering), 0);
                    filtering_now = Some(&texture.filtering);
                }
                if kind_now != Some(kind) {
                    encoder.setFragmentBytes_length_atIndex(NonNull::from(&kind).cast(), size_of::<MeshKind>(), 1);
                    kind_now = Some(kind);
                }
                encoder.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount_baseVertex_baseInstance(
                    MTLPrimitiveType::Triangle,
                    draw.indices,
                    MTLIndexType::UInt32,
                    indices,
                    draw.first_index * size_of::<u32>(),
                    1,
                    draw.first_vertex,
                    0,
                );
            }
        }
    }

    // ------------------------------------------------------------------------

    /// Has the card make the smaller copies of the textures that changed.
    /// (They stay in `old_mipmaps` until it has been given `commands`.)
    fn make_mipmaps(&self, commands: &Commands) -> Result<()> {
        if self.old_mipmaps.is_empty() {
            return Ok(());
        }
        let encoder = made("encoder", commands.blitCommandEncoder())?;
        for texture in self.old_mipmaps.iter().filter_map(|id| self.textures.get(id)).filter(|texture| texture.mipmaps) {
            encoder.generateMipmapsForTexture(&texture.texture);
        }
        encoder.endEncoding();
        Ok(())
    }

    /// Makes or changes a texture.
    pub fn set_texture(&mut self, id: TextureId, delta: &ImageDelta) {
        let [w, h] = delta.image.size();
        let side = self.device.max_texture_side();
        if w == 0 || h == 0 || w > side || h > side {
            log::error!("a texture of {w}x{h}, where up to {side}x{side} are possible");
            return;
        }
        let (format, pixels): (_, &[u8]) = match &delta.image {
            ImageData::Color(image) => (PICTURE, bytemuck::cast_slice(&image.pixels)),
            ImageData::Font(image) => (ONE_BYTE, &image.pixels),
            ImageData::Video(image) => match &image.format {
                VideoFormat::Rgba => (PICTURE, &image.bytes),
                VideoFormat::Nv12(colors) => {
                    if delta.pos.is_some() {
                        log::error!("a part of a video's frame");
                    } else if let Err(why) = autoreleasepool(|_| self.set_video(id, image, colors, delta.options)) {
                        log::error!("couldn't show a video's frame of {w}x{h}: {why}");
                    }
                    return;
                }
            },
        };
        assert_eq!(pixels.len(), w * h * texel(format), "a texture of {w}x{h} with other than that many pixels");
        match autoreleasepool(|_| self.try_set_texture(id, delta, [w, h], format, pixels)) {
            Ok(()) if format == ONE_BYTE && delta.pos.is_none() => self.font_height = h,
            Ok(()) => {}
            Err(why) => {
                log::error!("couldn't make a texture of {w}x{h}: {why}");
                // A picture may be missing, but there is no going on without
                // any text.
                if format == ONE_BYTE {
                    self.device.lost.store(true, Relaxed);
                }
            }
        }
    }

    fn try_set_texture(&mut self, id: TextureId, delta: &ImageDelta, size: [usize; 2], format: MTLPixelFormat, pixels: &[u8]) -> Result<()> {
        let filtering = self.filtering(delta.options)?;
        let mipmaps = delta.options.mipmap_mode.is_some() && size.iter().any(|&side| side > 1);
        let changes = |texture: &Texture| delta.pos.is_some() || texture.size == size && texture.format == format && texture.mipmaps == mipmaps && texture.video.is_none();
        if self.textures.get(&id).is_some_and(changes) {
            self.wait();
        }
        let has_mipmaps = match self.textures.get_mut(&id) {
            Some(texture) if changes(texture) => {
                let [x, y] = delta.pos.unwrap_or_default();
                if x + size[0] > texture.size[0] || y + size[1] > texture.size[1] || format != texture.format || texture.video.is_some() {
                    log::error!("a change to a texture that is outside of it, or of another kind");
                    return Ok(());
                }
                write(&texture.texture, [x, y], size, format, pixels);
                texture.filtering = filtering;
                texture.mipmaps
            }
            _ if delta.pos.is_some() => {
                log::error!("a change to a texture that isn't there");
                return Ok(());
            }
            _ => {
                let texture = self.device.texture(size, format, mipmaps, pixels)?;
                self.textures.insert(id, Texture { texture, filtering, size, format, mipmaps, video: None });
                mipmaps
            }
        };
        if has_mipmaps && !self.old_mipmaps.contains(&id) {
            self.old_mipmaps.push(id);
        }
        Ok(())
    }

    /// Makes or changes a texture that is a frame of a video, which the
    /// shader turns into colours.
    fn set_video(&mut self, id: TextureId, image: &VideoImage, colors: &VideoColors, options: TextureOptions) -> Result<()> {
        assert!(image.is_whole(), "a video's frame of {:?} with other than that many pixels", image.size);
        let filtering = self.filtering(options)?;
        let half = image.size.map(|side| side / 2);
        let (brightness, chroma) = image.bytes.split_at(image.size[0] * image.size[1]);
        let same = |texture: &Texture| texture.size == image.size && texture.video.as_ref().is_some_and(|video| video.colors == *colors);
        if self.textures.get(&id).is_some_and(same) {
            self.wait();
        }
        if let Some(Texture { texture, filtering: old, video: Some(video), .. }) = self.textures.get_mut(&id).filter(|texture| same(texture)) {
            *old = filtering;
            write(texture, [0, 0], image.size, ONE_BYTE, brightness);
            write(&video.chroma, [0, 0], half, CHROMA, chroma);
            return Ok(());
        }
        let texture = self.device.texture(image.size, ONE_BYTE, false, brightness)?;
        let chroma = self.device.texture(half, CHROMA, false, chroma)?;
        let video = Some(Video { chroma, colors: *colors });
        self.textures.insert(id, Texture { texture, filtering, size: image.size, format: ONE_BYTE, mipmaps: false, video });
        Ok(())
    }

    /// How a texture's texels become pixels.
    fn filtering(&mut self, options: TextureOptions) -> Result<Retained<ProtocolObject<dyn MTLSamplerState>>> {
        if let Some(there) = self.filterings.get(&options) {
            return Ok(there.clone());
        }
        let filter = |filter: TextureFilter| match filter {
            TextureFilter::Nearest => MTLSamplerMinMagFilter::Nearest,
            TextureFilter::Linear => MTLSamplerMinMagFilter::Linear,
        };
        let wrap = match options.wrap_mode {
            TextureWrapMode::ClampToEdge => MTLSamplerAddressMode::ClampToEdge,
            TextureWrapMode::Repeat => MTLSamplerAddressMode::Repeat,
            TextureWrapMode::MirroredRepeat => MTLSamplerAddressMode::MirrorRepeat,
        };
        let desc = MTLSamplerDescriptor::new();
        desc.setMinFilter(filter(options.minification));
        desc.setMagFilter(filter(options.magnification));
        desc.setMipFilter(match options.mipmap_mode {
            None => MTLSamplerMipFilter::NotMipmapped,
            Some(TextureFilter::Nearest) => MTLSamplerMipFilter::Nearest,
            Some(TextureFilter::Linear) => MTLSamplerMipFilter::Linear,
        });
        desc.setSAddressMode(wrap);
        desc.setTAddressMode(wrap);
        let sampler = made("sampler", self.device.device.newSamplerStateWithDescriptor(&desc))?;
        self.filterings.insert(options, sampler.clone());
        Ok(sampler)
    }

    pub fn free_texture(&mut self, id: TextureId) {
        // (A frame that still needs it keeps it until it is drawn.)
        self.textures.remove(&id);
        self.old_mipmaps.retain(|old| *old != id);
    }

    /// Nothing piles up without frames, unlike with Direct3D.
    pub fn flush(&self) {}

    /// Nothing will be drawn for a while: what is only there for the next
    /// frames goes.
    pub fn rest(&mut self) {
        self.wait();
        self.meshes = Vec::new();
        self.draws = Vec::new();
        self.drawn = None;
    }

    /// The picture that was drawn last on the surface.
    ///
    /// # Errors
    /// When another window's was drawn since, or there is no memory for it.
    pub fn read(&mut self, surface: &Surface) -> Result<egui::ColorImage> {
        let drawn = made("frame of this window", self.drawn.filter(|drawn| drawn.window == surface.id()))?;
        // What is on its way to the screen can't be read. It is drawn once
        // more, on something that can.
        autoreleasepool(|_| {
            let (copy, commands) = self.draw_to_read(drawn)?;
            commands.waitUntilCompleted();
            commands.error().map_or_else(|| Ok(pixels(&copy)), |why| Err(why.into()))
        })
    }

    /// Has the card draw [`Self::draws`] on a texture for [`pixels`], which
    /// has them when that is done.
    fn draw_to_read(&mut self, drawn: Drawn) -> Result<(Retained<ProtocolObject<dyn MTLTexture>>, Commands)> {
        let desc = description(drawn.size.map(|side| side.max(1) as usize), WINDOW, false, self.device.shared);
        desc.setUsage(MTLTextureUsage::RenderTarget);
        let on = made("memory for a picture", self.device.device.newTextureWithDescriptor(&desc))?;
        let commands = self.draw(&on, drawn)?;
        if self.device.shared == MTLStorageMode::Managed {
            let encoder = made("encoder", commands.blitCommandEncoder())?;
            encoder.synchronizeResource(ProtocolObject::from_ref(&*on));
            encoder.endEncoding();
        }
        commands.commit();
        self.old_mipmaps.clear();
        Ok((on, commands))
    }
}

/// What [`Painter::draw_to_read`] has drawn.
fn pixels(texture: &ProtocolObject<dyn MTLTexture>) -> egui::ColorImage {
    let size = [texture.width(), texture.height()];
    let mut pixels = vec![[0_u8; 4]; size[0] * size[1]];
    // SAFETY: `pixels` has a row's bytes for each of the texture's rows.
    unsafe { texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(NonNull::from(&mut pixels[..]).cast(), size[0] * 4, region([0, 0], size), 0) };
    let pixels = pixels.iter().map(|&[b, g, r, a]| egui::Color32::from_rgba_premultiplied(r, g, b, a)).collect();
    egui::ColorImage { size, pixels }
}

impl Device {
    fn texture(&self, size: [usize; 2], format: MTLPixelFormat, mipmaps: bool, pixels: &[u8]) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
        let desc = description(size, format, mipmaps, self.shared);
        let texture = made("memory for it", self.device.newTextureWithDescriptor(&desc))?;
        write(&texture, [0, 0], size, format, pixels);
        Ok(texture)
    }
}

fn description(size: [usize; 2], format: MTLPixelFormat, mipmaps: bool, storage: MTLStorageMode) -> Retained<MTLTextureDescriptor> {
    // SAFETY: the size is one a texture can have.
    let desc = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, size[0], size[1], mipmaps) };
    desc.setStorageMode(storage);
    desc.setUsage(MTLTextureUsage::ShaderRead);
    desc
}

fn region([x, y]: [usize; 2], [width, height]: [usize; 2]) -> MTLRegion {
    MTLRegion { origin: MTLOrigin { x, y, z: 0 }, size: MTLSize { width, height, depth: 1 } }
}

/// Writes `pixels` into a part of a texture, which the card isn't using.
fn write(texture: &ProtocolObject<dyn MTLTexture>, at: [usize; 2], size: [usize; 2], format: MTLPixelFormat, pixels: &[u8]) {
    let row = size[0] * texel(format);
    assert!(pixels.len() >= row * size[1] && at[0] + size[0] <= texture.width() && at[1] + size[1] <= texture.height(), "more than the texture's or the picture's pixels");
    // SAFETY: the part is inside the texture, and `pixels` has `row` bytes for
    // each of its rows.
    unsafe { texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region(at, size), 0, NonNull::from(pixels).cast(), row) };
}

/// The part of the window's pixels a clip rectangle leaves (as egui_glow's
/// `set_clip_rect` rounds it).
fn scissor([width, height]: [u32; 2], pixels_per_point: f32, clip: egui::Rect) -> MTLScissorRect {
    let px = |points: f32, from: i32, to: u32| ((pixels_per_point * points).round() as i32).clamp(from, to as i32);
    let (left, top) = (px(clip.min.x, 0, width), px(clip.min.y, 0, height));
    let (right, bottom) = (px(clip.max.x, left, width), px(clip.max.y, top, height));
    MTLScissorRect { x: left as usize, y: top as usize, width: (right - left) as usize, height: (bottom - top) as usize }
}
