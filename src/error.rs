use thiserror::Error;

#[derive(Debug, Error)]
pub enum MouseError {
    #[error("No supported mouse found (check USB connection and udev permissions for /dev/hidraw*)")]
    DeviceNotFound,

    #[error("Failed to open HID interface (VID={vid:#06x}, PID={pid:#06x}): {source}")]
    OpenFailed {
        vid: u16,
        pid: u16,
        #[source]
        source: hidapi::HidError,
    },

    #[error("Permission denied on {path}: the udev rule for this mouse is missing or not applied. Run ./install.sh (or `mousectl udev-rules | sudo tee /etc/udev/rules.d/70-mousectl.rules && sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw`), then replug the mouse")]
    PermissionDenied { path: String },

    #[error("HID I/O error: {0}")]
    Hid(#[from] hidapi::HidError),

    #[error("HID++ 2.0 timeout waiting for response to feature index {feature_idx:#04x}, func {func_id:#04x}")]
    Timeout { feature_idx: u8, func_id: u8 },

    #[error("HID++ 2.0 device error: {code:#04x} ({message}) for feature index {feature_idx:#04x}, func {func_id:#04x}")]
    HidppDeviceError {
        feature_idx: u8,
        func_id: u8,
        code: u8,
        message: &'static str,
    },

    #[error("Unsupported HID++ feature {0:#06x} on this device")]
    UnsupportedFeature(u16),

    #[error("Invalid parameter: {0}")]
    InvalidArgument(String),

    #[error("Onboard profile CRC16-CCITT mismatch (expected {expected:#06x}, computed {computed:#06x})")]
    CrcMismatch { expected: u16, computed: u16 },

    #[error("Unsupported onboard profile format ID: {0}")]
    UnsupportedProfileFormat(u8),

    #[error("Protocol error: {0}")]
    Protocol(String),
}

pub type Result<T> = std::result::Result<T, MouseError>;

pub fn hidpp_error_message(code: u8) -> &'static str {
    match code {
        0x00 => "NoError",
        0x01 => "Unknown",
        0x02 => "InvalidArgument",
        0x03 => "OutOfRange",
        0x04 => "HardwareError",
        0x05 => "LogitechInternal",
        0x06 => "InvalidFeatureIndex",
        0x07 => "InvalidFunctionId",
        0x08 => "Busy",
        0x09 => "Unsupported",
        _ => "UnknownErrorCode",
    }
}
