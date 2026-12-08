// Ported and modified from Zed's gpui_windows renderer (Apache-2.0).

use std::{marker::PhantomData, mem::size_of, ops::Range, sync::Arc};

use anyhow::{Context as _, Result, ensure};
use gpui::{
    AtlasTextureId, DevicePixels, GpuSpecs, MonochromeSprite, PaintedPath, PathCurve, PathPaint,
    PathTile, PlatformAtlas, PolychromeSprite, PrimitiveBatch, Quad, Scene, Shadow, Size,
    SubpixelSprite, Underline, get_gamma_correction_ratios, quad_depth, quad_depth_scale,
};
use windows::{
    Win32::{
        Graphics::{
            Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            Direct3D11::*,
            Dxgi::{
                Common::{
                    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_D32_FLOAT,
                    DXGI_SAMPLE_DESC,
                },
                DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice, IDXGIKeyedMutex,
                IDXGIResource,
            },
        },
        System::Threading::INFINITE,
    },
    core::Interface,
};

use super::{acquire_sync, atlas::DirectXAtlas, compile_shader, create};

const SHADERS: &str = include_str!("shaders.hlsl");
const RENDER_TARGET_FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const MAX_INSTANCE_BUFFER_SIZE: usize = 256 * 1024 * 1024;
// cosmic-text hands us grayscale masks, so DirectWrite's tuning becomes constants.
const TEXT_GAMMA: f32 = 1.8;
const GRAYSCALE_ENHANCED_CONTRAST: f32 = 1.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TargetMode {
    Local,
    Shared,
}

/// Plain data, Send + Copy: handed across threads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SharedFrame {
    pub handle: usize,
    pub width: u32,
    pub height: u32,
}

pub(crate) struct OverlayRenderer {
    mode: TargetMode,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    bytecode: Bytecode,
    atlas: Arc<DirectXAtlas>,
    globals: Globals,
    pipelines: Pipelines,
    targets: Targets,
    size: Size<DevicePixels>,
    latest: Option<usize>,
}

