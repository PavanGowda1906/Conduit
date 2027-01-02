//! What is plugged into this PC's USB ports now, as Windows knows it. Asks Windows only, never a device.

/// The last part of "USB\VID_18D1&PID_4EE7\SERIAL". The parts of one device ("...&MI_01\7&1a2b&0&0001") and devices without
/// a serial number have a made-up one there, with an `&`.
#[cfg(any(windows, test))]
fn serial_of(instance: &str) -> Option<&str> {
    let mut parts = instance.split('\\');
    let (bus, device, serial) = (parts.next()?, parts.next()?, parts.next()?);
    let ours = bus.eq_ignore_ascii_case("USB") && device.to_ascii_uppercase().starts_with("VID_") && parts.next().is_none();
    (ours && !serial.is_empty() && !serial.contains('&')).then_some(serial)
}

/// Whether a USB device with exactly this serial number is plugged in. `false` also when Windows does not say.
pub fn has_serial(serial: &str) -> bool {
    #[cfg(windows)]
    return present().iter().any(|i| serial_of(i) == Some(serial));
    #[cfg(not(windows))]
    {
        let _ = serial;
        false
    }
}

#[cfg(windows)]
fn present() -> Vec<String> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT, CR_SUCCESS,
    };
    let bus = crate::proc::wide("USB");
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut len = 0;
    // SAFETY: `bus` ends in 0; Windows gets the buffer's length in UTF-16 units and fails when it is too small by then.
    let list = unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut len, bus.as_ptr(), flags) != CR_SUCCESS {
            return Vec::new();
        }
        let mut list = vec![0u16; len as usize];
        if CM_Get_Device_ID_ListW(bus.as_ptr(), list.as_mut_ptr(), len, flags) != CR_SUCCESS {
            return Vec::new();
        }
        list
    };
    list.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_serial_number_counts() {
        assert_eq!(serial_of(r"USB\VID_22D9&PID_2769\TESTSERIAL00001"), Some("TESTSERIAL00001"));
        for other in [r"USB\VID_22D9&PID_2769&MI_01\7&1A2B3C&0&0001", r"USB\VID_0000&PID_0001\5&1234&0&3", r"USB\ROOT_HUB30\4&1&0&0", r"HID\VID_1&PID_2\X", r"USB\VID_1&PID_2", r"USB\VID_1&PID_2\", ""] {
            assert_eq!(serial_of(other), None, "{other}");
        }
    }

    #[test]
    fn a_serial_that_is_not_plugged_in_is_refused() {
        assert!(!has_serial("TESTSERIAL00001") && !has_serial(""));
    }
}
