use anyhow::{Context, Result};
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

use crate::host::{Renderer, SQUARE, SQUARE_COLOR};

pub struct Dx11 {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain1,
    rtv: Option<ID3D11RenderTargetView>,
    square: ID3D11Texture2D,
    sync: u32,
}

impl Dx11 {
    pub fn new(hwnd: HWND, width: u32, height: u32, sync: u32) -> Result<Self> {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .context("D3D11CreateDevice")?;
        }
        let device: ID3D11Device = device.context("D3D11CreateDevice returned no device")?;
        let context = context.context("D3D11CreateDevice returned no context")?;

        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let swap_chain = unsafe {
            let factory: IDXGIFactory2 = device
                .cast::<IDXGIDevice>()?
                .GetAdapter()
                .context("IDXGIDevice::GetAdapter")?
                .GetParent()
                .context("IDXGIAdapter::GetParent")?;
            factory
                .CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)
                .context("CreateSwapChainForHwnd")?
        };

        let square = solid_texture(&device)?;
        let mut dx = Self { device, context, swap_chain, rtv: None, square, sync };
        dx.create_rtv()?;
        Ok(dx)
    }

    fn create_rtv(&mut self) -> Result<()> {
        unsafe {
            let buffer: ID3D11Texture2D = self.swap_chain.GetBuffer(0).context("GetBuffer")?;
            let mut rtv = None;
            self.device
                .CreateRenderTargetView(&buffer, None, Some(&mut rtv))
                .context("CreateRenderTargetView")?;
            self.rtv = rtv;
        }
        Ok(())
    }
}

fn solid_texture(device: &ID3D11Device) -> Result<ID3D11Texture2D> {
    let pixel = SQUARE_COLOR.map(|c| (c * 255.0) as u8);
    let pixels = pixel.repeat((SQUARE * SQUARE) as usize);
    let desc = D3D11_TEXTURE2D_DESC {
        Width: SQUARE as u32,
        Height: SQUARE as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: SQUARE as u32 * 4,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) }.context("CreateTexture2D")?;
    texture.context("CreateTexture2D returned no texture")
}

impl Renderer for Dx11 {
    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.rtv = None;
        unsafe {
            self.context.OMSetRenderTargets(None, None);
            self.context.ClearState();
            self.swap_chain
                .ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))
                .context("ResizeBuffers")?;
        }
        self.create_rtv()
    }

    fn frame(&mut self, background: [f32; 4], square: RECT) -> Result<()> {
        let rtv = self.rtv.as_ref().context("no render target")?;
        unsafe {
            self.context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.context.ClearRenderTargetView(rtv, &background);
            // ClearView rects drew nothing under DXVK, so the square is a copy.
            let back: ID3D11Texture2D = self.swap_chain.GetBuffer(0).context("GetBuffer")?;
            let src = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: (square.right - square.left) as u32,
                bottom: (square.bottom - square.top) as u32,
                back: 1,
            };
            let (x, y) = (square.left as u32, square.top as u32);
            self.context.CopySubresourceRegion(&back, 0, x, y, 0, &self.square, 0, Some(&src));
            self.swap_chain.Present(self.sync, DXGI_PRESENT(0)).ok().context("Present")?;
        }
        Ok(())
    }
}
