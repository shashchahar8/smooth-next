//! Observational Windows Precision Touchpad HID Raw Input listener (`0x0D` / `0x05`).
//!
//! Uses only documented Win32 Raw Input and `HidP_*` APIs (zero kernel drivers, zero elevation,
//! zero device-file open). Runs on its own message thread only when enabled in configuration.
//!
//! Note: Raw Input (`RIDEV_INPUTSINK`) observes contacts without swallowing OS-level gestures.
//! For seamless single-owner gesture switching, Smooth detects if Windows' built-in 3/4-finger
//! swipe is active and lets the user adjust it in `ms-settings:devices-touchpad`.
use crate::util::reg_u32;
use crate::Post;
use smooth_core::gestures::{FrameAssembler, GestureConfig, GestureEvent, GestureRecognizer, TouchContact};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use windows::core::w;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const USAGE_PAGE_DIGITIZER: u16 = 0x0D;
const USAGE_PAGE_DESKTOP: u16 = 0x01;
const USAGE_TOUCH_PAD: u16 = 0x05;
const USAGE_CONTACT_COUNT: u16 = 0x54;
const USAGE_CONTACT_ID: u16 = 0x51;
const USAGE_TIP_SWITCH: u16 = 0x42;
const USAGE_CONFIDENCE: u16 = 0x47;
const USAGE_X: u16 = 0x30;
const USAGE_Y: u16 = 0x31;

static THREAD: AtomicU32 = AtomicU32::new(0);
static STARTING: AtomicBool = AtomicBool::new(false);
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Read-only check whether Windows' built-in three-finger horizontal swipe is configured.
pub fn windows_three_finger_mode() -> Option<u32> {
    reg_u32(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "ThreeFingerSlideEnabled")
}

/// Read-only check whether Windows' built-in four-finger horizontal swipe is configured.
pub fn windows_four_finger_mode() -> Option<u32> {
    reg_u32(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "FourFingerSlideEnabled")
}

struct DeviceCaps {
    /// 8-byte aligned storage so `PHIDP_PREPARSED_DATA` stays properly aligned on ARM64.
    preparsed: Vec<u64>,
    /// Link collections that represent finger contacts, paired with `(x_min, x_max, y_min, y_max, has_confidence)`.
    fingers: Vec<(u16, i32, i32, i32, i32, bool)>,
}

struct ListenerState {
    post: Post<GestureEvent>,
    cfg: GestureConfig,
    devices: HashMap<isize, Option<DeviceCaps>>,
    assembler: FrameAssembler,
    recognizer: GestureRecognizer,
}

thread_local! {
    static STATE: RefCell<Option<ListenerState>> = const { RefCell::new(None) };
}

fn load_caps(dev: HANDLE) -> Option<DeviceCaps> {
    unsafe {
        let mut size = 0u32;
        GetRawInputDeviceInfoW(Some(dev), RIDI_PREPARSEDDATA, None, &mut size);
        if size == 0 || size > 65536 {
            return None;
        }
        let mut preparsed = vec![0u64; (size as usize).div_ceil(size_of::<u64>())];
        if GetRawInputDeviceInfoW(Some(dev), RIDI_PREPARSEDDATA, Some(preparsed.as_mut_ptr() as _), &mut size) == u32::MAX {
            return None;
        }
        let pp = PHIDP_PREPARSED_DATA(preparsed.as_mut_ptr() as isize);
        let mut caps = HIDP_CAPS::default();
        if HidP_GetCaps(pp, &mut caps) != HIDP_STATUS_SUCCESS {
            return None;
        }
        let mut n_vals = caps.NumberInputValueCaps;
        if n_vals == 0 {
            return None;
        }
        let mut vals = vec![HIDP_VALUE_CAPS::default(); n_vals as usize];
        if HidP_GetValueCaps(HidP_Input, vals.as_mut_ptr(), &mut n_vals, pp) != HIDP_STATUS_SUCCESS {
            return None;
        }
        let mut btn_conf: HashMap<u16, bool> = HashMap::new();
        let mut n_btns = caps.NumberInputButtonCaps;
        if n_btns > 0 {
            let mut btns = vec![HIDP_BUTTON_CAPS::default(); n_btns as usize];
            if HidP_GetButtonCaps(HidP_Input, btns.as_mut_ptr(), &mut n_btns, pp) == HIDP_STATUS_SUCCESS {
                let n = (n_btns as usize).min(btns.len());
                for bc in &btns[..n] {
                    if bc.UsagePage != USAGE_PAGE_DIGITIZER {
                        continue;
                    }
                    let has = if bc.IsRange {
                        let r = bc.Anonymous.Range;
                        (r.UsageMin..=r.UsageMax).contains(&USAGE_CONFIDENCE)
                    } else {
                        bc.Anonymous.NotRange.Usage == USAGE_CONFIDENCE
                    };
                    if has {
                        btn_conf.insert(bc.LinkCollection, true);
                    }
                }
            }
        }
        let mut x_range: HashMap<u16, (i32, i32)> = HashMap::new();
        let mut y_range: HashMap<u16, (i32, i32)> = HashMap::new();
        let n = (n_vals as usize).min(vals.len());
        for vc in &vals[..n] {
            if vc.LinkCollection == 0 || vc.UsagePage != USAGE_PAGE_DESKTOP || vc.IsRange {
                continue;
            }
            let min = vc.LogicalMin;
            let max = vc.LogicalMax.max(min.saturating_add(1));
            let usage = vc.Anonymous.NotRange.Usage;
            if usage == USAGE_X {
                x_range.insert(vc.LinkCollection, (min, max));
            } else if usage == USAGE_Y {
                y_range.insert(vc.LinkCollection, (min, max));
            }
        }
        let mut fingers: Vec<(u16, i32, i32, i32, i32, bool)> =
            x_range.into_iter().filter_map(|(lc, (xmin, xmax))| y_range.get(&lc).map(|&(ymin, ymax)| (lc, xmin, xmax, ymin, ymax, btn_conf.contains_key(&lc)))).collect();
        fingers.sort_by_key(|f| f.0);
        (!fingers.is_empty()).then_some(DeviceCaps { preparsed, fingers })
    }
}