impl OverlayRenderer {
    pub(crate) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        mode: TargetMode,
    ) -> Result<Self> {
        let bytecode = Bytecode::compile()?;
        let size = Size {
            width: DevicePixels(1),
            height: DevicePixels(1),
        };
        Ok(Self {
            mode,
            device: device.clone(),
            context: context.clone(),
            atlas: Arc::new(DirectXAtlas::new(device, context)),
            globals: Globals::new(device)?,
            pipelines: Pipelines::new(device, &bytecode)?,
            targets: Targets::new(device, mode, size)?,
            bytecode,
            size,
            latest: None,
        })
    }

    pub(crate) fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.atlas.clone()
    }

    /// No-op when unchanged; recreates the target texture(s). Sizes are clamped to >= 1.
    pub(crate) fn resize(&mut self, size: Size<DevicePixels>) -> Result<()> {
        let size = Size {
            width: DevicePixels(size.width.0.max(1)),
            height: DevicePixels(size.height.0.max(1)),
        };
        if size == self.size {
            return Ok(());
        }
        self.targets = Targets::new(&self.device, self.mode, size)?;
        self.size = size;
        self.latest = None;
        Ok(())
    }

    pub(crate) fn size(&self) -> Size<DevicePixels> {
        self.size
    }

    /// Clears to transparent and renders the scene. Leaves whatever pipeline state it set bound.
    pub(crate) fn draw(&mut self, scene: &Scene) -> Result<()> {
        let index = match self.mode {
            TargetMode::Local => 0,
            TargetMode::Shared => self.latest.map_or(0, |latest| 1 - latest),
        };
        let mutex = self.targets.frames[index].keyed_mutex.clone();
        if let Some(mutex) = &mutex {
            ensure!(acquire_sync(mutex, INFINITE)?, "keyed mutex wait timed out");
        }

        let result = self.render(index, scene);
        unsafe { self.context.OMSetRenderTargets(None, None) };
        if let Some(mutex) = &mutex {
            unsafe {
                self.context.Flush();
                mutex
                    .ReleaseSync(0)
                    .context("IDXGIKeyedMutex::ReleaseSync")?;
            }
        }

        match result {
            Ok(()) => self.latest = Some(index),
            // A half-drawn local target mustn't reach the screen.
            Err(_) if self.mode == TargetMode::Local => self.latest = None,
            Err(_) => {}
        }
        result
    }

    /// Local mode: SRV of the target, None before the first draw.
    pub(crate) fn local_view(&self) -> Option<&ID3D11ShaderResourceView> {
        match (self.mode, self.latest) {
            (TargetMode::Local, Some(index)) => Some(&self.targets.frames[index].srv),
            _ => None,
        }
    }

    /// Shared mode: the last published frame, None before the first draw.
    pub(crate) fn shared_frame(&self) -> Option<SharedFrame> {
        match (self.mode, self.latest) {
            (TargetMode::Shared, Some(index)) => Some(SharedFrame {
                handle: self.targets.frames[index].shared_handle,
                width: self.size.width.0 as u32,
                height: self.size.height.0 as u32,
            }),
            _ => None,
        }
    }

    /// Rebuilds every device object (atlas included, its textures are lost) on a new device.
    pub(crate) fn handle_device_lost(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
    ) -> Result<()> {
        let globals = Globals::new(device)?;
        let pipelines = Pipelines::new(device, &self.bytecode)?;
        let targets = Targets::new(device, self.mode, self.size)?;
        self.atlas.handle_device_lost(device, context);
        self.device = device.clone();
        self.context = context.clone();
        self.globals = globals;
        self.pipelines = pipelines;
        self.targets = targets;
        self.latest = None;
        Ok(())
    }

    pub(crate) fn gpu_specs(&self) -> Option<GpuSpecs> {
        let adapter: IDXGIAdapter1 = unsafe {
            self.device
                .cast::<IDXGIDevice>()
                .ok()?
                .GetAdapter()
                .ok()?
                .cast()
                .ok()?
        };
        let desc = unsafe { adapter.GetDesc1() }.ok()?;
        let device_name = String::from_utf16_lossy(&desc.Description)
            .trim_matches(char::from(0))
            .to_string();
        let driver_name = match desc.VendorId {
            0x10DE => "NVIDIA Corporation".to_string(),
            0x1002 => "AMD Corporation".to_string(),
            0x8086 => "Intel Corporation".to_string(),
            id => format!("Unknown Vendor (ID: {id:#X})"),
        };
        let driver_info = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
            .map(|version| {
                format!(
                    "{}.{}.{}.{}",
                    version >> 48,
                    (version >> 32) & 0xFFFF,
                    (version >> 16) & 0xFFFF,
                    version & 0xFFFF
                )
            })
            .unwrap_or_else(|_| "Unknown Driver".to_string());
        Some(GpuSpecs {
            is_software_emulated: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            device_name,
            driver_name,
            driver_info,
        })
    }

    fn render(&mut self, index: usize, scene: &Scene) -> Result<()> {
        let depth_scale = quad_depth_scale(scene.quads.len());
        self.bind_target(index, depth_scale)?;
        self.upload_scene_buffers(scene)?;

        let context = &self.context;
        let globals = &self.globals;
        let pipelines = &self.pipelines;
        if !scene.quads.is_empty() {
            pipelines.opaque_quads.draw(
                context,
                &pipelines.quads,
                globals,
                scene.quads.len() as u32,
            )?;
        }

        let mut quad_cursor: u32 = 0;
        let mut path_tile_cursor = 0;
        for batch in scene.batches() {
            // Quads carry their own depth; every other batch sits at the quad cursor's depth.
            if matches!(&batch, PrimitiveBatch::Quads(_)) {
                self.set_depth_range(0.0, 1.0);
            } else {
                let depth = quad_depth(quad_cursor, depth_scale);
                self.set_depth_range(depth, depth);
            }

            match batch {
                PrimitiveBatch::Shadows(range) => pipelines.shadows.draw(context, globals, range),
                PrimitiveBatch::Quads(range) => {
                    quad_cursor += range.len() as u32;
                    pipelines.quads.draw(context, globals, range)
                }
                PrimitiveBatch::Paths(range) => {
                    let tiles_start = path_tile_cursor;
                    path_tile_cursor += scene.paths[range]
                        .iter()
                        .map(PaintedPath::tile_count)
                        .sum::<usize>();
                    pipelines
                        .path_tiles
                        .draw(context, globals, tiles_start..path_tile_cursor)
                }
                PrimitiveBatch::Underlines(range) => {
                    pipelines.underlines.draw(context, globals, range)
                }
                PrimitiveBatch::MonochromeSprites { texture_id, range } => {
                    self.draw_sprites(&pipelines.mono_sprites, texture_id, range)
                }
                PrimitiveBatch::SubpixelSprites { texture_id, range } => {
                    self.draw_sprites(&pipelines.subpixel_sprites, texture_id, range)
                }
                PrimitiveBatch::PolychromeSprites { texture_id, range } => {
                    self.draw_sprites(&pipelines.poly_sprites, texture_id, range)
                }
                PrimitiveBatch::Surfaces(_) | PrimitiveBatch::NativeViews(_) => Ok(()),
            }
            .with_context(|| {
                format!(
                    "scene too large: {} paths, {} shadows, {} quads, {} underlines, {} mono, {} subpixel, {} poly",
                    scene.paths.len(),
                    scene.shadows.len(),
                    scene.quads.len(),
                    scene.underlines.len(),
                    scene.monochrome_sprites.len(),
                    scene.subpixel_sprites.len(),
                    scene.polychrome_sprites.len(),
                )
            })?;
        }
        Ok(())
    }

    fn bind_target(&self, index: usize, depth_scale: f32) -> Result<()> {
        let context = &self.context;
        let globals = &self.globals;
        update_buffer(
            context,
            &globals.global_params,
            &[GlobalParams {
                gamma_ratios: get_gamma_correction_ratios(TEXT_GAMMA),
                viewport_size: [self.size.width.0 as f32, self.size.height.0 as f32],
                grayscale_enhanced_contrast: GRAYSCALE_ENHANCED_CONTRAST,
                subpixel_enhanced_contrast: 0.0,
                is_bgr: 0,
                depth_scale,
                _pad: [0; 2],
            }],
        )?;
        let target = &self.targets.frames[index];
        unsafe {
            context.ClearRenderTargetView(&target.rtv, &[0.0; 4]);
            context.ClearDepthStencilView(&self.targets.depth_view, D3D11_CLEAR_DEPTH.0, 0.0, 0);
            context.OMSetRenderTargets(Some(&[Some(target.rtv.clone())]), &self.targets.depth_view);
            context.RSSetState(&globals.rasterizer);
            context.IASetInputLayout(None);
            context.GSSetShader(None, None);
            context.HSSetShader(None, None);
            context.DSSetShader(None, None);
            context.VSSetConstantBuffers(
                0,
                Some(&[
                    Some(globals.global_params.clone()),
                    Some(globals.batch_params.clone()),
                ]),
            );
            context.PSSetConstantBuffers(0, Some(&[Some(globals.global_params.clone())]));
        }
        self.set_depth_range(0.0, 1.0);
        Ok(())
    }

    /// Sets the viewport; equal endpoints collapse every shader depth to the same value.
    fn set_depth_range(&self, min_depth: f32, max_depth: f32) {
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.size.width.0 as f32,
            Height: self.size.height.0 as f32,
            MinDepth: min_depth,
            MaxDepth: max_depth,
        };
        unsafe { self.context.RSSetViewports(Some(&[viewport])) };
    }

    fn upload_scene_buffers(&mut self, scene: &Scene) -> Result<()> {
        let device = &self.device;
        let context = &self.context;
        let pipelines = &mut self.pipelines;

        pipelines.shadows.upload(device, context, &scene.shadows)?;
        pipelines.quads.upload(device, context, &scene.quads)?;
        pipelines
            .underlines
            .upload(device, context, &scene.underlines)?;
        pipelines
            .mono_sprites
            .upload(device, context, &scene.monochrome_sprites)?;
        pipelines
            .subpixel_sprites
            .upload(device, context, &scene.subpixel_sprites)?;
        pipelines
            .poly_sprites
            .upload(device, context, &scene.polychrome_sprites)?;

        if !scene.paths.is_empty() {
            let mut paints = Vec::with_capacity(scene.paths.len());
            let mut curves = Vec::new();
            let mut tiles = Vec::new();
            for path in &scene.paths {
                path.append_to(&mut paints, &mut curves, &mut tiles);
            }
            pipelines.path_tiles.upload(device, context, &tiles)?;
            pipelines.path_curves.write(device, context, &curves)?;
            pipelines.path_paints.write(device, context, &paints)?;
            let views = [
                Some(pipelines.path_curves.view.clone()),
                Some(pipelines.path_paints.view.clone()),
            ];
            unsafe {
                context.VSSetShaderResources(2, Some(&views));
                context.PSSetShaderResources(2, Some(&views));
            }
        }
        Ok(())
    }

    fn draw_sprites<T>(
        &self,
        pipeline: &PipelineState<T>,
        texture_id: AtlasTextureId,
        range: Range<usize>,
    ) -> Result<()> {
        // Cached views can replay sprites whose atlas texture is already gone.
        let Some(view) = self.atlas.get_texture_view(texture_id) else {
            return Ok(());
        };
        pipeline.draw_textured(&self.context, &self.globals, &view, range)
    }
}

