use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use dpi::PhysicalSize;
use euclid::default::Size2D as UntypedSize2D;
use gleam::gl::{self, Gl};
use servo::{DeviceIntRect, RefreshDriver, RenderingContext, RgbaImage};
use surfman::{
    Adapter, Connection, Context, ContextAttributeFlags, ContextAttributes, Device, Error, GLApi, GLVersion, Surface, SurfaceAccess,
    SurfaceTexture, SurfaceType,
};

use winapi::um::d3d11::ID3D11Texture2D;

use crate::output::SharedOutput;

pub struct DuckiumContext {
    device: RefCell<Device>,
    context: RefCell<Context>,
    gleam_gl: Rc<dyn Gl>,
    glow_gl: Arc<glow::Context>,
    size: Cell<PhysicalSize<u32>>,
    refresh_driver: Option<Rc<dyn RefreshDriver>>,
    output: RefCell<SharedOutput>,
    frames: Cell<u64>,
    last_error: RefCell<String>,
}

fn describe(error: Error) -> String {
    format!("{:?}", error)
}

impl DuckiumContext {
    pub fn new(
        size: PhysicalSize<u32>,
        refresh_driver: Option<Rc<dyn RefreshDriver>>,
        output_name: String,
    ) -> Result<DuckiumContext, String> {
        let connection = Connection::new().map_err(describe)?;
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
        device.make_context_current(&context).map_err(describe)?;

        let gleam_gl = match gl_api {
            GLApi::GL => unsafe { gl::GlFns::load_with(|name| device.get_proc_address(&context, name)) },
            GLApi::GLES => unsafe { gl::GlesFns::load_with(|name| device.get_proc_address(&context, name)) },
        };
        let glow_gl = unsafe { glow::Context::from_loader_function(|name| device.get_proc_address(&context, name)) };

        let surface_size = euclid::Size2D::new(size.width as i32, size.height as i32);
        let surface =
            device.create_surface(&context, SurfaceAccess::GPUOnly, SurfaceType::Generic { size: surface_size }).map_err(describe)?;
        if let Err((error, mut surface)) = device.bind_surface_to_context(&mut context, surface) {
            let _ = device.destroy_surface(&mut context, &mut surface);
            return Err(describe(error));
        }
        device.make_context_current(&context).map_err(describe)?;

        let output = SharedOutput::new(output_name, device.native_device().d3d11_device)?;

        Ok(DuckiumContext {
            device: RefCell::new(device),
            context: RefCell::new(context),
            gleam_gl,
            glow_gl: Arc::new(glow_gl),
            size: Cell::new(size),
            refresh_driver,
            output: RefCell::new(output),
            frames: Cell::new(0),
            last_error: RefCell::new(String::new()),
        })
    }

    pub fn frames(&self) -> u64 {
        self.frames.get()
    }

    pub fn output_name(&self) -> String {
        self.output.borrow().name().to_string()
    }

    pub fn output_size(&self) -> (u32, u32) {
        self.output.borrow().size()
    }

    pub fn take_error(&self) -> String {
        std::mem::take(&mut *self.last_error.borrow_mut())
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
}

impl Drop for DuckiumContext {
    fn drop(&mut self) {
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        if let Ok(Some(mut surface)) = device.unbind_surface_from_context(&mut context) {
            let _ = device.destroy_surface(&mut context, &mut surface);
        }
        let _ = device.destroy_context(&mut context);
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
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        if let Ok(Some(mut old)) = device.unbind_surface_from_context(&mut context) {
            let _ = device.destroy_surface(&mut context, &mut old);
        }
        let surface_size = euclid::Size2D::new(size.width as i32, size.height as i32);
        match device.create_surface(&context, SurfaceAccess::GPUOnly, SurfaceType::Generic { size: surface_size }) {
            Ok(surface) => {
                if let Err((error, mut surface)) = device.bind_surface_to_context(&mut context, surface) {
                    let _ = device.destroy_surface(&mut context, &mut surface);
                    *self.last_error.borrow_mut() = describe(error);
                }
            }
            Err(error) => {
                *self.last_error.borrow_mut() = describe(error);
            }
        }
        let _ = device.make_context_current(&context);
    }

    fn present(&self) {
        self.gleam_gl.finish();
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        let surface = match device.unbind_surface_from_context(&mut context) {
            Ok(Some(surface)) => surface,
            _ => return,
        };
        let size = self.size.get();
        let texture = device.surface_info(&surface).id.0 as *mut ID3D11Texture2D;
        match self.output.borrow_mut().copy_from(texture, size.width, size.height) {
            Ok(()) => self.frames.set(self.frames.get() + 1),
            Err(error) => *self.last_error.borrow_mut() = error,
        }
        if let Err((error, mut surface)) = device.bind_surface_to_context(&mut context, surface) {
            let _ = device.destroy_surface(&mut context, &mut surface);
            *self.last_error.borrow_mut() = describe(error);
        }
        let _ = device.make_context_current(&context);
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
        let size = device.surface_info(&surface).size;
        let surface_texture = match device.create_surface_texture(&mut context, surface) {
            Ok(texture) => texture,
            Err(_) => return None,
        };
        let gl_texture = match device.surface_texture_object(&surface_texture) {
            Some(texture) => texture.0.get(),
            None => 0,
        };
        Some((surface_texture, gl_texture, size))
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        device.destroy_surface_texture(&mut context, surface_texture).ok()
    }

    fn connection(&self) -> Option<Connection> {
        Some(self.device.borrow().connection())
    }

    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        self.refresh_driver.clone()
    }

    fn adapter(&self) -> Option<Adapter> {
        Some(self.device.borrow().adapter())
    }
}
