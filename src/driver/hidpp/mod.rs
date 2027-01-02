pub mod features;
pub mod profile;
pub mod receiver;

use crate::error::{hidpp_error_message, MouseError, Result};
use hidapi::{HidApi, HidDevice};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Logitech USB Vendor ID.
pub const LOGITECH_VID: u16 = 0x046d;
/// HID++ Vendor-Defined Usage Page confirmed from G203 `hidraw3` report descriptor (`06 00 ff`).
pub const HIDPP_USAGE_PAGE: u16 = 0xFF00;

/// Short HID++ report ID (`85 10`, 7 bytes total = 1 report ID + 6 payload bytes).
pub const REPORT_ID_SHORT: u8 = 0x10;
pub const REPORT_LEN_SHORT: usize = 7;

/// Long HID++ report ID (`85 11`, 20 bytes total = 1 report ID + 19 payload bytes).
pub const REPORT_ID_LONG: u8 = 0x11;
pub const REPORT_LEN_LONG: usize = 20;

/// Direct-wired USB HID++ 2.0 device index.
pub const DEVICE_INDEX_WIRED: u8 = 0xFF;
/// Receiver-addressed device index (`0xFF` talks to the dongle itself).
#[allow(dead_code)]
pub const DEVICE_INDEX_RECEIVER: u8 = 0xFF;
/// Paired wireless device indices routed through a LIGHTSPEED / Unifying receiver.
pub const RECEIVER_SLOTS: std::ops::RangeInclusive<u8> = 1..=6;


/// Default HID++ request timeout (3000 ms, matching `local_a0 = 3000` in `logi_nethidppio.dll`).
pub const DEFAULT_TIMEOUT_MS: u64 = 3000;

/// Pick a software ID (`1..=15`) that is unique per process. Every process that opens the same
/// `hidraw` node receives a copy of *all* input reports, so two processes (e.g. the udev restore
/// guard and the GUI) using the same software ID could consume each other's responses.
fn pick_sw_id() -> u8 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let n = std::process::id().wrapping_mul(2654435761).wrapping_add(nanos);
    1 + (n % 15) as u8
}

/// HID++ 2.0 error report marker byte (`resp[2] == 0xFF`, verified in `hidpp_v2_request_vt0_2` @ `0x180115f30`).
pub const HIDPP_V2_ERROR_MARKER: u8 = 0xFF;
/// HID++ 1.0 receiver error report marker byte (`resp[2] == 0x8F`, used when a paired slot is offline/busy).
pub const HIDPP_V1_ERROR_MARKER: u8 = 0x8F;

/// Feature descriptor returned by IRoot (`0x0000`) func 0.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct FeatureDescriptor {
    pub feature_id: u16,
    pub index: u8,
    pub flags: u8,
    pub version: u8,
}

/// Low-level HID++ 2.0 transport over `hidapi`.
pub struct HidppTransport {
    device: HidDevice,
    dev_index: u8,
    sw_id: u8,
    timeout_ms: u64,
    feature_cache: HashMap<u16, Option<FeatureDescriptor>>,
    pub vendor_id: u16,
    pub product_id: u16,
    pub path: String,
    pub serial: Option<String>,
    pub product_name: String,
}

impl HidppTransport {
    /// Open a Logitech HID++ 2.0 interface (Usage Page `0xFF00`) targeting wired `0xFF`.
    #[allow(dead_code)]
    pub fn open(
        api: &HidApi,
        vendor_id: u16,
        product_id: u16,
        path: &str,
        product_name: String,
        serial: Option<String>,
    ) -> Result<Self> {
        Self::open_with_index(
            api,
            vendor_id,
            product_id,
            path,
            product_name,
            serial,
            DEVICE_INDEX_WIRED,
        )
    }

