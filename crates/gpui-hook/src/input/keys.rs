// Ported and modified from Zed's gpui_windows events and keyboard handling (Apache-2.0).

use gpui::{Capslock, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent, PlatformInput};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Window-thread keyboard state that turns key messages into GPUI input.
#[derive(Default)]
pub(crate) struct Keys {
    last_modifiers: Option<Modifiers>,
    last_capslock: Option<Capslock>,
    pending_surrogate: Option<u16>,
}

impl Keys {
    pub(crate) fn key_down(&mut self, wparam: WPARAM, lparam: LPARAM) -> Option<PlatformInput> {
        self.translate(wparam, lparam, |keystroke, prefer_character_input| {
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke,
                is_held: lparam.0 & (1 << 30) != 0,
                prefer_character_input,
            })
        })
    }

    pub(crate) fn key_up(&mut self, wparam: WPARAM, lparam: LPARAM) -> Option<PlatformInput> {
        self.translate(wparam, lparam, |keystroke, _| PlatformInput::KeyUp(KeyUpEvent { keystroke }))
    }

    /// Reads the modifiers fresh and remembers them, for after key-ups we never saw.
    pub(crate) fn resync(&mut self) -> PlatformInput {
        let modifiers = current_modifiers();
        let capslock = current_capslock();
        self.last_modifiers = Some(modifiers);
        self.last_capslock = Some(capslock);
        PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers, capslock })
    }

    /// Joins UTF-16 surrogate pairs from `WM_CHAR` and drops control characters.
    pub(crate) fn char(&mut self, wparam: WPARAM) -> Option<String> {
        let unit = wparam.0 as u16;
        match unit {
            0xD800..=0xDBFF => {
                self.pending_surrogate = Some(unit);
                None
            }
            0xDC00..=0xDFFF => {
                let high = self.pending_surrogate.take()?;
                String::from_utf16(&[high, unit]).ok()
            }
            _ => {
                self.pending_surrogate = None;
                char::from_u32(unit as u32).filter(|c| !c.is_control()).map(String::from)
            }
        }
    }

    fn translate(
        &mut self,
        wparam: WPARAM,
        lparam: LPARAM,
        make: impl FnOnce(Keystroke, bool) -> PlatformInput,
    ) -> Option<PlatformInput> {
        let vkey = VIRTUAL_KEY(wparam.0 as u16);
        let modifiers = current_modifiers();
        match vkey {
            VK_SHIFT | VK_CONTROL | VK_MENU | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN => {
                if self.last_modifiers == Some(modifiers) {
                    return None;
                }
                self.last_modifiers = Some(modifiers);
                Some(PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                    modifiers,
                    capslock: current_capslock(),
                }))
            }
            VK_PACKET => None,
            VK_CAPITAL => {
                let capslock = current_capslock();
                if self.last_capslock == Some(capslock) {
                    return None;
                }
                self.last_capslock = Some(capslock);
                Some(PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers, capslock }))
            }
            vkey => {
                let (keystroke, prefer_character_input) = parse_normal_key(vkey, lparam, modifiers)?;
                Some(make(keystroke, prefer_character_input))
            }
        }
    }
}

pub(crate) fn current_modifiers() -> Modifiers {
    Modifiers {
        control: is_pressed(VK_CONTROL),
        alt: is_pressed(VK_MENU),
        shift: is_pressed(VK_SHIFT),
        platform: is_pressed(VK_LWIN) || is_pressed(VK_RWIN),
        function: false,
    }
}

pub(crate) fn current_capslock() -> Capslock {
    Capslock {
        on: unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 != 0,
    }
}

fn is_pressed(vkey: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vkey.0 as i32) < 0 }
}

fn parse_normal_key(vkey: VIRTUAL_KEY, lparam: LPARAM, mut modifiers: Modifiers) -> Option<(Keystroke, bool)> {
    let scan_code = ((lparam.0 >> 16) & 0xFFFF) as u16;
    let (key_char, prefer_character_input) = process_key(vkey, scan_code);
    let key = immutable_key(vkey)
        .map(str::to_owned)
        .or_else(|| keystroke_key(vkey, (scan_code & 0xFF) as u32, &mut modifiers))?;
    Some((Keystroke { modifiers, key, key_char }, prefer_character_input))
}