struct Targets {
    frames: Vec<Target>,
    depth_view: ID3D11DepthStencilView,
}

impl Targets {
    fn new(device: &ID3D11Device, mode: TargetMode, size: Size<DevicePixels>) -> Result<Self> {
        let (width, height) = (size.width.0 as u32, size.height.0 as u32);
        let shared = mode == TargetMode::Shared;
        let frames = (0..if shared { 2 } else { 1 })
            .map(|_| Target::new(device, width, height, shared))
            .collect::<Result<_>>()?;

        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_D32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let depth: ID3D11Texture2D = create("depth texture", |out| unsafe {
            device.CreateTexture2D(&desc, None, Some(out))
        })?;
        let depth_view = create("depth stencil view", |out| unsafe {
            device.CreateDepthStencilView(&depth, None, Some(out))
        })?;
        Ok(Self { frames, depth_view })
    }
}

struct Target {
    rtv: ID3D11RenderTargetView,
    srv: ID3D11ShaderResourceView,
    keyed_mutex: Option<IDXGIKeyedMutex>,
    shared_handle: usize,
}

impl Target {
    fn new(device: &ID3D11Device, width: u32, height: u32, shared: bool) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: RENDER_TARGET_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: if shared {
                D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0 as u32
            } else {
                0
            },
        };
        let texture: ID3D11Texture2D = create("overlay target", |out| unsafe {
            device.CreateTexture2D(&desc, None, Some(out))
        })?;
        let rtv = create("overlay render target view", |out| unsafe {
            device.CreateRenderTargetView(&texture, None, Some(out))
        })?;
        let srv = create("overlay shader resource view", |out| unsafe {
            device.CreateShaderResourceView(&texture, None, Some(out))
        })?;
        let (keyed_mutex, shared_handle) = if shared {
            let handle = unsafe { texture.cast::<IDXGIResource>()?.GetSharedHandle() }
                .context("getting the overlay's shared handle")?;
            let mutex = texture
                .cast()
                .context("querying the overlay's keyed mutex")?;
            (Some(mutex), handle.0 as usize)
        } else {
            (None, 0)
        };
        Ok(Self {
            rtv,
            srv,
            keyed_mutex,
            shared_handle,
        })
    }
}

