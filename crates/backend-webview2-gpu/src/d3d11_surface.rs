use parking_lot::Mutex;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result as WinResult};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
    D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_RESOURCE_MISC_SHARED, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice, IDXGIResource};

/// Adapter-matched D3D11 device and legacy DXGI shared BGRA texture for GPU-to-GPU WGC copies.
pub struct D3d11SharedSurface {
    device: ID3D11Device,
    context: Mutex<ID3D11DeviceContext>,
    texture: ID3D11Texture2D,
    shared_handle: u64,
    width: u32,
    height: u32,
    zero_buf: Vec<u8>,
}

unsafe impl Send for D3d11SharedSurface {}
unsafe impl Sync for D3d11SharedSurface {}

impl D3d11SharedSurface {
    /// # Safety
    /// `host_d3d11_device` must be null or a valid borrowed `*mut ID3D11Device`.
    pub unsafe fn new(
        host_d3d11_device: *mut c_void,
        width: u32,
        height: u32,
    ) -> WinResult<Self> {
        let adapter = resolve_adapter(host_d3d11_device);
        let (device, context) = create_device(adapter.as_ref())?;
        let (texture, shared_handle) = create_shared_texture(&device, width, height)?;

        Ok(Self {
            device,
            context: Mutex::new(context),
            texture,
            shared_handle,
            width: width.max(1),
            height: height.max(1),
            zero_buf: vec![0u8; (width.max(1) as usize) * (height.max(1) as usize) * 4],
        })
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn shared_handle(&self) -> u64 {
        self.shared_handle
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn copy_from_texture(&self, src_tex: &ID3D11Texture2D) {
        unsafe {
            let mut src_desc = D3D11_TEXTURE2D_DESC::default();
            src_tex.GetDesc(&mut src_desc);
            let copy_w = src_desc.Width.min(self.width);
            let copy_h = src_desc.Height.min(self.height);
            if copy_w == 0 || copy_h == 0 {
                return;
            }

            let src_box = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: copy_w,
                bottom: copy_h,
                back: 1,
            };

            let ctx = self.context.lock();
            if copy_w < self.width || copy_h < self.height {
                ctx.UpdateSubresource(
                    &self.texture,
                    0,
                    None,
                    self.zero_buf.as_ptr() as *const c_void,
                    self.width * 4,
                    0,
                );
            }
            ctx.CopySubresourceRegion(&self.texture, 0, 0, 0, 0, src_tex, 0, Some(&src_box));
            ctx.Flush();
        }
    }

    pub fn clear_transparent(&self) {
        let ctx = self.context.lock();
        unsafe {
            ctx.UpdateSubresource(
                &self.texture,
                0,
                None,
                self.zero_buf.as_ptr() as *const c_void,
                self.width * 4,
                0,
            );
            ctx.Flush();
        }
    }
}

unsafe fn resolve_adapter(host_d3d11_device: *mut c_void) -> Option<IDXGIAdapter> {
    if host_d3d11_device.is_null() {
        return None;
    }
    let borrowed: ManuallyDrop<ID3D11Device> =
        ManuallyDrop::new(ID3D11Device::from_raw(host_d3d11_device));
    let dxgi_dev: IDXGIDevice = borrowed.cast().ok()?;
    dxgi_dev.GetAdapter().ok()
}

unsafe fn create_device(
    adapter: Option<&IDXGIAdapter>,
) -> WinResult<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [D3D_FEATURE_LEVEL_11_0];
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    let mut device = None;
    let mut context = None;

    if let Some(adp) = adapter {
        let res = D3D11CreateDevice(
            adp,
            D3D_DRIVER_TYPE_UNKNOWN,
            None,
            flags,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        );
        if res.is_ok() {
            if let (Some(d), Some(c)) = (device.take(), context.take()) {
                return Ok((d, c));
            }
        }
    }

    let hw = D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        None,
        flags,
        Some(&levels),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    );
    if hw.is_ok() {
        if let (Some(d), Some(c)) = (device.take(), context.take()) {
            return Ok((d, c));
        }
    }

    D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_WARP,
        None,
        flags,
        Some(&levels),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )?;

    Ok((device.unwrap(), context.unwrap()))
}

unsafe fn create_shared_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> WinResult<(ID3D11Texture2D, u64)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width.max(1),
        Height: height.max(1),
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
    };

    let mut tex = None;
    device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    let tex = tex.unwrap();
    let dxgi_res: IDXGIResource = tex.cast()?;
    let handle = dxgi_res.GetSharedHandle()?;
    Ok((tex, handle.0 as u64))
}
