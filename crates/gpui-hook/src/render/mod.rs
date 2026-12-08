#![allow(dead_code, unused_imports)]

mod atlas;
mod composite;
mod renderer;
mod state;

pub(crate) use composite::{Compositor, SharedTextureCache};
pub(crate) use renderer::{OverlayRenderer, SharedFrame, TargetMode};
pub(crate) use state::IsolatedState;

use anyhow::{Context as _, Result, bail};
use windows::{
    Win32::{
        Foundation::{WAIT_ABANDONED, WAIT_TIMEOUT},
        Graphics::{
            Direct3D::{
                Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
                ID3DBlob, ID3DInclude,
            },
            Dxgi::IDXGIKeyedMutex,
        },
    },
    core::{Interface, PCSTR},
};

/// Runs a COM create call that fills an out-param and turns a null result into an error.
fn create<T>(what: &str, f: impl FnOnce(&mut Option<T>) -> windows::core::Result<()>) -> Result<T> {
    let mut out = None;
    f(&mut out).with_context(|| format!("creating {what}"))?;
    out.with_context(|| format!("creating {what} returned null"))
}

/// Runs its closure on drop, so cleanup still happens when the work before it panics.
pub(crate) struct Defer<F: FnOnce()>(Option<F>);

pub(crate) fn defer<F: FnOnce()>(f: F) -> Defer<F> {
    Defer(Some(f))
}

impl<F: FnOnce()> Drop for Defer<F> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

/// Acquires key 0 of a keyed mutex, returning false on timeout.
fn acquire_sync(mutex: &IDXGIKeyedMutex, timeout_ms: u32) -> Result<bool> {
    // The generated wrapper reads WAIT_TIMEOUT and WAIT_ABANDONED as success.
    let hr = unsafe { (Interface::vtable(mutex).AcquireSync)(mutex.as_raw(), 0, timeout_ms) };
    match hr.0 as u32 {
        code if code == WAIT_TIMEOUT.0 => Ok(false),
        code if code == WAIT_ABANDONED.0 => bail!("keyed mutex abandoned by the other device"),
        _ => hr
            .ok()
            .context("IDXGIKeyedMutex::AcquireSync")
            .map(|()| true),
    }
}

/// Compiles one HLSL entry point from memory, since the build host has no fxc.
fn compile_shader(source: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    let entry_c = format!("{entry}\0");
    let target_c = format!("{target}\0");
    let mut code = None;
    let mut errors = None;
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            PCSTR::from_raw(entry_c.as_ptr()),
            PCSTR::from_raw(target_c.as_ptr()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(err) = result {
        let log = errors
            .map(|blob| String::from_utf8_lossy(blob_bytes(&blob)).into_owned())
            .unwrap_or_default();
        bail!("compiling {entry} ({target}) failed: {err}\n{log}");
    }
    let code = code.context("D3DCompile returned no bytecode")?;
    Ok(blob_bytes(&code).to_vec())
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: the blob owns GetBufferSize bytes at GetBufferPointer for its lifetime.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}