    /// Open a Logitech HID++ 2.0 interface with an explicit target `dev_index` (`0xFF` or `1..=6`).
    pub fn open_with_index(
        api: &HidApi,
        vendor_id: u16,
        product_id: u16,
        path: &str,
        product_name: String,
        serial: Option<String>,
        dev_index: u8,
    ) -> Result<Self> {
        let c_path = std::ffi::CString::new(path)
            .map_err(|_| MouseError::InvalidArgument(format!("Invalid HID path: {path}")))?;
        let device = api
            .open_path(&c_path)
            .map_err(|source| crate::driver::open_error(vendor_id, product_id, path, source))?;
        Ok(Self {
            device,
            dev_index,
            sw_id: pick_sw_id(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            feature_cache: HashMap::new(),
            vendor_id,
            product_id,
            path: path.to_string(),
            serial,
            product_name,
        })
    }

    pub fn dev_index(&self) -> u8 {
        self.dev_index
    }

    pub fn is_wireless_slot(&self) -> bool {
        RECEIVER_SLOTS.contains(&self.dev_index)
    }

    pub fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }

    /// Switch target `dev_index` (e.g. probing `1..=6` on a receiver), clearing cached feature indices.
    pub fn set_dev_index(&mut self, dev_index: u8) {
        if self.dev_index != dev_index {
            self.dev_index = dev_index;
            self.feature_cache.clear();
        }
    }

    /// Override the per-request timeout (default 3000 ms). `--restore-last` uses a short timeout so a
    /// mouse that is still booting after USB plug-in is retried quickly instead of blocking for 3 s.
    pub fn set_timeout_ms(&mut self, ms: u64) {
        self.timeout_ms = ms.max(50);
    }

    /// Build a framed HID++ 2.0 report packet, matching `hidpp_hid_device_vt4_1` (`0x18014b510`)
    /// and `hidpp_v2_request` ctor (`0x180115e00`):
    /// - Byte 0: Report ID (`0x10` if `params.len() <= 3` and `!force_long`, else `0x11`)
    /// - Byte 1: `dev_index` (`0xFF` for wired, `1..=6` for receiver slots)
    /// - Byte 2: `feature_idx`
    /// - Byte 3: `(func_id << 4) | (sw_id & 0x0F)`
    /// - Bytes 4..: `params` zero-padded to 7 bytes (short) or 20 bytes (long).
    pub fn build_packet(
        dev_index: u8,
        feature_idx: u8,
        func_id: u8,
        sw_id: u8,
        params: &[u8],
        force_long: bool,
    ) -> Result<Vec<u8>> {
        if params.len() > 16 {
            return Err(MouseError::Protocol(format!(
                "HID++ 2.0 payload too large: {} bytes (max 16)",
                params.len()
            )));
        }
        let use_long = force_long || params.len() > 3;
        let (report_id, total_len) = if use_long {
            (REPORT_ID_LONG, REPORT_LEN_LONG)
        } else {
            (REPORT_ID_SHORT, REPORT_LEN_SHORT)
        };
        let mut buf = vec![0u8; total_len];
        buf[0] = report_id;
        buf[1] = dev_index;
        buf[2] = feature_idx;
        buf[3] = ((func_id & 0x0F) << 4) | (sw_id & 0x0F);
        buf[4..4 + params.len()].copy_from_slice(params);
        Ok(buf)
    }