struct ShaderBytecode {
    vertex: Vec<u8>,
    fragment: Vec<u8>,
}

impl ShaderBytecode {
    fn compile(module: &str) -> Result<Self> {
        Ok(Self {
            vertex: compile_shader(SHADERS, &format!("{module}_vertex"), "vs_4_1")?,
            fragment: compile_shader(SHADERS, &format!("{module}_fragment"), "ps_4_1")?,
        })
    }

    fn create(&self, device: &ID3D11Device) -> Result<(ID3D11VertexShader, ID3D11PixelShader)> {
        let vertex = create("vertex shader", |out| unsafe {
            device.CreateVertexShader(&self.vertex, None, Some(out))
        })?;
        let fragment = create("pixel shader", |out| unsafe {
            device.CreatePixelShader(&self.fragment, None, Some(out))
        })?;
        Ok((vertex, fragment))
    }
}

/// Holds bytecode for every pipeline so a device loss doesn't recompile.
struct Bytecode {
    quad: ShaderBytecode,
    opaque_quad: ShaderBytecode,
    shadow: ShaderBytecode,
    underline: ShaderBytecode,
    path_tile: ShaderBytecode,
    monochrome_sprite: ShaderBytecode,
    subpixel_sprite: ShaderBytecode,
    polychrome_sprite: ShaderBytecode,
}

