use crate::{CaptureError, CaptureTarget, CapturedFrame};
use sls_protocol::{MouseButton, RemoteInputEvent};
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsIconic,
    IsWindow, IsWindowVisible, SM_CXSCREEN, SM_CYSCREEN,
};

const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..copied as usize]);
    if title.trim().is_empty() {
        return BOOL(1);
    }

    let targets = &mut *(lparam.0 as *mut Vec<CaptureTarget>);
    targets.push(CaptureTarget {
        id: hwnd.0 as isize,
        title,
        is_full_screen: false,
    });
    BOOL(1)
}

pub fn list_capture_targets() -> Vec<CaptureTarget> {
    let mut targets = vec![CaptureTarget {
        id: 0,
        title: "Primary Screen (Full Display)".to_string(),
        is_full_screen: true,
    }];
    unsafe {
        let ptr = &mut targets as *mut Vec<CaptureTarget> as isize;
        let _ = EnumWindows(Some(enum_windows_proc), LPARAM(ptr));
    }
    targets
}

fn target_rect(target: &CaptureTarget) -> Result<RECT, CaptureError> {
    unsafe {
        if target.is_full_screen || target.id == 0 {
            let w = GetSystemMetrics(SM_CXSCREEN);
            let h = GetSystemMetrics(SM_CYSCREEN);
            return Ok(RECT {
                left: 0,
                top: 0,
                right: w.max(1),
                bottom: h.max(1),
            });
        }
        let hwnd = HWND(target.id as *mut c_void);
        if !IsWindow(hwnd).as_bool() {
            return Err(CaptureError::WindowNotFound);
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect)
            .map_err(|e| CaptureError::Backend(format!("GetWindowRect failed: {e}")))?;
        Ok(rect)
    }
}

pub fn capture_frame(target: &CaptureTarget) -> Result<CapturedFrame, CaptureError> {
    let rect = target_rect(target)?;
    let width = (rect.right - rect.left).max(1);
    let height = (rect.bottom - rect.top).max(1);

    unsafe {
        let hwnd = if target.is_full_screen || target.id == 0 {
            HWND::default()
        } else {
            HWND(target.id as *mut c_void)
        };

        let hdc_screen = GetDC(HWND::default());
        if hdc_screen.is_invalid() {
            return Err(CaptureError::Backend("GetDC returned null".to_string()));
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let hbm = CreateCompatibleBitmap(hdc_screen, width, height);
        let old_obj = SelectObject(hdc_mem, hbm);

        let captured_ok = if !target.is_full_screen && target.id != 0 {
            // PrintWindow with PW_RENDERFULLCONTENT captures hardware-accelerated windows
            // even when partially occluded. Fall back to BitBlt if it returns false.
            let pw = PrintWindow(hwnd, hdc_mem, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT));
            if pw.as_bool() {
                true
            } else {
                BitBlt(
                    hdc_mem, 0, 0, width, height, hdc_screen, rect.left, rect.top, SRCCOPY,
                )
                .is_ok()
            }
        } else {
            BitBlt(
                hdc_mem, 0, 0, width, height, hdc_screen, rect.left, rect.top, SRCCOPY,
            )
            .is_ok()
        };

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = if captured_ok {
            GetDIBits(
                hdc_mem,
                hbm,
                0,
                height as u32,
                Some(bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(hbm);
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(HWND::default(), hdc_screen);

        if lines == 0 {
            return Err(CaptureError::Backend(
                "GetDIBits returned 0 lines".to_string(),
            ));
        }

        // Convert BGRA -> tightly packed RGB24, downscaling 2x if width > 1280
        // to keep UDP packet bursts small and end-to-end LAN latency ultra-low.
        let src_w = width as usize;
        let src_h = height as usize;
        let (out_w, out_h, rgb) = if src_w > 1280 && src_h >= 2 {
            let dw = src_w / 2;
            let dh = src_h / 2;
            let mut out = Vec::with_capacity(dw * dh * 3);
            for y in 0..dh {
                let row_offset = (y * 2) * src_w * 4;
                for x in 0..dw {
                    let idx = row_offset + (x * 2) * 4;
                    out.push(bgra[idx + 2]); // R
                    out.push(bgra[idx + 1]); // G
                    out.push(bgra[idx]); // B
                }
            }
            (dw as u16, dh as u16, out)
        } else {
            let mut out = Vec::with_capacity(src_w * src_h * 3);
            for px in bgra.chunks_exact(4) {
                out.push(px[2]); // R
                out.push(px[1]); // G
                out.push(px[0]); // B
            }
            (width as u16, height as u16, out)
        };

        Ok(CapturedFrame {
            width: out_w,
            height: out_h,
            rgb,
        })
    }
}

fn normalized_to_abs_screen(
    target: &CaptureTarget,
    nx: f32,
    ny: f32,
) -> Result<(i32, i32), CaptureError> {
    let rect = target_rect(target)?;
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1) as f64;
    let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1) as f64;

    let target_x =
        rect.left as f64 + (nx.clamp(0.0, 1.0) as f64) * ((rect.right - rect.left).max(1) as f64);
    let target_y =
        rect.top as f64 + (ny.clamp(0.0, 1.0) as f64) * ((rect.bottom - rect.top).max(1) as f64);

    // Win32 SendInput MOUSEEVENTF_ABSOLUTE uses 0..=65535 normalized screen space.
    let abs_x = ((target_x * 65535.0) / screen_w).round() as i32;
    let abs_y = ((target_y * 65535.0) / screen_h).round() as i32;
    Ok((abs_x.clamp(0, 65535), abs_y.clamp(0, 65535)))
}

fn send_mouse(
    dx: i32,
    dy: i32,
    mouse_data: u32,
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(&[input], size_of::<INPUT>() as i32);
    }
}