    /// Parse a raw HID++ 2.0/1.0 input report against the expected `(dev_index, feature_idx, func_sw)`.
    /// Returns `None` for notifications or packets addressed to another receiver slot/software ID.
    pub fn parse_response_frame(
        read_buf: &[u8],
        expected_dev_index: u8,
        expected_feature_idx: u8,
        expected_func_sw: u8,
    ) -> Option<Result<Vec<u8>>> {
        if read_buf.len() < 6 {
            return None;
        }
        let report_id = read_buf[0];
        if report_id != REPORT_ID_SHORT && report_id != REPORT_ID_LONG {
            return None;
        }
        if read_buf[1] != expected_dev_index {
            return None;
        }

        let func_id = expected_func_sw >> 4;

        // Normal response: [report_id, dev_idx, feat_idx, (func<<4)|sw_id, data...]
        if read_buf[2] == expected_feature_idx && read_buf[3] == expected_func_sw {
            return Some(Ok(read_buf[4..].to_vec()));
        }

        // HID++ 2.0 error response: [report_id, dev_idx, 0xFF, feat_idx, (func<<4)|sw_id, err_code, ...]
        if read_buf[2] == HIDPP_V2_ERROR_MARKER
            && read_buf[3] == expected_feature_idx
            && read_buf[4] == expected_func_sw
        {
            let code = read_buf[5];
            return Some(Err(MouseError::HidppDeviceError {
                feature_idx: expected_feature_idx,
                func_id,
                code,
                message: hidpp_error_message(code),
            }));
        }

        // HID++ 1.0 receiver error response for paired slots `1..=6` (e.g. device offline/asleep):
        // [report_id, dev_idx, 0x8F, feat_idx, (func<<4)|sw_id, err_code, ...]
        if RECEIVER_SLOTS.contains(&expected_dev_index)
            && read_buf[2] == HIDPP_V1_ERROR_MARKER
            && read_buf[3] == expected_feature_idx
            && read_buf[4] == expected_func_sw
        {
            let code = read_buf[5];
            return Some(Err(MouseError::HidppDeviceError {
                feature_idx: expected_feature_idx,
                func_id,
                code,
                message: hidpp_error_message(code),
            }));
        }

        None
    }

    /// Send a HID++ 2.0 request and wait for the matching response payload (bytes `[4..]`).
    pub fn request(
        &mut self,
        feature_idx: u8,
        func_id: u8,
        params: &[u8],
        force_long: bool,
    ) -> Result<Vec<u8>> {
        let packet = Self::build_packet(
            self.dev_index,
            feature_idx,
            func_id,
            self.sw_id,
            params,
            force_long,
        )?;
        let expected_func_sw = packet[3];

        self.device.write(&packet)?;

        let deadline = Instant::now() + Duration::from_millis(self.timeout_ms);
        let mut read_buf = [0u8; 64];

        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(MouseError::Timeout {
                    feature_idx,
                    func_id,
                });
            }
            let remaining_ms = (deadline - now).as_millis().min(250) as i32;
            let n = self.device.read_timeout(&mut read_buf, remaining_ms)?;
            if let Some(result) = Self::parse_response_frame(
                &read_buf[..n],
                self.dev_index,
                feature_idx,
                expected_func_sw,
            ) {
                return result;
            }
            // Ignore asynchronous device notifications (e.g., DPI button press) or other slots while waiting.
        }
    }

    /// Resolve a 16-bit HID++ 2.0 feature ID to its runtime feature index via IRoot (`0x0000`).
    /// Matches `feature_0000__get_feature_descr_by_id` (`0x180156fe0`).
    pub fn find_feature(&mut self, feature_id: u16) -> Result<Option<FeatureDescriptor>> {
        if let Some(cached) = self.feature_cache.get(&feature_id) {
            return Ok(*cached);
        }
        let params = [(feature_id >> 8) as u8, (feature_id & 0xFF) as u8];
        let resp = self.request(0x00, 0x00, &params, false)?;
        let index = resp.first().copied().unwrap_or(0);
        let descr = if index == 0 {
            None
        } else {
            Some(FeatureDescriptor {
                feature_id,
                index,
                flags: resp.get(1).copied().unwrap_or(0),
                version: resp.get(2).copied().unwrap_or(0),
            })
        };
        self.feature_cache.insert(feature_id, descr);
        Ok(descr)
    }

    pub fn require_feature(&mut self, feature_id: u16) -> Result<FeatureDescriptor> {
        self.find_feature(feature_id)?
            .ok_or(MouseError::UnsupportedFeature(feature_id))
    }
}

