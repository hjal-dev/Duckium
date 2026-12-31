use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dpi::PhysicalSize;
use euclid::default::Size2D as UntypedSize2D;
use gleam::gl::{self, Gl};
use servo::{DeviceIntRect, RefreshDriver, RenderingContext, RgbaImage};
use surfman::{
    Adapter, Connection, ContextAttributeFlags, ContextAttributes, Error, GLApi, GLVersion, Surface, SurfaceAccess, SurfaceTexture,
    SurfaceType,
};

use surfman::{angle, multi, wgl};
use winapi::um::d3d11::ID3D11Texture2D;

type Device = multi::device::Device<wgl::device::Device, angle::device::Device>;
type Context = multi::context::Context<wgl::device::Device, angle::device::Device>;
type DeviceSurface = multi::surface::Surface<wgl::device::Device, angle::device::Device>;
type GraphicsConnection = multi::connection::Connection<wgl::device::Device, angle::device::Device>;

use crate::failure::catch;
use crate::output::SharedOutput;
use crate::state::{CPU_OUTPUT, FRAME, add_warning};

static WGL_FAILED: AtomicBool = AtomicBool::new(false);

pub struct DuckiumContext {
    device: ManuallyDrop<RefCell<Device>>,
    context: ManuallyDrop<RefCell<Context>>,
    gleam_gl: Rc<dyn Gl>,
    glow_gl: Arc<glow::Context>,
    size: Cell<PhysicalSize<u32>>,
    refresh_driver: Option<Rc<dyn RefreshDriver>>,
    output: RefCell<Option<SharedOutput>>,
    frames: Cell<u64>,
    read_buffer: RefCell<Vec<u8>>,
    uses_angle: bool,
    failure: RefCell<Option<String>>,
}

fn describe(error: Error) -> String {
    format!("{:?}", error)
}

fn angle_forced() -> bool {
    std::env::var("DUCKIUM_FORCE_ANGLE").is_ok_and(|value| !value.is_empty() && value != "0")
}

fn attach_surface(device: &Device, context: &mut Context, surface: DeviceSurface) -> Result<(), String> {
    device.bind_surface_to_context(context, surface).map_err(|(error, mut surface)| {
        let _ = device.destroy_surface(context, &mut surface);
        describe(error)
    })
}

fn attach_new_surface(device: &Device, context: &mut Context, size: PhysicalSize<u32>) -> Result<(), String> {
    device.make_context_current(context).map_err(describe)?;
    let surface_type = SurfaceType::Generic { size: euclid::Size2D::new(size.width as i32, size.height as i32) };
    let surface = device.create_surface(context, SurfaceAccess::GPUOnly, surface_type).map_err(describe)?;
    attach_surface(device, context, surface)?;
    device.make_context_current(context).map_err(describe)
}

impl DuckiumContext {
    pub fn new(
        size: PhysicalSize<u32>,
        refresh_driver: Option<Rc<dyn RefreshDriver>>,
        output_name: String,
    ) -> Result<DuckiumContext, String> {
        if !angle_forced() && !WGL_FAILED.load(Ordering::Acquire) {
            let wgl = catch(|| {
                let connection = GraphicsConnection::Default(Connection::new().map_err(describe)?);
                Self::open(connection, size, refresh_driver.clone(), output_name.clone())
            });
            match wgl {
                Ok(context) => return Ok(context),
                Err(error) => {
                    WGL_FAILED.store(true, Ordering::Release);
                    add_warning(format!("The fast graphics path isn't available, using ANGLE instead: {error}"));
                }
            }
        }

        catch(|| {
            let connection = GraphicsConnection::Alternate(angle::connection::Connection::new().map_err(describe)?);
            Self::open(connection, size, refresh_driver, output_name)
        })
        .map_err(|error| format!("ANGLE couldn't start: {error}"))
    }

