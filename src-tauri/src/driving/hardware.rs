//! Reads the player's steering devices from Windows and hands them to
//! [`SteeringMonitor`]. It only reads: nothing is sent to any device or to the game.
//!
//! Gamepads come from XInput; wheels, other game controllers and the mouse from Raw Input,
//! which delivers to a hidden window also while the game has the focus. XInput devices are
//! skipped in Raw Input (Windows marks them `IG_`), so that no device is counted twice.

use super::devices::{AxisSpec, DeviceKind, LEFT_STICK_DEAD, RIGHT_STICK_DEAD, Rule};
use super::takeover::SteeringMonitor;
use crate::platform;
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDP_CAPS, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS, HidD_GetProductString, HidP_GetCaps,
    HidP_GetUsageValue, HidP_GetValueCaps, HidP_Input,
};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT,
    RAWINPUTDEVICE, RAWINPUTHEADER, RID_DEVICE_INFO, RID_INPUT, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK,
    RIDI_DEVICEINFO, RIDI_DEVICENAME, RIDI_PREPARSEDDATA, RIM_TYPEHID, RIM_TYPEMOUSE,
    RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GIDC_ARRIVAL, GIDC_REMOVAL, GetMessageW,
    HWND_MESSAGE, MSG, RegisterClassW, SetTimer, WM_INPUT, WM_INPUT_DEVICE_CHANGE, WM_TIMER,
    WNDCLASSW,
};

const PAGE_GENERIC: u16 = 0x01;
const PAGE_SIMULATION: u16 = 0x02;
const USAGE_MOUSE: u16 = 0x02;
const USAGE_JOYSTICK: u16 = 0x04;
const USAGE_GAMEPAD: u16 = 0x05;
const USAGE_MULTI_AXIS: u16 = 0x08;
/// Axes that could carry steering: (page, usage, label, monitored by default).
const HID_AXES: [(u16, u16, &str, bool); 7] = [
    (PAGE_GENERIC, 0x30, "x", true),
    (PAGE_SIMULATION, 0xC8, "steering", true),
    (PAGE_GENERIC, 0x32, "z", false),
    (PAGE_GENERIC, 0x33, "rx", false),
    (PAGE_GENERIC, 0x34, "ry", false),
    (PAGE_GENERIC, 0x35, "rz", false),
    (PAGE_GENERIC, 0x36, "slider", false),
];
const XINPUT_SLOTS: u32 = 4;
/// Asking an empty XInput slot is slow, so those are only looked at this often.
const EMPTY_SLOT_PERIOD: Duration = Duration::from_secs(1);
const FOCUS_PERIOD: Duration = Duration::from_millis(50);
const LEFT_STICK: u32 = 1;
const RIGHT_STICK: u32 = 2;

const fn axis_id(page: u16, usage: u16) -> u32 {
    ((page as u32) << 16) | usage as u32
}

/// The XInput pads. Called from the polling thread.
#[derive(Debug, Default)]
pub struct Gamepads {
    connected: [bool; XINPUT_SLOTS as usize],
    probed: Option<Instant>,
}

impl Gamepads {
    pub fn poll(&mut self, monitor: &SteeringMonitor, now: Instant) {
        let probe = self
            .probed
            .is_none_or(|t| now.duration_since(t) >= EMPTY_SLOT_PERIOD);
        if probe {
            self.probed = Some(now);
        }
        let mut focused = None;
        for slot in 0..XINPUT_SLOTS {
            let known = self.connected[slot as usize];
            if !known && !probe {
                continue;
            }
            // SAFETY: a plain struct of integers, filled by the call.
            let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
            let found = unsafe { XInputGetState(slot, &mut state) } == 0;
            let id = format!("xinput:{slot}");
            if found && !known {
                monitor.device_connected(
                    &id,
                    &format!("Xbox-type gamepad {}", slot + 1),
                    DeviceKind::Gamepad,
                    &[
                        stick(LEFT_STICK, "leftStick", LEFT_STICK_DEAD, true),
                        // Usually the camera.
                        stick(RIGHT_STICK, "rightStick", RIGHT_STICK_DEAD, false),
                    ],
                );
            } else if !found && known {
                monitor.device_disconnected(&id);
            }
            self.connected[slot as usize] = found;
            if found {
                let focused = *focused.get_or_insert_with(platform::game_in_foreground);
                for (axis, raw) in [
                    (LEFT_STICK, state.Gamepad.sThumbLX),
                    (RIGHT_STICK, state.Gamepad.sThumbRX),
                ] {
                    monitor.axis(&id, axis, f32::from(raw) / 32767.0, focused);
                }
            }
        }
    }
}

fn stick(id: u32, label: &'static str, dead: f32, monitored: bool) -> AxisSpec {
    AxisSpec {
        id,
        label,
        rule: Rule::Stick { dead },
        monitored,
    }
}