pub fn inject_input(target: &CaptureTarget, event: &RemoteInputEvent) -> Result<(), CaptureError> {
    match event {
        RemoteInputEvent::PointerMove { x, y } => {
            let (dx, dy) = normalized_to_abs_screen(target, *x, *y)?;
            send_mouse(dx, dy, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE);
        }
        RemoteInputEvent::PointerDown { x, y, button } => {
            let (dx, dy) = normalized_to_abs_screen(target, *x, *y)?;
            let btn_flag = match button {
                MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
                MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
                MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
            };
            send_mouse(
                dx,
                dy,
                0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | btn_flag,
            );
        }
        RemoteInputEvent::PointerUp { x, y, button } => {
            let (dx, dy) = normalized_to_abs_screen(target, *x, *y)?;
            let btn_flag = match button {
                MouseButton::Left => MOUSEEVENTF_LEFTUP,
                MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
            };
            send_mouse(
                dx,
                dy,
                0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | btn_flag,
            );
        }
        RemoteInputEvent::Scroll {
            x,
            y,
            delta_x,
            delta_y,
        } => {
            let (dx, dy) = normalized_to_abs_screen(target, *x, *y)?;
            send_mouse(dx, dy, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE);
            if delta_y.abs() > 0.01 {
                let wheel = (*delta_y * 120.0).round() as i32 as u32;
                send_mouse(0, 0, wheel, MOUSEEVENTF_WHEEL);
            }
            if delta_x.abs() > 0.01 {
                let hwheel = (*delta_x * 120.0).round() as i32 as u32;
                send_mouse(0, 0, hwheel, MOUSEEVENTF_HWHEEL);
            }
        }
        RemoteInputEvent::TextInput { text } => {
            let mut inputs = Vec::with_capacity(text.len() * 2);
            for unit in text.encode_utf16() {
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0),
                            wScan: unit,
                            dwFlags: KEYEVENTF_UNICODE,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0),
                            wScan: unit,
                            dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
            if !inputs.is_empty() {
                unsafe {
                    SendInput(&inputs, size_of::<INPUT>() as i32);
                }
            }
        }
        RemoteInputEvent::KeyDown { key } | RemoteInputEvent::KeyUp { key } => {
            let is_up = matches!(event, RemoteInputEvent::KeyUp { .. });
            if let Some(vk) = map_key_name_to_vk(key) {
                let input = INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(vk),
                            wScan: 0,
                            dwFlags: if is_up {
                                KEYEVENTF_KEYUP
                            } else {
                                Default::default()
                            },
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                unsafe {
                    SendInput(&[input], size_of::<INPUT>() as i32);
                }
            }
        }
    }
    Ok(())
}

fn map_key_name_to_vk(key: &str) -> Option<u16> {
    match key {
        "Enter" => Some(0x0D),
        "Backspace" => Some(0x08),
        "Tab" => Some(0x09),
        "Escape" => Some(0x1B),
        "Space" => Some(0x20),
        "ArrowLeft" => Some(0x25),
        "ArrowUp" => Some(0x26),
        "ArrowRight" => Some(0x27),
        "ArrowDown" => Some(0x28),
        "Delete" => Some(0x2E),
        "Home" => Some(0x24),
        "End" => Some(0x23),
        "PageUp" => Some(0x21),
        "PageDown" => Some(0x22),
        _ => None,
    }
}