/// CRC16-CCITT exactly matching `FUN_1800e76f0` (`0x1800e76f0`) in `logi_nethidppio.dll`:
/// initial value `0xFFFF`, polynomial `0x1021`, MSB-first, no final XOR.
pub fn crc16_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_crc16_ccitt_standard_vector() {
        // Standard CCITT-FALSE check value for "123456789" is 0x29B1.
        assert_eq!(crc16_ccitt(b"123456789"), 0x29B1);
    }

    #[test]
    fn test_build_short_and_long_packets() {
        let short = HidppTransport::build_packet(0xFF, 0x00, 0x00, 0x0A, &[0x81, 0x00], false)
            .expect("short packet");
        assert_eq!(short, vec![0x10, 0xFF, 0x00, 0x0A, 0x81, 0x00, 0x00]);

        let wireless = HidppTransport::build_packet(0x01, 0x05, 0x02, 0x0B, &[0x01], false)
            .expect("wireless receiver slot packet");
        assert_eq!(wireless, vec![0x10, 0x01, 0x05, 0x2B, 0x01, 0x00, 0x00]);

        let long = HidppTransport::build_packet(
            0xFF,
            0x09,
            0x06,
            0x0A,
            &[0x00, 0x01, 0x00, 0x00, 0x01, 0x00],
            false,
        )
        .expect("long packet");
        assert_eq!(long.len(), 20);
        assert_eq!(
            &long[..10],
            &[0x11, 0xFF, 0x09, 0x6A, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00]
        );
    }

    #[test]
    fn test_response_frame_routing_and_error_decoding() {
        // Normal response for wired 0xFF
        let wired_ok = [0x10, 0xFF, 0x00, 0x0A, 0x05, 0x00, 0x01];
        assert_eq!(
            HidppTransport::parse_response_frame(&wired_ok, 0xFF, 0x00, 0x0A).unwrap().unwrap(),
            vec![0x05, 0x00, 0x01]
        );

        // Cross-slot filtering: packet for slot 2 must be ignored when expecting slot 1
        let other_slot = [0x10, 0x02, 0x00, 0x0A, 0x05, 0x00, 0x01];
        assert!(HidppTransport::parse_response_frame(&other_slot, 0x01, 0x00, 0x0A).is_none());

        // Packet for slot 1 accepted when targeting slot 1
        let slot1_ok = [0x10, 0x01, 0x03, 0x1B, 0x55, 0x01, 0x00];
        assert_eq!(
            HidppTransport::parse_response_frame(&slot1_ok, 0x01, 0x03, 0x1B).unwrap().unwrap(),
            vec![0x55, 0x01, 0x00]
        );

        // HID++ 2.0 error (0xFF)
        let v2_err = [0x10, 0xFF, 0xFF, 0x04, 0x3A, 0x02, 0x00];
        match HidppTransport::parse_response_frame(&v2_err, 0xFF, 0x04, 0x3A)
            .unwrap()
            .unwrap_err()
        {
            MouseError::HidppDeviceError {
                feature_idx: 0x04,
                func_id: 0x03,
                code: 0x02,
                ..
            } => {}
            other => panic!("unexpected error: {other:?}"),
        }

        // HID++ 1.0 receiver error (0x8F) on wireless slot 1 (e.g. device asleep / resource error 0x08)
        let v1_err = [0x10, 0x01, 0x8F, 0x00, 0x1A, 0x08, 0x00];
        match HidppTransport::parse_response_frame(&v1_err, 0x01, 0x00, 0x1A)
            .unwrap()
            .unwrap_err()
        {
            MouseError::HidppDeviceError {
                feature_idx: 0x00,
                func_id: 0x01,
                code: 0x08,
                ..
            } => {}
            other => panic!("unexpected error: {other:?}"),
        }

        // 0x8F is not treated as HID++ 1.0 error when addressing wired 0xFF
        assert!(HidppTransport::parse_response_frame(&v1_err, 0xFF, 0x00, 0x1A).is_none());
    }
}
