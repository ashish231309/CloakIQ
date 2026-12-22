//! Taking the screenshot.
//!
//! The Electron app asks the browser for the display nearest the cursor
//! (`desktopCapturer.getSources` with that display's id), scales the picture
//! to 1600 pixels wide and encodes it as a JPEG. In the Rust app the picture
//! is copied from that display with GDI, and `cloakiq-core` scales and
//! encodes it.
//!
//! The app's own window is not in the picture: the capture exclusion
//! (`SetWindowDisplayAffinity`, in the root of this crate) is what leaves it
//! out, as it does for the Electron app.
//!
//! How a picture is turned into what the AI gets is plain data, so that part
//! is tested on any machine. The calls into GDI are compiled on Windows only.

use std::fmt;

use cloakiq_core::image::{self, ImageError};

/// A picture of a display: `width * height * 4` bytes, four for each pixel
/// from the top row down: blue, green, red, and a byte that is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Frame {
    /// The picture as the encoder takes it: red, green and blue for each
    /// pixel.
    pub fn to_rgb(&self) -> Vec<u8> {
        let mut rgb = Vec::with_capacity(self.bgra.len() / 4 * 3);
        for pixel in self.bgra.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
        }
        rgb
    }

    /// The picture as the AI gets it: a JPEG data URL, at most 1600 pixels
    /// wide.
    pub fn to_data_url(&self) -> Result<String, ImageError> {
        image::screenshot(self.width, self.height, &self.to_rgb())
    }
}

/// Why a display could not be captured. `code` is what `GetLastError`
/// returned for the step that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenError {
    pub step: &'static str,
    pub code: u32,
}

impl ScreenError {
    /// Made by the code that calls Windows, and by the tests of what such
    /// an error says.
    #[cfg(any(windows, test))]
    fn new(step: &'static str, code: u32) -> ScreenError {
        ScreenError { step, code }
    }
}

impl fmt::Display for ScreenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (Windows error {})", self.step, self.code)
    }
}

impl std::error::Error for ScreenError {}

/// Makes the process see every display at its own scale, so that a
/// screenshot has the pixels the display has. Windows refuses once a window
/// has been made, so this is the first thing the app does; the answer says
/// whether Windows accepted it, and an app that is already aware is not
/// changed.
#[cfg(windows)]
pub fn set_dpi_awareness() -> bool {
    /// `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`.
    const PER_MONITOR_AWARE_V2: isize = -4;

    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDpiAwarenessContext(context: isize) -> i32;
    }

    // SAFETY: one argument, no pointers, and it changes a setting of this
    // process that only this call changes.
    unsafe { SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) != 0 }
}

/// A picture of the display nearest the cursor.
#[cfg(windows)]
pub fn capture() -> Result<Frame, ScreenError> {
    gdi::capture()
}

#[cfg(windows)]
mod gdi {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    use super::{Frame, ScreenError};

    type Handle = *mut c_void;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    /// What `GetMonitorInfoW` fills in when it is given the size of this
    /// struct: the display's rectangle, its work area, a flag, and the name
    /// of the device (`\\.\DISPLAY1`) as wide characters.
    #[repr(C)]
    struct MonitorInfo {
        size: u32,
        monitor: Rect,
        work: Rect,
        flags: u32,
        device: [u16; 32],
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        /// Negative for a picture whose first row is the top one.
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        image_size: u32,
        pixels_per_meter_x: i32,
        pixels_per_meter_y: i32,
        colors_used: u32,
        colors_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        /// One colour, which a picture of 32 bits does not use.
        colors: [u32; 1],
    }

    /// The display the point is on, or the nearest one.
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    /// The width and the height of a display, in pixels.
    const HORZRES: i32 = 8;
    const VERTRES: i32 = 10;
    const DIB_RGB_COLORS: u32 = 0;
    /// Copy the source as it is, layered windows included.
    const SRCCOPY: u32 = 0x00CC_0020;
    const CAPTUREBLT: u32 = 0x4000_0000;