fn normalize(raw: u32, min: i32, max: i32) -> f32 {
    let span = (max as f32 - min as f32).max(1.0);
    ((raw as f32 - min as f32) / span).clamp(0.0, 1.0)
}

fn decode_report(caps: &mut DeviceCaps, report: &mut [u8]) -> (usize, Vec<TouchContact>) {
    let mut contacts = vec![];
    unsafe {
        let pp = PHIDP_PREPARSED_DATA(caps.preparsed.as_mut_ptr() as isize);
        let mut count_val = 0u32;
        let _ = HidP_GetUsageValue(HidP_Input, USAGE_PAGE_DIGITIZER, Some(0), USAGE_CONTACT_COUNT, &mut count_val, pp, report);
        let mut usages = [0u16; 16];
        for &(lc, xmin, xmax, ymin, ymax, has_conf) in &caps.fingers {
            let mut n = usages.len() as u32;
            let mut tip = false;
            let mut confidence = !has_conf;
            if HidP_GetUsages(HidP_Input, USAGE_PAGE_DIGITIZER, Some(lc), usages.as_mut_ptr(), &mut n, pp, report) == HIDP_STATUS_SUCCESS {
                let slice = &usages[..(n as usize).min(usages.len())];
                tip = slice.contains(&USAGE_TIP_SWITCH);
                if has_conf {
                    confidence = slice.contains(&USAGE_CONFIDENCE);
                }
            }
            let (mut cid, mut rx, mut ry) = (0u32, 0u32, 0u32);
            let _ = HidP_GetUsageValue(HidP_Input, USAGE_PAGE_DIGITIZER, Some(lc), USAGE_CONTACT_ID, &mut cid, pp, report);
            let _ = HidP_GetUsageValue(HidP_Input, USAGE_PAGE_DESKTOP, Some(lc), USAGE_X, &mut rx, pp, report);
            let _ = HidP_GetUsageValue(HidP_Input, USAGE_PAGE_DESKTOP, Some(lc), USAGE_Y, &mut ry, pp, report);
            if tip || cid > 0 || rx != 0 || ry != 0 {
                let x = normalize(rx, xmin, xmax);
                let y = normalize(ry, ymin, ymax);
                contacts.push(TouchContact { id: (cid & 0xff) as u8, x, y, tip, confidence });
            }
        }
        (count_val as usize, contacts)
    }
}