    fn open(
        connection: GraphicsConnection,
        size: PhysicalSize<u32>,
        refresh_driver: Option<Rc<dyn RefreshDriver>>,
        output_name: String,
    ) -> Result<DuckiumContext, String> {
        let adapter = connection.create_adapter().map_err(describe)?;
        let device = connection.create_device(&adapter).map_err(describe)?;
        let flags = ContextAttributeFlags::ALPHA | ContextAttributeFlags::DEPTH | ContextAttributeFlags::STENCIL;
        let gl_api = connection.gl_api();
        let version = match gl_api {
            GLApi::GLES => GLVersion { major: 3, minor: 0 },
            GLApi::GL => GLVersion { major: 3, minor: 2 },
        };
        let descriptor = device.create_context_descriptor(&ContextAttributes { flags, version }).map_err(describe)?;
        let mut context = device.create_context(&descriptor, None).map_err(describe)?;
        if let Err(error) = attach_new_surface(&device, &mut context, size) {
            let _ = device.destroy_context(&mut context);
            return Err(error);
        }

        let gleam_gl = match gl_api {
            GLApi::GL => unsafe { gl::GlFns::load_with(|name| device.get_proc_address(&context, name)) },
            GLApi::GLES => unsafe { gl::GlesFns::load_with(|name| device.get_proc_address(&context, name)) },
        };
        let glow_gl = unsafe { glow::Context::from_loader_function(|name| device.get_proc_address(&context, name)) };

        let output = match &device {
            Device::Default(device) => SharedOutput::new(output_name, device.native_device().d3d11_device).ok(),
            Device::Alternate(_) => None,
        };

        Ok(DuckiumContext {
            uses_angle: matches!(device, Device::Alternate(_)),
            device: ManuallyDrop::new(RefCell::new(device)),
            context: ManuallyDrop::new(RefCell::new(context)),
            gleam_gl,
            glow_gl: Arc::new(glow_gl),
            size: Cell::new(size),
            refresh_driver,
            output: RefCell::new(output),
            frames: Cell::new(0),
            read_buffer: RefCell::new(Vec::new()),
            failure: RefCell::new(None),
        })
    }

    pub fn frames(&self) -> u64 {
        self.frames.get()
    }

    pub fn uses_angle(&self) -> bool {
        self.uses_angle
    }

    pub fn failure(&self) -> Option<String> {
        self.failure.borrow().clone()
    }

    pub fn output_name(&self) -> String {
        self.output.borrow().as_ref().map_or_else(String::new, |output| output.name().to_string())
    }

    pub fn output_size(&self) -> (u32, u32) {
        self.output.borrow().as_ref().map_or((0, 0), SharedOutput::size)
    }

    fn framebuffer_id(&self) -> u32 {
        let device = self.device.borrow();
        let context = self.context.borrow();
        match device.context_surface_info(&context) {
            Ok(Some(info)) => match info.framebuffer_object {
                Some(framebuffer) => framebuffer.0.get(),
                None => 0,
            },
            _ => 0,
        }
    }

    fn attempt<T>(&self, step: &str, work: impl FnOnce() -> Result<T, String>) -> Option<T> {
        match catch(work) {
            Ok(value) => Some(value),
            Err(error) => {
                if !self.uses_angle {
                    WGL_FAILED.store(true, Ordering::Release);
                }
                let gpu = self.gleam_gl.get_string(gl::RENDERER);
                let driver = self.gleam_gl.get_string(gl::VERSION);
                *self.failure.borrow_mut() = Some(format!("{step} failed: {error} ({gpu}, {driver})"));
                None
            }
        }
    }

    fn replace_surface(&self, size: PhysicalSize<u32>) -> Result<(), String> {
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        if let Some(mut old) = device.unbind_surface_from_context(&mut context).map_err(describe)? {
            device.destroy_surface(&mut context, &mut old).map_err(describe)?;
        }
        attach_new_surface(&device, &mut context, size)
    }

    fn share_frame(&self) -> Result<bool, String> {
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        let surface = device.unbind_surface_from_context(&mut context).map_err(describe)?.ok_or("the page has no surface")?;
        let size = self.size.get();
        let texture = device.surface_info(&surface).id.0 as *mut ID3D11Texture2D;
        let copied = match self.output.borrow_mut().as_mut() {
            Some(output) => output.copy_from(texture, size.width, size.height),
            None => Err("no shared texture".to_string()),
        };
        attach_surface(&device, &mut context, surface)?;
        device.make_context_current(&context).map_err(describe)?;
        if let Err(error) = copied {
            add_warning(format!("The shared texture failed, copying frames through memory instead: {error}"));
            *self.output.borrow_mut() = None;
            return Ok(false);
        }
        Ok(true)
    }

