use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE,
};
use windows::core::HSTRING;

/// `poke <exact window title> <step>...`, steps: move:x,y click:x,y key:vk text:abc sleep:ms.
pub fn run(args: &[String]) -> Result<()> {
    let [title, steps @ ..] = args else { bail!("usage: test-host poke <window title> <step>...") };
    let hwnd = unsafe { FindWindowW(None, &HSTRING::from(title.as_str())) }
        .with_context(|| format!("no window titled {title:?}"))?;
    for step in steps {
        let (verb, arg) = step.split_once(':').with_context(|| format!("bad step {step:?}"))?;
        match verb {
            "move" => post(hwnd, WM_MOUSEMOVE, 0, point(arg)?)?,
            "click" => {
                let at = point(arg)?;
                post(hwnd, WM_MOUSEMOVE, 0, at)?;
                post(hwnd, WM_LBUTTONDOWN, 1, at)?;
                std::thread::sleep(Duration::from_millis(50));
                post(hwnd, WM_LBUTTONUP, 0, at)?;
            }
            "key" => {
                let vk: u32 = match arg.strip_prefix("0x") {
                    Some(hex) => u32::from_str_radix(hex, 16)?,
                    None => arg.parse()?,
                };
                let scan = (unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) } as isize) << 16;
                post(hwnd, WM_KEYDOWN, vk as usize, scan | 1)?;
                post(hwnd, WM_KEYUP, vk as usize, scan | 1 | 0xC000_0000)?;
            }
            "text" => {
                for unit in arg.encode_utf16() {
                    post(hwnd, WM_CHAR, unit as usize, 1)?;
                }
            }
            "sleep" => std::thread::sleep(Duration::from_millis(arg.parse()?)),
            _ => bail!("unknown step {step:?}"),
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Ok(())
}

fn point(arg: &str) -> Result<isize> {
    let (x, y) = arg.split_once(',').context("expected x,y")?;
    Ok((y.parse::<isize>()? << 16) | (x.parse::<isize>()? & 0xFFFF))
}

fn post(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> Result<()> {
    unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(lparam)) }?;
    Ok(())
}