/// One axis of a HID controller, as its report descriptor describes it.
#[derive(Clone, Copy)]
struct HidAxis {
    page: u16,
    usage: u16,
    min: i64,
    max: i64,
    bits: u16,
}

struct HidDevice {
    id: String,
    preparsed: Vec<u64>,
    axes: Vec<HidAxis>,
}

/// A raw logical value as -1 to 1. Descriptors with a negative minimum report signed values.
fn normalise(raw: u32, min: i64, max: i64, bits: u16) -> Option<f32> {
    if max <= min || bits == 0 || bits > 32 {
        return None;
    }
    let mut value = i64::from(raw);
    if min < 0 && value >= (1_i64 << (bits - 1)) {
        value -= 1_i64 << bits;
    }
    if value < min || value > max {
        // A null state: no position.
        return None;
    }
    Some(((value - min) as f64 / (max - min) as f64 * 2.0 - 1.0) as f32)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn device_name(device: HANDLE) -> Option<String> {
    let mut length = 0_u32;
    // SAFETY: the first call asks for the length, the second fills a buffer of that length.
    unsafe {
        GetRawInputDeviceInfoW(device, RIDI_DEVICENAME, null_mut(), &mut length);
        let mut buffer = vec![0_u16; length as usize + 1];
        let copied = GetRawInputDeviceInfoW(
            device,
            RIDI_DEVICENAME,
            buffer.as_mut_ptr().cast(),
            &mut length,
        );
        if copied == u32::MAX {
            return None;
        }
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
}

/// The product name the device reports; the file is opened without read or write access.
fn product_name(path: &str) -> Option<String> {
    let path = wide(path);
    let mut buffer = [0_u16; 128];
    // SAFETY: a terminated path, a checked handle that is closed, and the buffer's size.
    unsafe {
        let file = CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if file == INVALID_HANDLE_VALUE {
            return None;
        }
        let ok = HidD_GetProductString(
            file,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
        );
        CloseHandle(file);
        if !ok {
            return None;
        }
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end])).filter(|n| !n.trim().is_empty())
}

/// Describes a game controller from Raw Input; `None` for anything else, and for XInput pads.
fn describe(device: HANDLE) -> Option<(HidDevice, String, u16)> {
    // SAFETY: a plain struct whose size is passed along.
    let mut info: RID_DEVICE_INFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<RID_DEVICE_INFO>() as u32;
    let mut size = info.cbSize;
    let copied = unsafe {
        GetRawInputDeviceInfoW(device, RIDI_DEVICEINFO, (&raw mut info).cast(), &mut size)
    };
    if copied == u32::MAX || info.dwType != RIM_TYPEHID {
        return None;
    }
    // SAFETY: the type says which member of the union is valid.
    let hid = unsafe { info.Anonymous.hid };
    if hid.usUsagePage != PAGE_GENERIC
        || ![USAGE_JOYSTICK, USAGE_GAMEPAD, USAGE_MULTI_AXIS].contains(&hid.usUsage)
    {
        return None;
    }
    let path = device_name(device)?;
    if path.to_ascii_uppercase().contains("IG_") {
        return None;
    }

    let mut length = 0_u32;
    // SAFETY: as for the name; u64 gives the preparsed data its alignment.
    let preparsed = unsafe {
        GetRawInputDeviceInfoW(device, RIDI_PREPARSEDDATA, null_mut(), &mut length);
        let mut data = vec![0_u64; (length as usize).div_ceil(8)];
        let copied = GetRawInputDeviceInfoW(
            device,
            RIDI_PREPARSEDDATA,
            data.as_mut_ptr().cast(),
            &mut length,
        );
        if copied == u32::MAX || data.is_empty() {
            return None;
        }
        data
    };
    let name = product_name(&path)
        .unwrap_or_else(|| format!("Controller {:04X}:{:04X}", hid.dwVendorId, hid.dwProductId));
    let axes = axes_of(&preparsed);
    Some((
        HidDevice {
            id: path,
            preparsed,
            axes,
        },
        name,
        hid.usUsage,
    ))
}

