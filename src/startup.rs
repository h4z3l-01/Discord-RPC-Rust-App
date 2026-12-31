use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{
            HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
            RegSetKeyValueW,
        },
    },
    core::{PCWSTR, w},
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("AppPresence");

fn command(exe: &Path) -> Vec<u16> {
    "\"".encode_utf16()
        .chain(exe.as_os_str().encode_wide())
        .chain("\" --startup\0".encode_utf16())
        .collect()
}

pub fn enabled() -> io::Result<bool> {
    let mut value = [0u16; 1024];
    let mut bytes = size_of_val(&value) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(false);
    }
    status.ok().map_err(io::Error::other)?;
    Ok(value[..bytes as usize / 2] == command(&std::env::current_exe()?))
}

pub fn set(enabled: bool) -> io::Result<()> {
    let status = if enabled {
        let value = command(&std::env::current_exe()?);
        if value.len() > 261 {
            return Err(io::Error::other(
                "Move AppPresence to a shorter path to start with Windows.",
            ));
        }
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                size_of_val(value.as_slice()) as u32,
            )
        }
    } else {
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) };
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        result
    };
    status.ok().map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_quotes_paths_and_requests_tray_mode() {
        let exe = Path::new(r"C:\My Apps\猫\AppPresence.exe");
        assert_eq!(
            String::from_utf16(&command(exe)).unwrap(),
            "\"C:\\My Apps\\猫\\AppPresence.exe\" --startup\0"
        );
    }
}