impl Bytecode {
    fn compile() -> Result<Self> {
        Ok(Self {
            quad: ShaderBytecode::compile("quad")?,
            opaque_quad: ShaderBytecode::compile("opaque_quad")?,
            shadow: ShaderBytecode::compile("shadow")?,
            underline: ShaderBytecode::compile("underline")?,
            path_tile: ShaderBytecode::compile("path_tile")?,
            monochrome_sprite: ShaderBytecode::compile("monochrome_sprite")?,
            subpixel_sprite: ShaderBytecode::compile("subpixel_sprite")?,
            polychrome_sprite: ShaderBytecode::compile("polychrome_sprite")?,
        })
    }
}

struct Globals {
    global_params: ID3D11Buffer,
    batch_params: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    rasterizer: ID3D11RasterizerState,
}

impl Globals {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
            AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
            AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_ALWAYS,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: D3D11_FLOAT32_MAX,
        };
        let rasterizer_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: false.into(),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: true.into(),
            ScissorEnable: false.into(),
            MultisampleEnable: true.into(),
            AntialiasedLineEnable: false.into(),
        };
        Ok(Self {
            global_params: create_constant_buffer::<GlobalParams>(device)?,
            batch_params: create_constant_buffer::<BatchParams>(device)?,
            sampler: create("sampler state", |out| unsafe {
                device.CreateSamplerState(&sampler_desc, Some(out))
            })?,
            rasterizer: create("rasterizer state", |out| unsafe {
                device.CreateRasterizerState(&rasterizer_desc, Some(out))
            })?,
        })
    }
}

struct Pipelines {
    shadows: PipelineState<Shadow>,
    quads: PipelineState<Quad>,
    opaque_quads: OpaqueQuadPipeline,
    path_tiles: PipelineState<PathTile>,
    path_curves: StructuredBuffer<PathCurve>,
    path_paints: StructuredBuffer<PathPaint>,
    underlines: PipelineState<Underline>,
    mono_sprites: PipelineState<MonochromeSprite>,
    subpixel_sprites: PipelineState<SubpixelSprite>,
    poly_sprites: PipelineState<PolychromeSprite>,
}