fn axes_of(preparsed: &[u64]) -> Vec<HidAxis> {
    let data = preparsed.as_ptr() as isize;
    // SAFETY: the preparsed data came from Windows for this device, and the array holds the
    // number of entries passed in.
    let caps = unsafe {
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        if HidP_GetCaps(data, &mut caps) != HIDP_STATUS_SUCCESS {
            return Vec::new();
        }
        let mut count = caps.NumberInputValueCaps;
        let mut values: Vec<HIDP_VALUE_CAPS> = vec![std::mem::zeroed(); count as usize];
        if count == 0
            || HidP_GetValueCaps(HidP_Input, values.as_mut_ptr(), &mut count, data)
                != HIDP_STATUS_SUCCESS
        {
            return Vec::new();
        }
        values.truncate(count as usize);
        values
    };
    let mut axes = Vec::new();
    for value in caps {
        // SAFETY: `IsRange` says which member of the union is valid.
        let (first, last) = unsafe {
            if value.IsRange {
                (
                    value.Anonymous.Range.UsageMin,
                    value.Anonymous.Range.UsageMax,
                )
            } else {
                let usage = value.Anonymous.NotRange.Usage;
                (usage, usage)
            }
        };
        for (page, usage, _, _) in HID_AXES {
            if value.UsagePage != page || usage < first || usage > last {
                continue;
            }
            let bits = value.BitSize;
            let min = i64::from(value.LogicalMin);
            // An unsigned maximum using every bit reads back as -1.
            let max = if value.LogicalMax < value.LogicalMin && bits <= 32 {
                (1_i64 << bits) - 1
            } else {
                i64::from(value.LogicalMax)
            };
            axes.push(HidAxis {
                page,
                usage,
                min,
                max,
                bits,
            });
        }
    }
    axes
}

/// How an axis of a controller of this kind is judged and listed.
fn spec(axis: &HidAxis, usage: u16) -> AxisSpec {
    let (_, _, label, monitored) = HID_AXES
        .into_iter()
        .find(|&(p, u, _, _)| (p, u) == (axis.page, axis.usage))
        .unwrap_or((axis.page, axis.usage, "axis", false));
    AxisSpec {
        id: axis_id(axis.page, axis.usage),
        label,
        // A gamepad's stick springs back; a wheel stays where it is left.
        rule: if usage == USAGE_GAMEPAD {
            Rule::Stick {
                dead: LEFT_STICK_DEAD,
            }
        } else {
            Rule::Position
        },
        monitored,
    }
}

struct RawReader {
    monitor: Arc<SteeringMonitor>,
    devices: HashMap<usize, HidDevice>,
    focus: Option<(Instant, bool)>,
}

impl RawReader {
    /// Mice report far more often than the focus changes, so the answer is kept briefly.
    fn game_focused(&mut self) -> bool {
        match self.focus {
            Some((at, focused)) if at.elapsed() < FOCUS_PERIOD => focused,
            _ => {
                let focused = platform::game_in_foreground();
                self.focus = Some((Instant::now(), focused));
                focused
            }
        }
    }

    fn arrived(&mut self, device: HANDLE) {
        let Some((hid, name, usage)) = describe(device) else {
            return;
        };
        let kind = if usage == USAGE_GAMEPAD {
            DeviceKind::Gamepad
        } else {
            DeviceKind::Wheel
        };
        let specs: Vec<_> = hid.axes.iter().map(|a| spec(a, usage)).collect();
        self.monitor.device_connected(&hid.id, &name, kind, &specs);
        self.devices.insert(device as usize, hid);
    }

    fn removed(&mut self, device: HANDLE) {
        if let Some(hid) = self.devices.remove(&(device as usize)) {
            self.monitor.device_disconnected(&hid.id);
        }
    }

    fn input(&mut self, input: HRAWINPUT, buffer: &mut Vec<u64>) {
        let header = size_of::<RAWINPUTHEADER>() as u32;
        let mut length = 0_u32;
        // SAFETY: the first call asks for the length, the second fills an aligned buffer of at
        // least that many bytes.
        let raw: &RAWINPUT = unsafe {
            GetRawInputData(input, RID_INPUT, null_mut(), &mut length, header);
            let words = (length as usize)
                .max(size_of::<RAWINPUT>())
                .div_ceil(size_of::<u64>());
            buffer.resize(words, 0);
            let copied = GetRawInputData(
                input,
                RID_INPUT,
                buffer.as_mut_ptr().cast(),
                &mut length,
                header,
            );
            if copied == u32::MAX {
                return;
            }
            &*buffer.as_ptr().cast()
        };
        if raw.header.dwType == RIM_TYPEMOUSE {
            // SAFETY: the type says which member of the union is valid.
            let mouse = unsafe { raw.data.mouse };
            // Absolute positions (remote desktop, tablets) carry no movement.
            if mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0 && mouse.lLastX != 0 {
                let focused = self.game_focused();
                self.monitor.mouse(mouse.lLastX, focused);
            }
            return;
        }
        let device = raw.header.hDevice;
        if raw.header.dwType != RIM_TYPEHID {
            return;
        }
        if !self.devices.contains_key(&(device as usize)) {
            self.arrived(device);
        }
        let focused = self.game_focused();
        let Some(hid) = self.devices.get(&(device as usize)) else {
            return;
        };
        // SAFETY: a HID message holds `dwCount` reports of `dwSizeHid` bytes, one after the
        // other, starting at `bRawData`.
        unsafe {
            let data = &raw.data.hid;
            let size = data.dwSizeHid as usize;
            let start = (&raw const data.bRawData).cast::<u8>();
            for i in 0..data.dwCount as usize {
                let report = start.add(i * size);
                for axis in &hid.axes {
                    let mut value = 0_u32;
                    let status = HidP_GetUsageValue(
                        HidP_Input,
                        axis.page,
                        0,
                        axis.usage,
                        &mut value,
                        hid.preparsed.as_ptr() as isize,
                        report.cast_mut().cast(),
                        size as u32,
                    );
                    if status != HIDP_STATUS_SUCCESS {
                        continue;
                    }
                    if let Some(v) = normalise(value, axis.min, axis.max, axis.bits) {
                        self.monitor
                            .axis(&hid.id, axis_id(axis.page, axis.usage), v, focused);
                    }
                }
            }
        }
    }
}

