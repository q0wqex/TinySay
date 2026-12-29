use std::iter::once;

use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "TinySay";

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(once(0)).collect()
}

pub fn format_autostart_command(exe_path: &str) -> String {
    format!("\"{exe_path}\" --autostart")
}

pub fn is_enabled() -> bool {
    let subkey_w = to_wide(RUN_SUBKEY);
    let value_w = to_wide(VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        ) != 0
        {
            return false;
        }
        let mut cb_data = 0u32;
        let status = RegQueryValueExW(
            hkey,
            value_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut cb_data,
        );
        RegCloseKey(hkey);
        status == 0
    }
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let subkey_w = to_wide(RUN_SUBKEY);
    let value_w = to_wide(VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();
    unsafe {
        let open_status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        );
        if open_status != 0 {
            return Err(format!("open autostart key: Win32 error {open_status}"));
        }

        let res = if enabled {
            match std::env::current_exe() {
                Ok(exe) => {
                    let cmd = format_autostart_command(&exe.to_string_lossy());
                    let data = to_wide(&cmd);
                    let bytes = (data.len() * std::mem::size_of::<u16>()) as u32;
                    let st = RegSetValueExW(
                        hkey,
                        value_w.as_ptr(),
                        0,
                        REG_SZ,
                        data.as_ptr() as *const u8,
                        bytes,
                    );
                    if st == 0 {
                        Ok(())
                    } else {
                        Err(format!("set autostart value: Win32 error {st}"))
                    }
                }
                Err(e) => Err(format!("resolve executable path: {e}")),
            }
        } else {
            let st = RegDeleteValueW(hkey, value_w.as_ptr());
            if st == 0 || st == 2 {
                Ok(())
            } else {
                Err(format!("delete autostart value: Win32 error {st}"))
            }
        };

        RegCloseKey(hkey);
        res
    }
}