impl Pipelines {
    fn new(device: &ID3D11Device, bytecode: &Bytecode) -> Result<Self> {
        let blend = create_blend_state(device)?;
        let depth_test = create_depth_stencil_state(device, D3D11_DEPTH_WRITE_MASK_ZERO)?;
        Ok(Self {
            shadows: PipelineState::new(
                device,
                "shadows",
                &bytecode.shadow,
                4,
                &blend,
                &depth_test,
            )?,
            quads: PipelineState::new(device, "quads", &bytecode.quad, 64, &blend, &depth_test)?,
            opaque_quads: OpaqueQuadPipeline::new(device, &bytecode.opaque_quad)?,
            path_tiles: PipelineState::new(
                device,
                "path_tiles",
                &bytecode.path_tile,
                64,
                &blend,
                &depth_test,
            )?,
            path_curves: StructuredBuffer::new(device, "path_curves", 256)?,
            path_paints: StructuredBuffer::new(device, "path_paints", 64)?,
            underlines: PipelineState::new(
                device,
                "underlines",
                &bytecode.underline,
                4,
                &blend,
                &depth_test,
            )?,
            mono_sprites: PipelineState::new(
                device,
                "monochrome_sprites",
                &bytecode.monochrome_sprite,
                512,
                &blend,
                &depth_test,
            )?,
            subpixel_sprites: PipelineState::new(
                device,
                "subpixel_sprites",
                &bytecode.subpixel_sprite,
                512,
                &create_blend_state_for_subpixel_rendering(device)?,
                &depth_test,
            )?,
            poly_sprites: PipelineState::new(
                device,
                "polychrome_sprites",
                &bytecode.polychrome_sprite,
                16,
                &blend,
                &depth_test,
            )?,
        })
    }
}

#[derive(Debug, Default)]
#[repr(C)]
struct GlobalParams {
    gamma_ratios: [f32; 4],
    viewport_size: [f32; 2],
    grayscale_enhanced_contrast: f32,
    subpixel_enhanced_contrast: f32,
    is_bgr: u32,
    depth_scale: f32,
    _pad: [u32; 2],
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C, align(16))]
struct BatchParams {
    start_index: u32,
    _padding: [u32; 3],
}

struct StructuredBuffer<T> {
    label: &'static str,
    buffer: ID3D11Buffer,
    capacity: usize,
    view: ID3D11ShaderResourceView,
    _marker: PhantomData<T>,
}

impl<T> StructuredBuffer<T> {
    fn new(device: &ID3D11Device, label: &'static str, capacity: usize) -> Result<Self> {
        let buffer = create_buffer(device, size_of::<T>(), capacity)?;
        let view = create_buffer_view(device, &buffer)?;
        Ok(Self {
            label,
            buffer,
            capacity,
            view,
            _marker: PhantomData,
        })
    }

    fn write(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        data: &[T],
    ) -> Result<()> {
        self.ensure_capacity(device, data.len())?;
        update_buffer(context, &self.buffer, data)
    }

    fn ensure_capacity(&mut self, device: &ID3D11Device, len: usize) -> Result<()> {
        if self.capacity >= len {
            return Ok(());
        }
        let element_size = size_of::<T>().max(1);
        let required_size = len.checked_mul(element_size);
        ensure!(
            required_size.is_some_and(|size| size <= MAX_INSTANCE_BUFFER_SIZE),
            "{} buffer needs {len} elements of {element_size} bytes, above the maximum of {MAX_INSTANCE_BUFFER_SIZE} bytes",
            self.label
        );
        let new_capacity = len
            .next_power_of_two()
            .min(MAX_INSTANCE_BUFFER_SIZE / element_size);
        log::debug!(
            "growing {} buffer from {} to {new_capacity}",
            self.label,
            self.capacity
        );
        self.buffer = create_buffer(device, size_of::<T>(), new_capacity)?;
        self.view = create_buffer_view(device, &self.buffer)?;
        self.capacity = new_capacity;
        Ok(())
    }
}

struct PipelineState<T> {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    instances: StructuredBuffer<T>,
    blend_state: ID3D11BlendState,
    depth_stencil_state: ID3D11DepthStencilState,
}

