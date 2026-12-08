use anyhow::{Context as _, Result};
use windows::{
    Win32::Graphics::Direct3D11::{
        D3D11_1_CREATE_DEVICE_CONTEXT_STATE_SINGLETHREADED, D3D11_CREATE_DEVICE_SINGLETHREADED,
        D3D11_SDK_VERSION, ID3D11Device, ID3D11Device1, ID3D11DeviceContext, ID3D11DeviceContext1,
        ID3DDeviceContextState,
    },
    core::Interface,
};

use super::{create, defer};

/// Wraps ID3DDeviceContextState so our draws never disturb the host's pipeline state.
pub(crate) struct IsolatedState {
    state: ID3DDeviceContextState,
}

impl IsolatedState {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let device1: ID3D11Device1 = device.cast().context("device lacks ID3D11Device1")?;
        let feature_level = unsafe { device.GetFeatureLevel() };
        // A single-threaded device only accepts single-threaded state objects.
        let flags =
            if unsafe { device.GetCreationFlags() } & D3D11_CREATE_DEVICE_SINGLETHREADED.0 != 0 {
                D3D11_1_CREATE_DEVICE_CONTEXT_STATE_SINGLETHREADED.0 as u32
            } else {
                0
            };
        let state = create("device context state", |out| unsafe {
            device1.CreateDeviceContextState(
                flags,
                &[feature_level],
                D3D11_SDK_VERSION,
                &ID3D11Device1::IID,
                None,
                Some(out),
            )
        })?;
        Ok(Self { state })
    }

    /// Swaps our state in, runs `f`, then swaps the host's state back.
    pub(crate) fn run<R>(&self, context: &ID3D11DeviceContext, f: impl FnOnce() -> R) -> R {
        let Ok(context1) = context.cast::<ID3D11DeviceContext1>() else {
            log::warn!("context lacks ID3D11DeviceContext1, drawing without isolation");
            return f();
        };
        let mut previous = None;
        unsafe { context1.SwapDeviceContextState(&self.state, Some(&mut previous)) };
        let _restore = defer(|| unsafe { context1.SwapDeviceContextState(previous.as_ref(), None) });
        f()
    }
}
