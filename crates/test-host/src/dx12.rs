use std::mem::ManuallyDrop;

use anyhow::{Context, Result};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::Interface;

use crate::host::{Renderer, SQUARE_COLOR};

const BUFFERS: u32 = 3;

pub struct Dx12 {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    swap_chain: IDXGISwapChain3,
    rtv_heap: ID3D12DescriptorHeap,
    rtv_size: usize,
    buffers: Vec<ID3D12Resource>,
    allocators: Vec<ID3D12CommandAllocator>,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    fence_value: u64,
    fence_event: HANDLE,
    sync: u32,
}

impl Dx12 {
    pub fn new(hwnd: HWND, width: u32, height: u32, sync: u32) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory4 =
                CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).context("CreateDXGIFactory2")?;
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device).context("D3D12CreateDevice")?;
            let device = device.context("D3D12CreateDevice returned no device")?;

            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .context("CreateCommandQueue")?;

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: BUFFERS,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let swap_chain: IDXGISwapChain3 = factory
                .CreateSwapChainForHwnd(&queue, hwnd, &desc, None, None)
                .context("CreateSwapChainForHwnd")?
                .cast()
                .context("IDXGISwapChain3")?;

            let rtv_heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: BUFFERS,
                    ..Default::default()
                })
                .context("CreateDescriptorHeap")?;
            let rtv_size = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;

            let allocators = (0..BUFFERS)
                .map(|_| device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT))
                .collect::<windows::core::Result<Vec<ID3D12CommandAllocator>>>()
                .context("CreateCommandAllocator")?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocators[0], None)
                .context("CreateCommandList")?;
            list.Close().context("ID3D12GraphicsCommandList::Close")?;

            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).context("CreateFence")?;
            let fence_event = CreateEventW(None, false, false, None).context("CreateEventW")?;

            let mut dx = Self {
                device,
                queue,
                swap_chain,
                rtv_heap,
                rtv_size,
                buffers: Vec::new(),
                allocators,
                list,
                fence,
                fence_value: 0,
                fence_event,
                sync,
            };
            dx.create_rtvs()?;
            Ok(dx)
        }
    }

    fn rtv(&self, index: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        let start = unsafe { self.rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.ptr + index * self.rtv_size }
    }

    fn create_rtvs(&mut self) -> Result<()> {
        for i in 0..BUFFERS {
            let buffer: ID3D12Resource = unsafe { self.swap_chain.GetBuffer(i) }.context("GetBuffer")?;
            unsafe { self.device.CreateRenderTargetView(&buffer, None, self.rtv(i as usize)) };
            self.buffers.push(buffer);
        }
        Ok(())
    }

    fn wait_for_gpu(&mut self) -> Result<()> {
        self.fence_value += 1;
        unsafe {
            self.queue.Signal(&self.fence, self.fence_value).context("ID3D12CommandQueue::Signal")?;
            if self.fence.GetCompletedValue() < self.fence_value {
                self.fence
                    .SetEventOnCompletion(self.fence_value, self.fence_event)
                    .context("SetEventOnCompletion")?;
                WaitForSingleObject(self.fence_event, INFINITE);
            }
        }
        Ok(())
    }

    fn record(&self, index: usize, background: [f32; 4], square: RECT) -> Result<()> {
        let buffer = &self.buffers[index];
        let rtv = self.rtv(index);
        unsafe {
            self.allocators[index].Reset().context("ID3D12CommandAllocator::Reset")?;
            self.list.Reset(&self.allocators[index], None).context("ID3D12GraphicsCommandList::Reset")?;
            transition(&self.list, buffer, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
            self.list.ClearRenderTargetView(rtv, &background, None);
            self.list.ClearRenderTargetView(rtv, &SQUARE_COLOR, Some(&[square]));
            transition(&self.list, buffer, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
            self.list.Close().context("ID3D12GraphicsCommandList::Close")?;
        }
        Ok(())
    }
}

fn transition(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // Borrowed without AddRef; the barrier never drops it.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    unsafe { list.ResourceBarrier(&[barrier]) };
}

impl Renderer for Dx12 {
    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.wait_for_gpu()?;
        self.buffers.clear();
        unsafe {
            self.swap_chain
                .ResizeBuffers(BUFFERS, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))
                .context("ResizeBuffers")?;
        }
        self.create_rtvs()
    }

    fn frame(&mut self, background: [f32; 4], square: RECT) -> Result<()> {
        let index = unsafe { self.swap_chain.GetCurrentBackBufferIndex() } as usize;
        self.record(index, background, square)?;
        unsafe {
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.swap_chain.Present(self.sync, DXGI_PRESENT(0)).ok().context("Present")?;
        }
        self.wait_for_gpu()
    }
}

impl Drop for Dx12 {
    fn drop(&mut self) {
        let _ = self.wait_for_gpu();
        unsafe {
            let _ = CloseHandle(self.fence_event);
        }
    }
}