impl<T> PipelineState<T> {
    fn new(
        device: &ID3D11Device,
        label: &'static str,
        shader: &ShaderBytecode,
        capacity: usize,
        blend_state: &ID3D11BlendState,
        depth_stencil_state: &ID3D11DepthStencilState,
    ) -> Result<Self> {
        let (vertex, fragment) = shader.create(device)?;
        Ok(Self {
            vertex,
            fragment,
            instances: StructuredBuffer::new(device, label, capacity)?,
            blend_state: blend_state.clone(),
            depth_stencil_state: depth_stencil_state.clone(),
        })
    }

    fn upload(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        data: &[T],
    ) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        self.instances.write(device, context, data)
    }

    fn draw(
        &self,
        context: &ID3D11DeviceContext,
        globals: &Globals,
        range: Range<usize>,
    ) -> Result<()> {
        if range.is_empty() {
            return Ok(());
        }
        self.bind(context, globals, &range)?;
        unsafe { context.DrawInstanced(4, range.len() as u32, 0, 0) };
        Ok(())
    }

    fn draw_textured(
        &self,
        context: &ID3D11DeviceContext,
        globals: &Globals,
        texture: &ID3D11ShaderResourceView,
        range: Range<usize>,
    ) -> Result<()> {
        if range.is_empty() {
            return Ok(());
        }
        self.bind(context, globals, &range)?;
        let texture = [Some(texture.clone())];
        unsafe {
            context.PSSetSamplers(0, Some(&[Some(globals.sampler.clone())]));
            context.VSSetShaderResources(0, Some(&texture));
            context.PSSetShaderResources(0, Some(&texture));
            context.DrawInstanced(4, range.len() as u32, 0, 0);
        }
        Ok(())
    }

    fn bind(
        &self,
        context: &ID3D11DeviceContext,
        globals: &Globals,
        range: &Range<usize>,
    ) -> Result<()> {
        self.ensure_range(range.end)?;
        update_batch_start(context, &globals.batch_params, range.start as u32)?;
        set_pipeline_state(
            context,
            &self.instances.view,
            &self.vertex,
            &self.fragment,
            &self.blend_state,
            &self.depth_stencil_state,
        );
        Ok(())
    }

    fn ensure_range(&self, end: usize) -> Result<()> {
        ensure!(
            end <= self.instances.capacity,
            "DirectX instance range exceeds the {} buffer",
            self.instances.label
        );
        Ok(())
    }
}

/// Draws opaque rectangles ahead of everything else, writing depth so later passes skip them.
struct OpaqueQuadPipeline {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    blend_state: ID3D11BlendState,
    depth_stencil_state: ID3D11DepthStencilState,
}

impl OpaqueQuadPipeline {
    fn new(device: &ID3D11Device, shader: &ShaderBytecode) -> Result<Self> {
        let (vertex, fragment) = shader.create(device)?;
        Ok(Self {
            vertex,
            fragment,
            blend_state: create_opaque_blend_state(device)?,
            depth_stencil_state: create_depth_stencil_state(device, D3D11_DEPTH_WRITE_MASK_ALL)?,
        })
    }

    /// Draws every quad, last first. The vertex shader drops all but opaque rectangles.
    fn draw(
        &self,
        context: &ID3D11DeviceContext,
        quads: &PipelineState<Quad>,
        globals: &Globals,
        quad_count: u32,
    ) -> Result<()> {
        quads.ensure_range(quad_count as usize)?;
        // Front to back lets the depth test skip pixels a later quad already covers.
        update_batch_start(context, &globals.batch_params, quad_count - 1)?;
        set_pipeline_state(
            context,
            &quads.instances.view,
            &self.vertex,
            &self.fragment,
            &self.blend_state,
            &self.depth_stencil_state,
        );
        unsafe { context.DrawInstanced(4, quad_count, 0, 0) };
        Ok(())
    }
}

