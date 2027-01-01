//! Attack Shark X11 compatibility facade over `crate::driver::oem_1d57`.

#[allow(unused_imports)]
pub use crate::driver::oem_1d57::models::{
    DRIVER_X11 as DRIVER_NAME, PID_DONGLE, PID_X11_WIRED as PID_WIRED, STAGE_COUNT, VID,
    X11_CAPS as CAPS, X11_LED_MODES as NATIVE_LED_MODES,
};
#[allow(unused_imports)]
pub use crate::driver::oem_1d57::protocol::{
    decode_dpi_x11 as decode_dpi, encode_dpi_x11 as encode_dpi, polling_hz, polling_report,
    snap_dpi_x11 as snap_dpi, Battery, DpiCode, DpiReport, LightReport, DEBOUNCE_MAX_MS,
    DEBOUNCE_MIN_MS, DEEP_SLEEP_MAX, SLEEP_HALF_MINUTES_MAX,
};
#[allow(unused_imports)]
pub use crate::driver::oem_1d57::{detect, read_battery, try_open, Oem1d57Driver as X11Driver};

#[allow(dead_code)]
pub const DPI_MIN: u16 = 50;
#[allow(dead_code)]
pub const DPI_MAX: u16 = 22000;
#[allow(dead_code)]
pub const LED_SPEED_MAX: u8 = 5;
#[allow(dead_code)]
pub const LED_BRIGHTNESS_MAX: u8 = 8;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::attack_shark_x11_buttons::ButtonMap;
    use crate::driver::oem_1d57::models::SPEC_X11;
    use crate::driver::oem_1d57::protocol::{
        native_mode_from_name as oem_native_mode_from_name, parse_battery_event, parse_snapshot,
        parse_write_ack, sensor_code, validate_reply, DPI_LEN, LIGHT_LEN,
        REPORT_DPI, REPORT_LIGHT, REPORT_POLLING, REPORT_SNAPSHOT, SNAPSHOT_LEN,
    };
    use crate::driver::{PowerSettings, RgbColor};

    fn dpi_report() -> DpiReport {
        let mut r = [0u8; DPI_LEN];
        r[..3].copy_from_slice(&[REPORT_DPI, DPI_LEN as u8, 1]);
        r[4] = 1;
        r[49] = 2;
        DpiReport(r)
    }

    fn light_report() -> LightReport {
        let mut r = [0u8; LIGHT_LEN];
        r[..3].copy_from_slice(&[REPORT_LIGHT, LIGHT_LEN as u8, 1]);
        LightReport(r)
    }

    fn battery_event(event: &[u8], wireless: bool) -> Option<Battery> {
        parse_battery_event(event, &SPEC_X11, wireless)
    }

    fn write_ack(event: &[u8], id: u8) -> Option<bool> {
        parse_write_ack(event, SPEC_X11.model_byte, id)
    }

    #[test]
    fn sensor_table_matches_vendor_endpoints() {
        assert_eq!(sensor_code(1), 1);
        assert_eq!(sensor_code(7), 8);
        assert_eq!(sensor_code(101), 118);
        assert_eq!(sensor_code(200), 235);
    }

    #[test]
    fn every_supported_dpi_round_trips() {
        for dpi in DPI_MIN..=DPI_MAX {
            if snap_dpi(dpi) == dpi {
                assert_eq!(decode_dpi(encode_dpi(dpi).unwrap()), Some(dpi), "{dpi}");
            } else {
                assert!(encode_dpi(dpi).is_err(), "{dpi}");
            }
        }
    }

    #[test]
    fn dpi_stages_set_mask_active_flags_and_checksum() {
        let mut r = dpi_report();
        r.set_stages(&[800, 1600, 2400, 3200, 5000, 22000], 1).unwrap();
        assert_eq!(r.enabled_mask(), 0x3F);
        assert_eq!(r.active_slot(), 1);
        assert_eq!(r.dpi(1), Some(1600));
        assert_eq!(r.dpi(5), Some(22000));
        assert_eq!((r.0[6], r.0[7], r.0[21]), (0x20, 0x20, 1));
        let sum: u16 = r.0[3..50].iter().map(|&b| u16::from(b)).sum();
        assert_eq!(u16::from_be_bytes([r.0[50], r.0[51]]), sum);

        r.set_stages(&[400; STAGE_COUNT], 0).unwrap();
        assert_eq!(r.enabled_mask(), 0xFF);
        assert!(r.set_stages(&[], 0).is_err());
        assert!(r.set_stages(&[400], 1).is_err());
    }

    #[test]
    fn light_fields_and_checksum() {
        let mut r = light_report();
        r.set_mode(1);
        r.set_color(RgbColor::new(1, 2, 3));
        r.set_speed(3).unwrap();
        r.set_brightness(5).unwrap();
        r.set_power(&PowerSettings {
            deep_sleep_minutes: Some(37),
            sleep_half_minutes: Some(2),
            debounce_ms: Some(8),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(r.debounce_ms(), 8);
        for bad in [2, 7, 52] {
            let p = PowerSettings {
                debounce_ms: Some(bad),
                ..Default::default()
            };
            assert!(r.clone().set_power(&p).is_err(), "{bad}");
        }
        assert_eq!(&r.0[3..11], &[0x10, 0x23, 0x55, 1, 2, 3, 2, 4]);
        assert_eq!((r.deep_sleep_minutes(), r.speed(), r.brightness()), (37, 3, 5));
        let sum: u16 = r.0[3..11].iter().map(|&b| u16::from(b)).sum();
        assert_eq!(u16::from_be_bytes([r.0[11], r.0[12]]), sum);

        // Animated modes force full brightness and keep the sleep timer.
        r.set_mode(2);
        assert_eq!((r.brightness(), r.deep_sleep_minutes()), (8, 37));
        assert!(r.set_brightness(3).is_err());
    }

    #[test]
    fn polling_report_bytes() {
        assert_eq!(polling_report(1000).unwrap(), [6, 9, 1, 1, 0xFE, 0, 0, 0, 0]);
        assert_eq!(polling_report(125).unwrap()[3..5], [8, 0xF7]);
        assert!(polling_report(333).is_err());
        assert_eq!(polling_hz(2), Some(500));
    }

    /// Replies read from a real X11 over the 2.4 GHz dongle.
    const REAL_DPI: [u8; DPI_LEN] = [
        0x04, 0x38, 0x01, 0x00, 0x00, 0x3F, 0x20, 0x20, 0x12, 0x25, 0x38, 0x4B, 0x75, 0x81, 0x01,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x05, 0xFF, 0x00, 0x00, 0x00, 0xFF,
        0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0x40,
        0x00, 0xFF, 0xFF, 0xFF, 0x02, 0x0F, 0x6C, 0x00, 0x00, 0x00, 0x00,
    ];
    const REAL_LIGHT: [u8; LIGHT_LEN] = [
        0x05, 0x0F, 0x01, 0x30, 0x03, 0xA8, 0x00, 0xFF, 0x00, 0x01, 0x02, 0x01, 0xDD, 0x00, 0x00,
    ];

    #[test]
    fn decodes_reports_of_a_real_mouse() {
        validate_reply(REPORT_DPI, &REAL_DPI).unwrap();
        validate_reply(REPORT_LIGHT, &REAL_LIGHT).unwrap();

        let dpi = DpiReport(REAL_DPI);
        let stages: Vec<u16> = dpi.enabled_slots().iter().filter_map(|&s| dpi.dpi(s)).collect();
        assert_eq!(stages, [800, 1600, 2400, 3200, 5000, 22000]);
        assert_eq!(dpi.active_slot(), 4);
        assert_eq!(dpi.color(0), RgbColor::new(255, 0, 0));

        let light = LightReport(REAL_LIGHT);
        assert_eq!((light.mode(), light.speed(), light.brightness()), (3, 3, 8));
        assert_eq!((light.deep_sleep_minutes(), light.debounce_ms()), (10, 4));
        assert_eq!(light.color(), RgbColor::new(0, 255, 0));
    }

    #[test]
    fn rewriting_the_same_values_keeps_a_real_report_intact() {
        let mut dpi = DpiReport(REAL_DPI);
        dpi.set_dpi(5, 22000).unwrap();
        assert_eq!(dpi.0, REAL_DPI);
        dpi.set_stages(&[800, 1600, 2400, 3200, 5000, 22000], 4).unwrap();
        assert_eq!(dpi.0, REAL_DPI);
        let mut light = LightReport(REAL_LIGHT);
        light.set_mode(3);
        assert_eq!(light.0, REAL_LIGHT);
    }

    #[test]
    fn vendor_defaults_match_the_real_mouse_layout() {
        let mut dpi = DpiReport(REAL_DPI);
        dpi.set_stages(&[800, 1600, 2400, 3200, 5000, 22000], 1).unwrap();
        dpi.set_sensor(&PowerSettings {
            ripple_control: Some(true),
            ..Default::default()
        });
        assert_eq!(DpiReport::vendor_default(), dpi);
        assert!(dpi.ripple_control() && !dpi.angle_snap());

        let light = LightReport::vendor_default();
        validate_reply(REPORT_LIGHT, &light.0).unwrap();
        assert_eq!((light.mode(), light.deep_sleep_minutes()), (0, 10));
        assert_eq!((light.sleep_half_minutes(), light.debounce_ms()), (1, 8));
    }

    #[test]
    fn snapshot_unpacks_into_the_individual_reports() {
        let buttons = ButtonMap::factory().report().unwrap();
        let mut s = [0u8; SNAPSHOT_LEN];
        s[..5].copy_from_slice(&[REPORT_SNAPSHOT, 0x80, 1, 1, 0xFE]);
        s[5..52].copy_from_slice(&REAL_DPI[3..50]);
        s[53..55].copy_from_slice(&[REAL_DPI[51], REAL_DPI[50]]);
        s[55..63].copy_from_slice(&REAL_LIGHT[3..11]);
        s[63..65].copy_from_slice(&[REAL_LIGHT[12], REAL_LIGHT[11]]);
        s[65..119].copy_from_slice(&buttons[3..57]);
        s[119..121].copy_from_slice(&[buttons[58], buttons[57]]);

        let settings = parse_snapshot(&s).unwrap();
        assert_eq!(settings.dpi.0, REAL_DPI);
        assert_eq!(settings.light.0, REAL_LIGHT);
        assert_eq!(settings.polling, polling_report(1000).unwrap());
        assert_eq!(settings.buttons.unwrap(), buttons);

        s[10] ^= 1;
        assert!(parse_snapshot(&s).is_err());
        assert!(parse_snapshot(&[0; SNAPSHOT_LEN]).is_err());
    }

    #[test]
    fn corrupted_replies_are_refused() {
        let mut bad = REAL_DPI;
        bad[8] ^= 1;
        assert!(validate_reply(REPORT_DPI, &bad).is_err());
        assert!(validate_reply(REPORT_LIGHT, &[0; LIGHT_LEN]).is_err());
    }

    /// Event captured after writing report `06` over the dongle.
    #[test]
    fn write_acknowledge_event() {
        let ack = [0x03, 0x55, 0x50, 0x00, 0x06];
        assert_eq!(write_ack(&ack, REPORT_POLLING), Some(true));
        assert_eq!(write_ack(&ack, REPORT_DPI), None);
        assert_eq!(write_ack(&[0x03, 0x55, 0x50, 0x01, 0x06], REPORT_POLLING), Some(false));
        assert_eq!(write_ack(&[0x03, 0x55, 0x40, 0x00, 0x06], REPORT_POLLING), None);
        assert_eq!(write_ack(&[], REPORT_POLLING), None);
    }

    /// Event captured from a real X11 over the dongle.
    #[test]
    fn battery_events() {
        let event = [0x03, 0x55, 0x40, 0x01, 0x40];
        assert_eq!(
            battery_event(&event, true),
            Some(Battery { percent: 64, charging: false })
        );
        assert!(battery_event(&[3, 0x55, 0x40, 3, 64], true).unwrap().charging);
        assert_eq!(battery_event(&[3, 0x55, 0x50, 0, 6], true), None);
        assert_eq!(
            battery_event(&[3, 0x55, 0x40, 2, 0], false),
            Some(Battery { percent: 100, charging: false })
        );
        assert!(battery_event(&[3, 0x55, 0x40, 1, 50], false).unwrap().charging);
    }

    #[test]
    fn led_mode_names_and_numbers() {
        assert_eq!(oem_native_mode_from_name(&SPEC_X11, "Neon").unwrap(), 3);
        assert_eq!(oem_native_mode_from_name(&SPEC_X11, "6").unwrap(), 6);
        assert!(oem_native_mode_from_name(&SPEC_X11, "disco").is_err());
    }
}