/// A hidden window that receives raw input, and its message loop. Returns only on failure.
/// `ready` is told whether the registration succeeded.
pub fn run_raw_input(monitor: Arc<SteeringMonitor>, ready: impl FnOnce(bool)) {
    let class = wide("RoadPilotRawInput");
    // SAFETY: the class and window use the default procedure; all pointers outlive the calls.
    let window: HWND = unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut definition: WNDCLASSW = std::mem::zeroed();
        definition.lpfnWndProc = Some(DefWindowProcW);
        definition.hInstance = instance;
        definition.lpszClassName = class.as_ptr();
        // Fails when the class exists already, which is as good.
        RegisterClassW(&definition);
        CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    // One window per usage and process; this replaces a mouse registration made earlier by the
    // window toolkit, whose raw mouse events RoadPilot does not use.
    let wanted = [USAGE_MOUSE, USAGE_JOYSTICK, USAGE_GAMEPAD, USAGE_MULTI_AXIS].map(|usage| {
        RAWINPUTDEVICE {
            usUsagePage: PAGE_GENERIC,
            usUsage: usage,
            dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
            hwndTarget: window,
        }
    });
    // SAFETY: the array and its element size are passed together.
    let registered = !window.is_null()
        && unsafe {
            RegisterRawInputDevices(
                wanted.as_ptr(),
                wanted.len() as u32,
                size_of::<RAWINPUTDEVICE>() as u32,
            )
        } != 0
        // The timer keeps the loop beating while no device reports.
        && unsafe { SetTimer(window, 1, 50, None) } != 0;
    ready(registered);
    if !registered {
        return;
    }
    let mut reader = RawReader {
        monitor: monitor.clone(),
        devices: HashMap::new(),
        focus: None,
    };
    let mut buffer = Vec::new();
    // SAFETY: a plain message loop on the thread that owns the window.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            match message.message {
                // Devices present at registration are announced here too.
                WM_INPUT_DEVICE_CHANGE => {
                    let device = message.lParam as LPARAM as HANDLE;
                    if message.wParam == GIDC_ARRIVAL as usize {
                        reader.arrived(device);
                    } else if message.wParam == GIDC_REMOVAL as usize {
                        reader.removed(device);
                    }
                }
                WM_INPUT => reader.input(message.lParam as HRAWINPUT, &mut buffer),
                WM_TIMER => monitor.raw_beat(Instant::now()),
                _ => {}
            }
            // Lets Windows release the input buffer.
            DispatchMessageW(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_values_become_positions() {
        assert_eq!(normalise(0, 0, 65535, 16), Some(-1.0));
        assert_eq!(normalise(65535, 0, 65535, 16), Some(1.0));
        assert!(normalise(32768, 0, 65535, 16).unwrap().abs() < 1e-4);
        // Signed: 0xFF81 is -127 in 16 bits.
        assert_eq!(normalise(0xFF81, -127, 127, 16), Some(-1.0));
        assert_eq!(normalise(127, -127, 127, 16), Some(1.0));
        assert_eq!(normalise(300, 0, 255, 16), None, "null state");
        assert_eq!(normalise(0, 5, 5, 8), None);
    }

    /// Registers for raw input and reads the XInput slots, as the application does. Nothing is
    /// sent anywhere.
    #[test]
    #[ignore = "lists the devices of this computer; run by hand"]
    fn list_the_devices_of_this_computer() {
        let monitor = Arc::new(SteeringMonitor::default());
        let raw = monitor.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || run_raw_input(raw, move |ok| tx.send(ok).unwrap()));
        assert!(rx.recv().unwrap(), "raw input registration");
        Gamepads::default().poll(&monitor, Instant::now());
        std::thread::sleep(Duration::from_millis(500));
        println!("{:#?}", monitor.devices());
    }
}