    fn read_frame(&self) {
        let size = self.size.get();
        let framebuffer = self.framebuffer_id();
        self.gleam_gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
        let mut pixels = self.read_buffer.borrow_mut();
        pixels.resize(size.width as usize * size.height as usize * 4, 0);
        self.gleam_gl.read_pixels_into_buffer(0, 0, size.width as i32, size.height as i32, gl::RGBA, gl::UNSIGNED_BYTE, &mut pixels);
        let Ok(mut frame) = FRAME.lock() else { return };
        std::mem::swap(&mut frame.pixels, &mut *pixels);
        frame.name.clear();
        frame.width = size.width;
        frame.height = size.height;
        frame.sequence = frame.sequence.wrapping_add(1);
        self.frames.set(self.frames.get() + 1);
    }
}

impl Drop for DuckiumContext {
    fn drop(&mut self) {
        if self.failure.borrow().is_some() {
            return;
        }
        let closed = self.attempt("Closing the page", || {
            let device = self.device.borrow();
            let mut context = self.context.borrow_mut();
            device.destroy_context(&mut context).map_err(describe)
        });
        if closed.is_some() {
            unsafe {
                ManuallyDrop::drop(&mut self.context);
                ManuallyDrop::drop(&mut self.device);
            }
        } else if let Some(failure) = self.failure() {
            add_warning(failure);
        }
    }
}

impl RenderingContext for DuckiumContext {
    fn prepare_for_rendering(&self) {
        let framebuffer = self.framebuffer_id();
        self.gleam_gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
    }

    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        let framebuffer = self.framebuffer_id();
        self.gleam_gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
        self.gleam_gl.bind_vertex_array(0);
        let width = source_rectangle.width();
        let height = source_rectangle.height();
        let pixels = self.gleam_gl.read_pixels(source_rectangle.min.x, source_rectangle.min.y, width, height, gl::RGBA, gl::UNSIGNED_BYTE);
        let stride = width as usize * 4;
        let mut flipped: Vec<u8> = Vec::with_capacity(pixels.len());
        let mut row = height as usize;
        while row > 0 {
            row -= 1;
            flipped.extend_from_slice(&pixels[row * stride..(row + 1) * stride]);
        }
        RgbaImage::from_raw(width as u32, height as u32, flipped)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 || self.size.get() == size {
            return;
        }
        self.size.set(size);
        if self.failure.borrow().is_none() {
            self.attempt("Resizing the page", || self.replace_surface(size));
        }
    }

    fn present(&self) {
        if self.failure.borrow().is_some() {
            return;
        }
        if self.output.borrow().is_some() && !CPU_OUTPUT.load(Ordering::Acquire) {
            self.gleam_gl.finish();
            match self.attempt("Sharing a frame with the game", || self.share_frame()) {
                Some(true) => {
                    self.frames.set(self.frames.get() + 1);
                    return;
                }
                Some(false) => {}
                None => return,
            }
        }
        self.read_frame();
    }

    fn make_current(&self) -> Result<(), Error> {
        let device = self.device.borrow();
        let context = self.context.borrow();
        device.make_context_current(&context)
    }

    fn gleam_gl_api(&self) -> Rc<dyn Gl> {
        self.gleam_gl.clone()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.glow_gl.clone()
    }

    fn create_texture(&self, surface: Surface) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        let surface = multi::surface::Surface::Default(surface);
        let size = device.surface_info(&surface).size;
        let surface_texture = match device.create_surface_texture(&mut context, surface) {
            Ok(texture) => texture,
            Err(_) => return None,
        };
        let gl_texture = match device.surface_texture_object(&surface_texture) {
            Some(texture) => texture.0.get(),
            None => 0,
        };
        match surface_texture {
            multi::surface::SurfaceTexture::Default(texture) => Some((texture, gl_texture, size)),
            multi::surface::SurfaceTexture::Alternate(_) => unreachable!(),
        }
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        match device.destroy_surface_texture(&mut context, multi::surface::SurfaceTexture::Default(surface_texture)).ok()? {
            multi::surface::Surface::Default(surface) => Some(surface),
            multi::surface::Surface::Alternate(_) => unreachable!(),
        }
    }

    fn connection(&self) -> Option<Connection> {
        match self.device.borrow().connection() {
            GraphicsConnection::Default(connection) => Some(connection),
            GraphicsConnection::Alternate(_) => None,
        }
    }

    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        self.refresh_driver.clone()
    }

    fn adapter(&self) -> Option<Adapter> {
        match self.device.borrow().adapter() {
            multi::device::Adapter::Default(adapter) => Some(adapter),
            multi::device::Adapter::Alternate(_) => None,
        }
    }
}
