use std::ffi::c_void;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result as WinResult};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
    D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_RESOURCE_MISC_SHARED,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice, IDXGIResource};

/// Manages an independent D3D11 device on the host's GPU adapter and a shared RGBA texture.
pub struct D3d11SharedSurface {
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    shared_handle: u64,
    width: u32,
    height: u32,
}

impl D3d11SharedSurface {
    /// Creates an adapter-matched D3D11 device and legacy DXGI shared texture.
    ///
    /// # Safety
    /// `host_d3d11_device` must either be null or a valid borrowed `*mut ID3D11Device`.
    pub unsafe fn new(
        host_d3d11_device: *mut c_void,
        width: u32,
        height: u32,
    ) -> WinResult<Self> {
        let adapter = resolve_adapter(host_d3d11_device);
        let (device, context) = create_device(adapter.as_ref())?;
        let (texture, shared_handle) = create_shared_texture(&device, width, height)?;

        Ok(Self {
            _device: device,
            context,
            texture,
            shared_handle,
            width,
            height,
        })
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

    /// Uploads a tightly-packed premultiplied RGBA8 buffer to the shared GPU texture and flushes.
    pub fn upload_rgba(&self, rgba: &[u8], stride_bytes: u32) {
        let expected_min = (stride_bytes as usize).saturating_mul(self.height as usize);
        if rgba.len() < expected_min {
            return;
        }
        unsafe {
            self.context.UpdateSubresource(
                &self.texture,
                0,
                None,
                rgba.as_ptr() as *const c_void,
                stride_bytes,
                0,
            );
            self.context.Flush();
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
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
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
