use std::cell::Cell;

use anyhow::{Context as _, Result, bail};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::{
            Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIKeyedMutex},
        },
    },
    core::Interface,
};

use super::{SharedFrame, acquire_sync, compile_shader, create, defer};

const SHADER: &str = include_str!("composite.hlsl");

pub(crate) struct Compositor {
    device: ID3D11Device,
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    /// Indexed by whether the pixel shader should linearize.
    params: [ID3D11Buffer; 2],
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    depth_stencil: ID3D11DepthStencilState,
    rasterizer: ID3D11RasterizerState,
    reported_format: Cell<Option<DXGI_FORMAT>>,
}

impl Compositor {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let vertex_code = compile_shader(SHADER, "composite_vertex", "vs_4_0")?;
        let fragment_code = compile_shader(SHADER, "composite_fragment", "ps_4_0")?;

        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: D3D11_FLOAT32_MAX,
        };
        let depth_stencil_desc = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            StencilEnable: false.into(),
            ..Default::default()
        };
        let rasterizer_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        };

        Ok(Self {
            device: device.clone(),
            vertex: create("composite vertex shader", |out| unsafe {
                device.CreateVertexShader(&vertex_code, None, Some(out))
            })?,
            fragment: create("composite pixel shader", |out| unsafe {
                device.CreatePixelShader(&fragment_code, None, Some(out))
            })?,
            params: [params_buffer(device, 0)?, params_buffer(device, 1)?],
            sampler: create("composite sampler", |out| unsafe {
                device.CreateSamplerState(&sampler_desc, Some(out))
            })?,
            blend: create("composite blend state", |out| unsafe {
                device.CreateBlendState(&blend_desc, Some(out))
            })?,
            depth_stencil: create("composite depth stencil state", |out| unsafe {
                device.CreateDepthStencilState(&depth_stencil_desc, Some(out))
            })?,
            rasterizer: create("composite rasterizer state", |out| unsafe {
                device.CreateRasterizerState(&rasterizer_desc, Some(out))
            })?,
            reported_format: Cell::new(None),
        })
    }

    /// Blends `overlay` (premultiplied BGRA) over the whole back buffer, stretched to its size.
    pub(crate) fn draw(
        &self,
        context: &ID3D11DeviceContext,
        back_buffer: &ID3D11Texture2D,
        overlay: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { back_buffer.GetDesc(&mut desc) };
        let Some((format, mut linearize)) = view_format(desc.Format) else {
            // We error once per format so the caller doesn't log every frame.
            if self.reported_format.replace(Some(desc.Format)) == Some(desc.Format) {
                return Ok(());
            }
            bail!("unsupported back buffer format {:?}", desc.Format);
        };
        let rtv = self.create_rtv(back_buffer, &desc, format).or_else(|err| {
            // A typed sRGB buffer can refuse a UNORM view, so write linear color through sRGB.
            if !matches!(
                desc.Format,
                DXGI_FORMAT_R8G8B8A8_UNORM_SRGB | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
            ) {
                return Err(err);
            }
            linearize = true;
            self.create_rtv(back_buffer, &desc, desc.Format)
        })?;
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: desc.Width as f32,
            Height: desc.Height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        unsafe {
            // Targets go first: binding an SRV that's still an output gets it nulled.
            context.OMSetRenderTargets(Some(&[Some(rtv)]), None);
            context.OMSetBlendState(&self.blend, None, 0xFFFFFFFF);
            context.OMSetDepthStencilState(&self.depth_stencil, 0);
            context.RSSetState(&self.rasterizer);
            context.RSSetViewports(Some(&[viewport]));
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vertex, None);
            context.GSSetShader(None, None);
            context.HSSetShader(None, None);
            context.DSSetShader(None, None);
            context.PSSetShader(&self.fragment, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.params[linearize as usize].clone())]));
            context.PSSetShaderResources(0, Some(&[Some(overlay.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.Draw(3, 0);
            // A bound RTV keeps the back buffer alive and breaks the host's ResizeBuffers.
            context.PSSetShaderResources(0, Some(&[None]));
            context.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    fn create_rtv(
        &self,
        back_buffer: &ID3D11Texture2D,
        desc: &D3D11_TEXTURE2D_DESC,
        format: DXGI_FORMAT,
    ) -> Result<ID3D11RenderTargetView> {
        let rtv_desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: format,
            ViewDimension: if desc.SampleDesc.Count > 1 {
                D3D11_RTV_DIMENSION_TEXTURE2DMS
            } else {
                D3D11_RTV_DIMENSION_TEXTURE2D
            },
            ..Default::default()
        };
        create("back buffer render target view", |out| unsafe {
            self.device
                .CreateRenderTargetView(back_buffer, Some(&rtv_desc), Some(out))
        })
    }
}

/// Picks the RTV format for a back buffer, plus whether the shader must linearize.
fn view_format(format: DXGI_FORMAT) -> Option<(DXGI_FORMAT, bool)> {
    Some(match format {
        DXGI_FORMAT_R8G8B8A8_TYPELESS
        | DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => (DXGI_FORMAT_R8G8B8A8_UNORM, false),
        DXGI_FORMAT_B8G8R8A8_TYPELESS
        | DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => (DXGI_FORMAT_B8G8R8A8_UNORM, false),
        DXGI_FORMAT_R10G10B10A2_TYPELESS | DXGI_FORMAT_R10G10B10A2_UNORM => {
            (DXGI_FORMAT_R10G10B10A2_UNORM, false)
        }
        DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT => {
            (DXGI_FORMAT_R16G16B16A16_FLOAT, true)
        }
        _ => return None,
    })
}

fn params_buffer(device: &ID3D11Device, linearize: u32) -> Result<ID3D11Buffer> {
    let data = [linearize, 0, 0, 0];
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of_val(&data) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        ..Default::default()
    };
    create("composite constant buffer", |out| unsafe {
        device.CreateBuffer(&desc, Some(&initial), Some(out))
    })
}

/// Opens SharedFrame handles on the compositing device and keeps the last few open.
#[derive(Default)]
pub(crate) struct SharedTextureCache {
    device: Option<ID3D11Device>,
    recent: [Option<SharedFrame>; 2],
    entries: Vec<SharedTexture>,
}

struct SharedTexture {
    frame: SharedFrame,
    mutex: IDXGIKeyedMutex,
    view: ID3D11ShaderResourceView,
}

impl SharedTextureCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Opens (or reuses) the texture for `frame` and runs `f` with its SRV while holding key 0.
    pub(crate) fn with_frame(
        &mut self,
        device: &ID3D11Device,
        frame: SharedFrame,
        timeout_ms: u32,
        f: impl FnOnce(&ID3D11ShaderResourceView) -> Result<()>,
    ) -> Result<bool> {
        if self.device.as_ref() != Some(device) {
            self.clear();
            self.device = Some(device.clone());
        }
        if self.recent[0] != Some(frame) {
            self.recent = [Some(frame), self.recent[0]];
        }
        let recent = self.recent;
        self.entries
            .retain(|entry| recent.contains(&Some(entry.frame)));

        let index = match self.entries.iter().position(|entry| entry.frame == frame) {
            Some(index) => index,
            None => {
                self.entries.push(SharedTexture::open(device, frame)?);
                self.entries.len() - 1
            }
        };
        let entry = &self.entries[index];
        if !acquire_sync(&entry.mutex, timeout_ms)? {
            return Ok(false);
        }
        // The GPUI thread waits forever on this key, so a panic must still release it.
        let _release = defer(|| {
            if let Err(error) = unsafe { entry.mutex.ReleaseSync(0) } {
                log::warn!("IDXGIKeyedMutex::ReleaseSync: {error}");
            }
        });
        f(&entry.view).map(|()| true)
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}

impl SharedTexture {
    fn open(device: &ID3D11Device, frame: SharedFrame) -> Result<Self> {
        let texture: ID3D11Texture2D = create("shared overlay texture", |out| unsafe {
            device.OpenSharedResource(HANDLE(frame.handle as *mut _), out)
        })?;
        let mutex = texture
            .cast()
            .context("querying the shared overlay's keyed mutex")?;
        let view = create("shared overlay view", |out| unsafe {
            device.CreateShaderResourceView(&texture, None, Some(out))
        })?;
        Ok(Self { frame, mutex, view })
    }
}