fn create_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = true.into();
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_SRC_ALPHA;
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    create("blend state", |out| unsafe {
        device.CreateBlendState(&desc, Some(out))
    })
}

fn create_opaque_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = false.into();
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_ZERO;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_ZERO;
    desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    create("opaque blend state", |out| unsafe {
        device.CreateBlendState(&desc, Some(out))
    })
}

fn create_blend_state_for_subpixel_rendering(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = true.into();
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_SRC1_COLOR;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC1_COLOR;
    // Subpixel text can't be meaningfully alpha-blended, so alpha is left alone.
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_ZERO;
    desc.RenderTarget[0].RenderTargetWriteMask =
        D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8 & !D3D11_COLOR_WRITE_ENABLE_ALPHA.0 as u8;
    create("subpixel blend state", |out| unsafe {
        device.CreateBlendState(&desc, Some(out))
    })
}

fn create_depth_stencil_state(
    device: &ID3D11Device,
    write_mask: D3D11_DEPTH_WRITE_MASK,
) -> Result<ID3D11DepthStencilState> {
    let stencil_op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: write_mask,
        DepthFunc: D3D11_COMPARISON_GREATER,
        StencilEnable: false.into(),
        StencilReadMask: D3D11_DEFAULT_STENCIL_READ_MASK as u8,
        StencilWriteMask: D3D11_DEFAULT_STENCIL_WRITE_MASK as u8,
        FrontFace: stencil_op,
        BackFace: stencil_op,
    };
    create("depth stencil state", |out| unsafe {
        device.CreateDepthStencilState(&desc, Some(out))
    })
}

fn create_constant_buffer<T>(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    const { assert!(size_of::<T>() != 0 && size_of::<T>().is_multiple_of(16)) };
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of::<T>() as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    create("constant buffer", |out| unsafe {
        device.CreateBuffer(&desc, None, Some(out))
    })
}

fn create_buffer(
    device: &ID3D11Device,
    element_size: usize,
    capacity: usize,
) -> Result<ID3D11Buffer> {
    let byte_width = element_size
        .checked_mul(capacity)
        .and_then(|size| u32::try_from(size).ok())
        .context("structured buffer size overflows u32")?;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: u32::try_from(element_size)
            .context("structured buffer stride overflows u32")?,
    };
    create("structured buffer", |out| unsafe {
        device.CreateBuffer(&desc, None, Some(out))
    })
}

fn create_buffer_view(
    device: &ID3D11Device,
    buffer: &ID3D11Buffer,
) -> Result<ID3D11ShaderResourceView> {
    create("structured buffer view", |out| unsafe {
        device.CreateShaderResourceView(buffer, None, Some(out))
    })
}

/// Copies `data` into a dynamic buffer; the caller makes sure it fits.
fn update_buffer<T>(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    data: &[T],
) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
            .context("mapping a dynamic buffer")?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast(), data.len());
        context.Unmap(buffer, 0);
    }
    Ok(())
}

fn update_batch_start(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    first_instance: u32,
) -> Result<()> {
    update_buffer(
        context,
        buffer,
        &[BatchParams {
            start_index: first_instance,
            _padding: [0; 3],
        }],
    )
}

fn set_pipeline_state(
    context: &ID3D11DeviceContext,
    instances: &ID3D11ShaderResourceView,
    vertex_shader: &ID3D11VertexShader,
    fragment_shader: &ID3D11PixelShader,
    blend_state: &ID3D11BlendState,
    depth_stencil_state: &ID3D11DepthStencilState,
) {
    let instances = [Some(instances.clone())];
    unsafe {
        context.VSSetShaderResources(1, Some(&instances));
        context.PSSetShaderResources(1, Some(&instances));
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        context.VSSetShader(vertex_shader, None);
        context.PSSetShader(fragment_shader, None);
        context.OMSetBlendState(blend_state, None, 0xFFFFFFFF);
        context.OMSetDepthStencilState(depth_stencil_state, 0);
    }
}
