use std::ffi::c_void;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::GetFullPathNameW;
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx};
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, Owned, s, w};

const USAGE: &str = "usage: injector <pid | process.exe> <dll path> [--wait <seconds>]";

pub fn run() -> Result<()> {
    let mut positional = Vec::new();
    let mut wait = 0u64;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--wait" {
            wait = args.next().context(USAGE)?.parse().context("--wait wants seconds")?;
        } else {
            positional.push(arg);
        }
    }
    let [target, dll] = positional.as_slice() else { bail!(USAGE) };

    let dll = full_path(dll)?;
    if !Path::new(&dll).is_file() {
        bail!("DLL not found: {dll}");
    }
    let pid = find_process(target, Duration::from_secs(wait))?;
    println!("injecting {dll} into pid {pid}");
    let module = inject(pid, &dll)?;
    println!("LoadLibraryW returned {module:#x} (low 32 bits of the HMODULE)");
    Ok(())
}

/// Maps a windows-rs error to "step failed: Win32 error N (message)".
fn win32(step: &str) -> impl FnOnce(windows::core::Error) -> anyhow::Error + '_ {
    move |e| {
        let code = e.code().0 as u32;
        if code >> 16 == 0x8007 {
            anyhow!("{step} failed: Win32 error {} ({})", code & 0xffff, e.message())
        } else {
            anyhow!("{step} failed: HRESULT {code:#010x} ({})", e.message())
        }
    }
}

fn full_path(path: &str) -> Result<String> {
    let path = HSTRING::from(path);
    let mut buf = vec![0u16; 1024];
    loop {
        let len = unsafe { GetFullPathNameW(&path, Some(&mut buf), None) } as usize;
        if len == 0 {
            return Err(win32("GetFullPathNameW")(windows::core::Error::from_thread()));
        }
        if len < buf.len() {
            return Ok(String::from_utf16_lossy(&buf[..len]));
        }
        buf.resize(len, 0);
    }
}

fn find_process(target: &str, wait: Duration) -> Result<u32> {
    if let Ok(pid) = target.parse() {
        return Ok(pid);
    }
    let deadline = Instant::now() + wait;
    loop {
        let matches = processes_named(target)?;
        if let Some(&pid) = matches.last() {
            if matches.len() > 1 {
                println!("{} processes named {target} ({matches:?}), picking the last: {pid}", matches.len());
            }
            return Ok(pid);
        }
        if Instant::now() >= deadline {
            bail!("no process named {target}");
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn processes_named(name: &str) -> Result<Vec<u32>> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(win32("CreateToolhelp32Snapshot"))?;
    let snapshot = unsafe { Owned::new(snapshot) };
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut pids = Vec::new();
    let mut more = unsafe { Process32FirstW(*snapshot, &mut entry) }.is_ok();
    while more {
        let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
        if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case(name) {
            pids.push(entry.th32ProcessID);
        }
        more = unsafe { Process32NextW(*snapshot, &mut entry) }.is_ok();
    }
    Ok(pids)
}

/// Frees the remote path buffer on every exit path.
struct RemoteAlloc(HANDLE, *mut c_void);

impl Drop for RemoteAlloc {
    fn drop(&mut self) {
        if let Err(e) = unsafe { VirtualFreeEx(self.0, self.1, 0, MEM_RELEASE) } {
            eprintln!("{:#}", win32("VirtualFreeEx")(e));
        }
    }
}

fn inject(pid: u32, dll: &str) -> Result<u32> {
    let access = PROCESS_CREATE_THREAD
        | PROCESS_QUERY_INFORMATION
        | PROCESS_VM_OPERATION
        | PROCESS_VM_WRITE
        | PROCESS_VM_READ;
    let process = unsafe { OpenProcess(access, false, pid) }.map_err(win32("OpenProcess"))?;
    let process = unsafe { Owned::new(process) };

    let path: Vec<u16> = dll.encode_utf16().chain([0]).collect();
    let size = path.len() * 2;
    let remote = unsafe { VirtualAllocEx(*process, None, size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
    if remote.is_null() {
        return Err(win32("VirtualAllocEx")(windows::core::Error::from_thread()));
    }
    let remote = RemoteAlloc(*process, remote);
    unsafe { WriteProcessMemory(*process, remote.1, path.as_ptr().cast(), size, None) }
        .map_err(win32("WriteProcessMemory"))?;

    // kernel32 sits at the same address in every process of a boot session.
    let kernel32 = unsafe { GetModuleHandleW(w!("kernel32.dll")) }.map_err(win32("GetModuleHandleW"))?;
    let load_library = unsafe { GetProcAddress(kernel32, s!("LoadLibraryW")) }
        .ok_or_else(|| win32("GetProcAddress")(windows::core::Error::from_thread()))?;
    let start: LPTHREAD_START_ROUTINE = unsafe { std::mem::transmute(load_library) };

    let thread = unsafe { CreateRemoteThread(*process, None, 0, start, Some(remote.1), 0, None) }
        .map_err(win32("CreateRemoteThread"))?;
    let thread = unsafe { Owned::new(thread) };
    if unsafe { WaitForSingleObject(*thread, INFINITE) } != WAIT_OBJECT_0 {
        return Err(win32("WaitForSingleObject")(windows::core::Error::from_thread()));
    }
    let mut code = 0u32;
    unsafe { GetExitCodeThread(*thread, &mut code) }.map_err(win32("GetExitCodeThread"))?;
    if code == 0 {
        bail!("LoadLibraryW failed in the target (thread exit code 0); check the DLL's architecture and dependencies");
    }
    Ok(code)
}