    #[link(name = "user32")]
    extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
        fn MonitorFromPoint(point: Point, flags: u32) -> Handle;
        fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateDCW(
            driver: *const u16,
            device: *const u16,
            output: *const u16,
            init: *const c_void,
        ) -> Handle;
        fn GetDeviceCaps(dc: Handle, index: i32) -> i32;
        fn CreateCompatibleDC(dc: Handle) -> Handle;
        fn CreateDIBSection(
            dc: Handle,
            info: *const BitmapInfo,
            usage: u32,
            bits: *mut *mut c_void,
            section: Handle,
            offset: u32,
        ) -> Handle;
        fn SelectObject(dc: Handle, object: Handle) -> Handle;
        fn BitBlt(
            destination: Handle,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            source: Handle,
            source_x: i32,
            source_y: i32,
            raster: u32,
        ) -> i32;
        fn DeleteObject(object: Handle) -> i32;
        fn DeleteDC(dc: Handle) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn capture() -> Result<Frame, ScreenError> {
        // SAFETY: every pointer is to a value on this stack frame that
        // outlives the call, every handle is one this function made and
        // gives back before it returns, and nothing else uses them.
        unsafe {
            let mut cursor = Point { x: 0, y: 0 };
            if GetCursorPos(&mut cursor) == 0 {
                return Err(ScreenError::new(
                    "the cursor position could not be read",
                    GetLastError(),
                ));
            }
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            if monitor.is_null() {
                return Err(ScreenError::new(
                    "the display nearest the cursor could not be found",
                    GetLastError(),
                ));
            }
            let mut info = MonitorInfo {
                size: std::mem::size_of::<MonitorInfo>() as u32,
                monitor: Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                work: Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                flags: 0,
                device: [0; 32],
            };
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return Err(ScreenError::new(
                    "the display could not be described",
                    GetLastError(),
                ));
            }
            // The name is a wide string that ends at the first zero.
            let name: Vec<u16> = info
                .device
                .iter()
                .copied()
                .take_while(|unit| *unit != 0)
                .chain(std::iter::once(0))
                .collect();
            let display = CreateDCW(wide("DISPLAY").as_ptr(), name.as_ptr(), null(), null());
            if display.is_null() {
                return Err(ScreenError::new(
                    "the display could not be opened",
                    GetLastError(),
                ));
            }
            let frame = copy(display);
            DeleteDC(display);
            frame
        }
    }

    /// Copies a display into a picture of its own.
    ///
    /// # Safety
    ///
    /// `display` must be a device context this thread owns.
    unsafe fn copy(display: Handle) -> Result<Frame, ScreenError> {
        let width = GetDeviceCaps(display, HORZRES);
        let height = GetDeviceCaps(display, VERTRES);
        if width <= 0 || height <= 0 {
            return Err(ScreenError::new("the display has no size", GetLastError()));
        }
        let memory = CreateCompatibleDC(display);
        if memory.is_null() {
            return Err(ScreenError::new(
                "a drawing surface could not be made",
                GetLastError(),
            ));
        }
        let info = BitmapInfo {
            header: BitmapInfoHeader {
                size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                width,
                height: -height,
                planes: 1,
                bit_count: 32,
                compression: 0,
                image_size: 0,
                pixels_per_meter_x: 0,
                pixels_per_meter_y: 0,
                colors_used: 0,
                colors_important: 0,
            },
            colors: [0],
        };
        let mut bits: *mut c_void = null_mut();
        let bitmap = CreateDIBSection(memory, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            DeleteDC(memory);
            return Err(ScreenError::new(
                "a picture of the display could not be made",
                GetLastError(),
            ));
        }
        let previous = SelectObject(memory, bitmap);
        if previous.is_null() {
            DeleteObject(bitmap);
            DeleteDC(memory);
            return Err(ScreenError::new(
                "the picture could not be put on the drawing surface",
                GetLastError(),
            ));
        }
        let outcome = if BitBlt(
            memory,
            0,
            0,
            width,
            height,
            display,
            0,
            0,
            SRCCOPY | CAPTUREBLT,
        ) == 0
        {
            Err(ScreenError::new(
                "the display could not be copied",
                GetLastError(),
            ))
        } else {
            Ok(Frame {
                width: width as u32,
                height: height as u32,
                // The bits belong to the bitmap, which is about to go.
                bgra: std::slice::from_raw_parts(
                    bits as *const u8,
                    width as usize * height as usize * 4,
                )
                .to_vec(),
            })
        };
        // A bitmap that is selected into a surface cannot be deleted, so
        // what was there before goes back first.
        SelectObject(memory, previous);
        DeleteObject(bitmap);
        DeleteDC(memory);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture `width` by `height`, each pixel's colour taken from its
    /// place, so that a channel that ends up in the wrong one shows.
    fn frame(width: u32, height: u32) -> Frame {
        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                bgra.extend_from_slice(&[
                    (x * 7 + y * 3) as u8,
                    (x * 5 + y * 11) as u8,
                    (x * 13 + y * 17) as u8,
                    (x + y) as u8,
                ]);
            }
        }
        Frame {
            width,
            height,
            bgra,
        }
    }

    /// The bytes of the data URL's picture.
    fn jpeg_of(url: &str) -> Vec<u8> {
        const PREFIX: &str = "data:image/jpeg;base64,";
        assert!(url.starts_with(PREFIX), "{url:.40}");
        let text = &url[PREFIX.len()..];
        assert_eq!(text.len() % 4, 0, "base64 comes in fours");
        let value = |byte: u8| match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 0,
            other => panic!("not base64: {other}"),
        };
        let mut out = Vec::new();
        for four in text.as_bytes().as_chunks::<4>().0 {
            let bits = u32::from(value(four[0])) << 18
                | u32::from(value(four[1])) << 12
                | u32::from(value(four[2])) << 6
                | u32::from(value(four[3]));
            out.push((bits >> 16) as u8);
            if four[2] != b'=' {
                out.push((bits >> 8) as u8);
            }
            if four[3] != b'=' {
                out.push(bits as u8);
            }
        }
        out
    }

    #[test]
    fn a_picture_becomes_red_green_blue() {
        let square = Frame {
            width: 2,
            height: 2,
            bgra: vec![
                1, 2, 3, 4, //
                5, 6, 7, 8, //
                9, 10, 11, 12, //
                13, 14, 15, 16, //
            ],
        };
        assert_eq!(
            square.to_rgb(),
            vec![3, 2, 1, 7, 6, 5, 11, 10, 9, 15, 14, 13]
        );
        // The fourth byte is not part of the picture, whatever it holds.
        assert_eq!(frame(3, 2).to_rgb().len(), 3 * 2 * 3);
    }

    #[test]
    fn a_picture_wider_than_sixteen_hundred_is_made_narrower() {
        let url = frame(1920, 1080).to_data_url().expect("a screenshot");
        assert_eq!(image::jpeg_size(&jpeg_of(&url)), Some((1600, 900)));
        // What is not wider than that is sent as it is.
        let url = frame(320, 200).to_data_url().expect("a screenshot");
        assert_eq!(image::jpeg_size(&jpeg_of(&url)), Some((320, 200)));
        // And a display with a strange shape keeps it.
        let url = frame(2560, 400).to_data_url().expect("a screenshot");
        assert_eq!(image::jpeg_size(&jpeg_of(&url)), Some((1600, 250)));
    }

    #[test]
    fn a_picture_whose_bytes_are_not_its_size_is_refused() {
        // Two pixels of colour for a picture of four.
        let error = Frame {
            width: 2,
            height: 2,
            bgra: vec![0; 8],
        }
        .to_data_url()
        .expect_err("not a picture");
        assert!(error.to_string().contains("needs 12 bytes"), "{error}");
        let empty = Frame {
            width: 0,
            height: 0,
            bgra: Vec::new(),
        };
        assert!(empty.to_data_url().is_err());
    }

    #[test]
    fn an_error_says_what_failed_and_with_which_code() {
        let error = ScreenError::new("the display could not be opened", 6);
        assert_eq!(
            error.to_string(),
            "the display could not be opened (Windows error 6)"
        );
    }

    /// On Windows, with a real display: the picture has the size of the
    /// display, and is a JPEG the encoder made.
    #[cfg(windows)]
    #[test]
    fn the_display_nearest_the_cursor_can_be_captured() {
        let frame = capture().expect("a screenshot");
        assert!(frame.width >= 640, "{} pixels wide", frame.width);
        assert!(frame.height >= 480, "{} pixels high", frame.height);
        assert_eq!(
            frame.bgra.len(),
            frame.width as usize * frame.height as usize * 4
        );
        let url = frame.to_data_url().expect("a JPEG");
        let (width, height) = image::jpeg_size(&jpeg_of(&url)).expect("a JPEG");
        assert_eq!(width, frame.width.min(1600));
        assert!(height >= 1 && height <= frame.height);
        // A second capture works as well: nothing is left behind.
        let again = capture().expect("a second screenshot");
        assert_eq!((again.width, again.height), (frame.width, frame.height));
    }
}
