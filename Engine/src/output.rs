use std::ffi::c_void;
use std::ptr;

use winapi::Interface;
use winapi::shared::dxgi::IDXGIKeyedMutex;
use winapi::shared::dxgi1_2::IDXGIResource1;
use winapi::shared::dxgiformat::DXGI_FORMAT_R8G8B8A8_TYPELESS;
use winapi::shared::dxgitype::DXGI_SAMPLE_DESC;
use winapi::shared::ntdef::HANDLE;
use winapi::shared::winerror::{FAILED, WAIT_TIMEOUT};
use winapi::um::d3d11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
};
use winapi::um::handleapi::CloseHandle;
use winapi::um::unknwnbase::IUnknown;

const DXGI_SHARED_RESOURCE_READ: u32 = 0x8000_0000;
const DXGI_SHARED_RESOURCE_WRITE: u32 = 1;

pub struct SharedOutput {
    base_name: String,
    device: *mut ID3D11Device,
    immediate: *mut ID3D11DeviceContext,
    target: *mut ID3D11Texture2D,
    target_handle: HANDLE,
    width: u32,
    height: u32,
    generation: u32,
    name: String,
}

unsafe fn release<T>(pointer: *mut T) {
    if !pointer.is_null() {
        unsafe {
            (*(pointer as *mut IUnknown)).Release();
        }
    }
}

impl SharedOutput {
    pub fn new(base_name: String, device: *mut ID3D11Device) -> Result<SharedOutput, String> {
        if device.is_null() {
            return Err("no D3D11 device".to_string());
        }
        let mut immediate: *mut ID3D11DeviceContext = ptr::null_mut();
        unsafe { (*device).GetImmediateContext(&mut immediate) };
        Ok(SharedOutput {
            base_name,
            device,
            immediate,
            target: ptr::null_mut(),
            target_handle: ptr::null_mut(),
            width: 0,
            height: 0,
            generation: 0,
            name: String::new(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn drop_target(&mut self) {
        unsafe {
            release(self.target);
            if !self.target_handle.is_null() {
                CloseHandle(self.target_handle);
            }
        }
        self.target = ptr::null_mut();
        self.target_handle = ptr::null_mut();
        self.name.clear();
    }

    fn ensure_target(&mut self, width: u32, height: u32) -> Result<(), String> {
        if !self.target.is_null() && self.width == width && self.height == height {
            return Ok(());
        }
        self.drop_target();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_TYPELESS,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
        };
        let mut texture: *mut ID3D11Texture2D = ptr::null_mut();
        let result = unsafe { (*self.device).CreateTexture2D(&desc, ptr::null(), &mut texture) };
        if FAILED(result) {
            return Err(format!("CreateTexture2D failed: 0x{:08X}", result));
        }
        let mut resource: *mut IDXGIResource1 = ptr::null_mut();
        let result =
            unsafe { (*texture).QueryInterface(&IDXGIResource1::uuidof(), &mut resource as *mut *mut IDXGIResource1 as *mut *mut c_void) };
        if FAILED(result) {
            unsafe { release(texture) };
            return Err(format!("no IDXGIResource1: 0x{:08X}", result));
        }
        self.generation += 1;
        let name = format!("{}_{}_{}x{}", self.base_name, self.generation, width, height);
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        wide.push(0);
        let mut handle: HANDLE = ptr::null_mut();
        let result = unsafe {
            (*resource).CreateSharedHandle(ptr::null(), DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE, wide.as_ptr(), &mut handle)
        };
        unsafe { release(resource) };
        if FAILED(result) {
            unsafe { release(texture) };
            return Err(format!("CreateSharedHandle failed: 0x{:08X}", result));
        }
        self.target = texture;
        self.target_handle = handle;
        self.width = width;
        self.height = height;
        self.name = name;
        Ok(())
    }

    pub fn copy_from(&mut self, source: *mut ID3D11Texture2D, width: u32, height: u32) -> Result<(), String> {
        if source.is_null() {
            return Err("no page texture".to_string());
        }
        self.ensure_target(width, height)?;
        let mut mutex: *mut IDXGIKeyedMutex = ptr::null_mut();
        unsafe {
            let result = (*source).QueryInterface(&IDXGIKeyedMutex::uuidof(), &mut mutex as *mut *mut IDXGIKeyedMutex as *mut *mut c_void);
            if FAILED(result) {
                mutex = ptr::null_mut();
            }
            if !mutex.is_null() {
                let result = (*mutex).AcquireSync(0, 100);
                if result == WAIT_TIMEOUT as i32 || FAILED(result) {
                    release(mutex);
                    return Err(format!("AcquireSync failed: 0x{:08X}", result));
                }
            }
            (*self.immediate).CopyResource(self.target as *mut ID3D11Resource, source as *mut ID3D11Resource);
            if !mutex.is_null() {
                (*mutex).ReleaseSync(0);
                release(mutex);
            }
            (*self.immediate).Flush();
        }
        Ok(())
    }
}

impl Drop for SharedOutput {
    fn drop(&mut self) {
        self.drop_target();
        unsafe {
            (*self.immediate).ClearState();
            (*self.immediate).Flush();
            release(self.immediate);
            release(self.device);
        }
    }
}