unsafe extern "system" fn raw_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_INPUT_DEVICE_CHANGE && w.0 as u32 == GIDC_REMOVAL {
        STATE.with_borrow_mut(|slot| {
            if let Some(st) = slot.as_mut() {
                st.devices.remove(&l.0);
                st.assembler.reset();
                let ev = st.recognizer.reset();
                if ev != GestureEvent::None {
                    (st.post)(ev);
                }
            }
        });
        return LRESULT(0);
    }
    if msg == WM_INPUT && ENABLED.load(Relaxed) {
        let mut size = 0u32;
        let hdr_sz = size_of::<RAWINPUTHEADER>() as u32;
        let data_off = std::mem::offset_of!(RAWINPUT, data) + 2 * size_of::<u32>();
        if GetRawInputData(HRAWINPUT(l.0 as _), RID_INPUT, None, &mut size, hdr_sz) == 0 && size as usize >= data_off && size <= 65536 {
            let mut buf = vec![0u8; size as usize];
            if GetRawInputData(HRAWINPUT(l.0 as _), RID_INPUT, Some(buf.as_mut_ptr() as _), &mut size, hdr_sz) == size {
                let header = std::ptr::read_unaligned(buf.as_ptr() as *const RAWINPUTHEADER);
                if header.dwType == RIM_TYPEHID.0 {
                    let hid_off = std::mem::offset_of!(RAWINPUT, data);
                    let each = u32::from_ne_bytes(buf[hid_off..hid_off + 4].try_into().unwrap_or([0; 4])) as usize;
                    let count = u32::from_ne_bytes(buf[hid_off + 4..hid_off + 8].try_into().unwrap_or([0; 4])) as usize;
                    if each > 0 && count > 0 && count.checked_mul(each).is_some_and(|n| data_off.saturating_add(n) <= buf.len()) {
                        let ts = GetTickCount64();
                        let dev = header.hDevice;
                        STATE.with_borrow_mut(|slot| {
                            let Some(st) = slot.as_mut() else { return };
                            if st.devices.len() > 32 && !st.devices.contains_key(&(dev.0 as isize)) {
                                st.devices.clear();
                            }
                            let entry = st.devices.entry(dev.0 as isize).or_insert_with(|| load_caps(dev));
                            let Some(caps) = entry.as_mut() else { return };
                            for i in 0..count {
                                let start = data_off + i * each;
                                let report = &mut buf[start..start + each];
                                let (total, contacts) = decode_report(caps, report);
                                if let Some(frame) = st.assembler.push_report(ts, total, &contacts) {
                                    let ev = st.recognizer.feed(&frame, &st.cfg);
                                    if ev != GestureEvent::None {
                                        (st.post)(ev);
                                    }
                                }
                            }
                        });
                    }
                }
            }
        }
        return LRESULT(0);
    }
    DefWindowProcW(h, msg, w, l)
}

/// Start the observational Precision Touchpad listener if `cfg.enabled` is true.
pub fn start(cfg: GestureConfig, post: Post<GestureEvent>) {
    ENABLED.store(cfg.enabled, Relaxed);
    if !cfg.enabled {
        stop();
        return;
    }
    if THREAD.load(Relaxed) != 0 || STARTING.swap(true, Relaxed) {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    crate::util::thread("touchpad", move || unsafe {
        let class = w!("SmoothTouchpadSink");
        let wc = WNDCLASSW { lpfnWndProc: Some(raw_proc), hInstance: GetModuleHandleW(None).unwrap_or_default().into(), lpszClassName: class, ..Default::default() };
        let _ = RegisterClassW(&wc);
        let Ok(win) = CreateWindowExW(Default::default(), class, w!(""), WS_OVERLAPPED, 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(wc.hInstance), None) else {
            STARTING.store(false, Relaxed);
            let _ = tx.send(());
            return;
        };
        let rid = RAWINPUTDEVICE { usUsagePage: USAGE_PAGE_DIGITIZER, usUsage: USAGE_TOUCH_PAD, dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY, hwndTarget: win };
        if RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32).is_err() {
            let _ = DestroyWindow(win);
            STARTING.store(false, Relaxed);
            let _ = tx.send(());
            return;
        }
        STATE.set(Some(ListenerState { post, cfg, devices: HashMap::new(), assembler: FrameAssembler::default(), recognizer: GestureRecognizer::new() }));
        THREAD.store(GetCurrentThreadId(), Relaxed);
        STARTING.store(false, Relaxed);
        let _ = tx.send(());
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let off = RAWINPUTDEVICE { usUsagePage: USAGE_PAGE_DIGITIZER, usUsage: USAGE_TOUCH_PAD, dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default() };
        let _ = RegisterRawInputDevices(&[off], size_of::<RAWINPUTDEVICE>() as u32);
        let _ = DestroyWindow(win);
        STATE.set(None);
        THREAD.store(0, Relaxed);
    });
    let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
}

/// Stop the listener and release Raw Input registration.
pub fn stop() {
    ENABLED.store(false, Relaxed);
    let t = THREAD.load(Relaxed);
    if t != 0 {
        unsafe {
            let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        // Let the previous sink unregister before a quick re-enable.
        for _ in 0..50 {
            if THREAD.load(Relaxed) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