fn immutable_key(vkey: VIRTUAL_KEY) -> Option<&'static str> {
    Some(match vkey {
        VK_SPACE => "space",
        VK_BACK => "backspace",
        VK_RETURN => "enter",
        VK_TAB => "tab",
        VK_UP => "up",
        VK_DOWN => "down",
        VK_RIGHT => "right",
        VK_LEFT => "left",
        VK_HOME => "home",
        VK_END => "end",
        VK_PRIOR => "pageup",
        VK_NEXT => "pagedown",
        VK_BROWSER_BACK => "back",
        VK_BROWSER_FORWARD => "forward",
        VK_ESCAPE => "escape",
        VK_INSERT => "insert",
        VK_DELETE => "delete",
        VK_APPS => "menu",
        VK_F1 => "f1",
        VK_F2 => "f2",
        VK_F3 => "f3",
        VK_F4 => "f4",
        VK_F5 => "f5",
        VK_F6 => "f6",
        VK_F7 => "f7",
        VK_F8 => "f8",
        VK_F9 => "f9",
        VK_F10 => "f10",
        VK_F11 => "f11",
        VK_F12 => "f12",
        VK_F13 => "f13",
        VK_F14 => "f14",
        VK_F15 => "f15",
        VK_F16 => "f16",
        VK_F17 => "f17",
        VK_F18 => "f18",
        VK_F19 => "f19",
        VK_F20 => "f20",
        VK_F21 => "f21",
        VK_F22 => "f22",
        VK_F23 => "f23",
        VK_F24 => "f24",
        _ => return None,
    })
}

fn keystroke_key(vkey: VIRTUAL_KEY, scan_code: u32, modifiers: &mut Modifiers) -> Option<String> {
    if modifiers.shift && has_shifted_form(vkey) {
        let shifted = key_char_for(vkey, scan_code, false, true, false);
        if shifted.is_some() {
            modifiers.shift = false;
        }
        return shifted;
    }
    let data = unsafe { MapVirtualKeyW(vkey.0 as u32, MAPVK_VK_TO_CHAR) };
    if data == 0 {
        return None;
    }
    // The high word is the dead key flag.
    let key = char::from_u32(data & 0xFFFF)?;
    Some(key.to_ascii_lowercase().to_string())
}

fn has_shifted_form(vkey: VIRTUAL_KEY) -> bool {
    matches!(
        vkey,
        VK_OEM_3
            | VK_OEM_MINUS
            | VK_OEM_PLUS
            | VK_OEM_4
            | VK_OEM_5
            | VK_OEM_6
            | VK_OEM_1
            | VK_OEM_7
            | VK_OEM_COMMA
            | VK_OEM_PERIOD
            | VK_OEM_2
            | VK_OEM_102
            | VK_OEM_8
            | VK_ABNT_C1
            | VK_0
            | VK_1
            | VK_2
            | VK_3
            | VK_4
            | VK_5
            | VK_6
            | VK_7
            | VK_8
            | VK_9
    )
}

fn key_char_for(vkey: VIRTUAL_KEY, scan_code: u32, control: bool, shift: bool, alt: bool) -> Option<String> {
    let mut state = [0u8; 256];
    for (on, key) in [(control, VK_CONTROL), (shift, VK_SHIFT), (alt, VK_MENU)] {
        if on {
            state[key.0 as usize] = 0x80;
        }
    }
    let mut buffer = [0u16; 8];
    // Flag 0x4 keeps ToUnicode from touching the thread's dead key state.
    let len = unsafe { ToUnicode(vkey.0 as u32, scan_code, Some(&state), &mut buffer, 0x5) };
    match len {
        len if len > 0 => String::from_utf16(&buffer[..len as usize])
            .ok()
            .filter(|text| text.chars().next().is_some_and(|c| !c.is_control())),
        len if len < 0 => String::from_utf16(&buffer[..len.unsigned_abs() as usize]).ok(),
        _ => None,
    }
}

fn process_key(vkey: VIRTUAL_KEY, scan_code: u16) -> (Option<String>, bool) {
    let mut state = [0u8; 256];
    if unsafe { GetKeyboardState(&mut state) }.is_err() {
        return (None, false);
    }

    let mut buffer = [0u16; 8];
    let len = unsafe { ToUnicode(vkey.0 as u32, scan_code as u32, Some(&state), &mut buffer, 0x4) };
    if len == 0 {
        return (None, false);
    }
    let typed = &buffer[..len.unsigned_abs() as usize];
    let key_char = String::from_utf16(typed)
        .ok()
        .filter(|text| text.chars().next().is_some_and(|c| !c.is_control()));
    if len < 0 {
        return (key_char, true);
    }
    if key_char.is_none() {
        return (None, false);
    }

    let held = |key: VIRTUAL_KEY| state[key.0 as usize] & 0x80 != 0;
    if !(held(VK_CONTROL) || held(VK_MENU) || held(VK_LWIN) || held(VK_RWIN)) {
        return (key_char, false);
    }

    let mut bare = state;
    for key in [VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN] {
        bare[key.0 as usize] = 0;
    }
    let mut bare_buffer = [0u16; 8];
    let bare_len = unsafe { ToUnicode(vkey.0 as u32, scan_code as u32, Some(&bare), &mut bare_buffer, 0x4) };
    let bare_typed = &bare_buffer[..bare_len.unsigned_abs() as usize];
    (key_char, len != bare_len || typed != bare_typed)
}
