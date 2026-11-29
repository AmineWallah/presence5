//! A few values in the current user's registry (Windows only): the startup
//! entry, and the earlier app's settings.

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A text or number value, as text.
pub fn read(key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    unsafe {
        let mut size: u32 = 0;
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size)
            == ERROR_SUCCESS
        {
            let mut buf = vec![0u16; (size as usize / 2).max(1)];
            if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
                == ERROR_SUCCESS
            {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                return Some(String::from_utf16_lossy(&buf[..len]));
            }
        }
        let mut n: u32 = 0;
        let mut size: u32 = 4;
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut n as *mut u32).cast(), &mut size)
            == ERROR_SUCCESS
        {
            return Some(n.to_string());
        }
    }
    None
}

pub fn write(key: &str, name: &str, value: &str) -> Result<(), String> {
    let (key, name, value) = (wide(key), wide(name), wide(value));
    let status = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32)
    };
    if status == ERROR_SUCCESS { Ok(()) } else { Err(format!("Windows error {status}")) }
}

pub fn delete(key: &str, name: &str) -> Result<(), String> {
    let (key, name) = (wide(key), wide(name));
    let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
    // 2 = not there: nothing to delete.
    if status == ERROR_SUCCESS || status == 2 { Ok(()) } else { Err(format!("Windows error {status}")) }
}
