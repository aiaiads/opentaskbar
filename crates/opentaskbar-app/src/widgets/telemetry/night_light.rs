// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::widgets::telemetry::*;

pub const NIGHT_LIGHT_REG_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";

pub const NL_ENVELOPE_PREFIX: [u8; 10] = [0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 6];
pub const NL_PAYLOAD_PREFIX: [u8; 3] = [0x2A, 0x2B, 0x0E];
pub const NL_BOND_HEADER: [u8; 4] = [0x43, 0x42, 1, 0];
pub const NL_EMPTY_ENVELOPE: [u8; 13] = [0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 0x2A, 0, 0, 0];
pub const NL_STORE_HEADER_SIZE: usize = 16;

#[derive(Clone, Copy, Debug)]
pub struct NightLightState {
    pub(crate) on: bool,
    pub(crate) usable: bool,
    pub(crate) modified: u64,
    pub(crate) explicit_usable: bool,
    pub(crate) header_size: usize,
}

/// Reads one CompactBinary CloudStore record exactly like `NightLightControl.TryRead`,
/// including the optional `ExplicitUsable` flag.
pub fn decode_night_light_state(data: &[u8]) -> Option<NightLightState> {
    let header_size = if data.len() >= NL_STORE_HEADER_SIZE && data.starts_with(&[2, 0, 0, 0]) {
        NL_STORE_HEADER_SIZE
    } else {
        0
    };
    let mut envelope = &data[header_size..];
    if envelope == NL_EMPTY_ENVELOPE {
        return Some(NightLightState {
            on: false,
            usable: true,
            modified: 0,
            explicit_usable: false,
            header_size,
        });
    }
    envelope = envelope.strip_prefix(&NL_ENVELOPE_PREFIX)?;
    let (modified, rest) = read_varint(envelope)?;
    if modified > i64::MAX as u64 - 2 {
        return None;
    }
    let payload_section = rest.strip_prefix(&NL_PAYLOAD_PREFIX)?;
    let (length, body_with_tail) = read_varint(payload_section)?;
    if body_with_tail.len() < 3 || length != (body_with_tail.len() - 3) as u64 {
        return None;
    }
    let (payload, tail) = body_with_tail.split_at(body_with_tail.len() - 3);
    if tail != [0, 0, 0] {
        return None;
    }
    let mut rest = payload.strip_prefix(&NL_BOND_HEADER)?;
    let on = rest.starts_with(&[0x10, 0]);
    if on {
        rest = &rest[2..];
    }
    if rest.starts_with(&[0xD0, 0x0A]) {
        let (_, next) = read_varint(&rest[2..])?;
        rest = next;
    }
    if rest.starts_with(&[0xC6, 0x14]) {
        let (_, next) = read_varint(&rest[2..])?;
        rest = next;
    }
    let explicit_usable = rest.starts_with(&[0xC2, 0x1E]);
    let mut usable = true;
    if explicit_usable {
        rest = &rest[2..];
        usable = match rest.first() {
            Some(0) => false,
            Some(1) => true,
            _ => return None,
        };
        rest = &rest[1..];
    }
    if rest != [0] {
        return None;
    }
    Some(NightLightState {
        on,
        usable,
        modified,
        explicit_usable,
        header_size,
    })
}

pub fn read_varint(data: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    for (i, &byte) in data.iter().take(10).enumerate() {
        value |= u64::from(byte & 0x7f) << (i * 7);
        if byte & 0x80 == 0 {
            return Some((value, &data[i + 1..]));
        }
    }
    None
}

pub fn decode_night_light_on(data: &[u8]) -> Option<bool> {
    decode_night_light_state(data)
        .filter(|state| state.usable)
        .map(|state| state.on)
}

pub fn read_night_light() -> Option<bool> {
    let subkey: Vec<u16> = NIGHT_LIGHT_REG_PATH.encode_utf16().chain(Some(0)).collect();
    let val_name: Vec<u16> = "Data\0".encode_utf16().collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let mut ty: u32 = 0;
        let mut len: u32 = 0;
        let mut result = None;
        if RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut len,
        ) == 0
            && ty == REG_BINARY
            && len > 0
            && len <= 4096
        {
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr(),
                &mut len,
            ) == 0
            {
                result = decode_night_light_on(&buf[..len as usize]);
            }
        }
        let _ = RegCloseKey(hkey);
        result
    }
}

pub fn toggle_night_light() -> bool {
    let Some(cur) = read_night_light() else {
        return false;
    };
    let target_on = !cur;
    let subkey: Vec<u16> = NIGHT_LIGHT_REG_PATH.encode_utf16().chain(Some(0)).collect();
    let val_name: Vec<u16> = "Data\0".encode_utf16().collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_READ | KEY_SET_VALUE,
            &mut hkey,
        ) != 0
        {
            return false;
        }
        let mut ty: u32 = 0;
        let mut len: u32 = 0;
        let mut ok = false;
        if RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut len,
        ) == 0
            && ty == REG_BINARY
            && (20..=4096).contains(&len)
        {
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr(),
                &mut len,
            ) == 0
            {
                buf.truncate(len as usize);
                if let Some(encoded) = encode_night_light_toggle(&buf, target_on) {
                    ok = RegSetValueExW(
                        hkey,
                        val_name.as_ptr(),
                        0,
                        REG_BINARY,
                        encoded.as_ptr(),
                        encoded.len() as u32,
                    ) == 0;
                }
            }
        }
        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn write_varint(out: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7f) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

pub fn encode_night_light_toggle(orig: &[u8], on: bool) -> Option<Vec<u8>> {
    let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let state = decode_night_light_state(orig);
    let header_size = state.map_or_else(
        || {
            if orig.len() >= NL_STORE_HEADER_SIZE && orig.starts_with(&[2, 0, 0, 0]) {
                NL_STORE_HEADER_SIZE
            } else {
                0
            }
        },
        |s| s.header_size,
    );
    // Monotonic: CloudStore ignores a timestamp that is not newer than the last write.
    let modified = now_secs.max(state.map_or(0, |s| s.modified.saturating_add(2)));
    let filetime = (modified + 11_644_473_600) * 10_000_000;
    let mut payload = Vec::with_capacity(32);
    payload.extend_from_slice(&NL_BOND_HEADER);
    if on {
        payload.extend_from_slice(&[0x10, 0]);
    }
    payload.extend_from_slice(&[0xD0, 0x0A, 2, 0xC6, 0x14]);
    write_varint(&mut payload, filetime);
    if state.is_some_and(|s| s.explicit_usable) {
        payload.extend_from_slice(&[0xC2, 0x1E, 1]);
    }
    payload.push(0);

    let mut out = Vec::with_capacity(orig.len() + 16);
    if header_size > 0 {
        out.extend_from_slice(&orig[..header_size]);
    }
    out.extend_from_slice(&NL_ENVELOPE_PREFIX);
    write_varint(&mut out, modified);
    out.extend_from_slice(&NL_PAYLOAD_PREFIX);
    write_varint(&mut out, payload.len() as u64);
    out.extend_from_slice(&payload);
    out.extend_from_slice(&[0, 0, 0]);
    Some(out)
}
