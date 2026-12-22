//! Capturing what the computer is playing.
//!
//! The Electron app asks the browser for the system audio
//! (`getDisplayMedia` with a video track it then stops) and gets a track of
//! whatever the default playback device plays. In the Rust app the capture
//! is WASAPI's loopback mode on that same device: the samples of the
//! device's mix, as they are played.
//!
//! How the samples are stored is read from the device's own format
//! description ([`Format`]), which is plain data, so that part is tested on
//! any machine. The calls into the audio stack are compiled on Windows only.

use std::fmt;

/// How one sample is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    /// 32-bit IEEE floating point, the usual format of a Windows mix.
    Float32,
    /// 16-bit signed integer.
    Int16,
    /// 32-bit signed integer.
    Int32,
}

impl SampleKind {
    /// The bytes one sample takes.
    pub fn bytes(self) -> usize {
        match self {
            SampleKind::Float32 | SampleKind::Int32 => 4,
            SampleKind::Int16 => 2,
        }
    }

    /// One sample as a number between -1 and 1.
    pub fn sample(self, bytes: &[u8]) -> f32 {
        match self {
            SampleKind::Float32 => {
                let value = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                if value.is_finite() {
                    value
                } else {
                    0.0
                }
            }
            SampleKind::Int16 => i16::from_le_bytes([bytes[0], bytes[1]]) as f32 / 32_768.0,
            SampleKind::Int32 => {
                i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32
                    / 2_147_483_648.0
            }
        }
    }
}

/// The format of a capture: its rate, its channels and how a sample is
/// stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Samples per second.
    pub sample_rate: u32,
    /// How many channels one frame holds.
    pub channels: u16,
    pub kind: SampleKind,
}

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// The bytes of a `WAVEFORMATEX`.
pub const WAVE_FORMAT_EX_BYTES: usize = 18;
/// The bytes of a `WAVEFORMATEXTENSIBLE`, the form Windows usually gives.
pub const WAVE_FORMAT_EXTENSIBLE_BYTES: usize = 40;

/// What follows the first four bytes of `KSDATAFORMAT_SUBTYPE_PCM` and of
/// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`: `0000-0010-8000-00AA00389B71`.
const SUBTYPE_TAIL: [u8; 12] = [
    0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

impl Format {
    /// The bytes of one frame: every channel once.
    pub fn frame_bytes(&self) -> usize {
        self.channels as usize * self.kind.bytes()
    }

    /// Reads a `WAVEFORMATEX` (18 bytes) or a `WAVEFORMATEXTENSIBLE` (40
    /// bytes) as the device wrote it: little-endian, packed. `None` when
    /// the format is not one this app can read (24-bit samples, for one).
    pub fn from_wave_format(bytes: &[u8]) -> Option<Format> {
        if bytes.len() < WAVE_FORMAT_EX_BYTES {
            return None;
        }
        let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let mut tag = word(0);
        let channels = word(2);
        let sample_rate = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let mut bits = word(14);
        if tag == WAVE_FORMAT_EXTENSIBLE {
            if bytes.len() < WAVE_FORMAT_EXTENSIBLE_BYTES {
                return None;
            }
            let data1 = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
            if bytes[28..40] != SUBTYPE_TAIL {
                return None;
            }
            tag = match data1 {
                1 => WAVE_FORMAT_PCM,
                3 => WAVE_FORMAT_IEEE_FLOAT,
                _ => return None,
            };
            // The container may be wider than the samples in it.
            let valid = word(18);
            if valid != 0 {
                bits = valid;
            }
        }
        let kind = match (tag, bits) {
            (WAVE_FORMAT_PCM, 16) => SampleKind::Int16,
            (WAVE_FORMAT_PCM, 32) => SampleKind::Int32,
            (WAVE_FORMAT_IEEE_FLOAT, 32) => SampleKind::Float32,
            _ => return None,
        };
        if channels == 0 || sample_rate == 0 {
            return None;
        }
        Some(Format {
            sample_rate,
            channels,
            kind,
        })
    }

    /// The frames in `bytes`, mixed down to mono. A packet the device
    /// marked as silent is silence whatever its bytes hold. `None` when
    /// `bytes` is not a whole number of frames.
    pub fn to_mono(&self, bytes: &[u8], silent: bool) -> Option<Vec<f32>> {
        let frame = self.frame_bytes();
        if frame == 0 || !bytes.len().is_multiple_of(frame) {
            return None;
        }
        let frames = bytes.len() / frame;
        if silent {
            return Some(vec![0.0; frames]);
        }
        let mut mono = Vec::with_capacity(frames);
        for one in bytes.chunks_exact(frame) {
            let sum: f32 = one
                .chunks_exact(self.kind.bytes())
                .map(|sample| self.kind.sample(sample))
                .sum();
            mono.push(sum / self.channels as f32);
        }
        Some(mono)
    }
}

/// There is no such device.
const ERROR_NOT_FOUND: i32 = 1168;
/// The same, as an HRESULT: there is no default playback device.
const E_NOTFOUND: i32 = 0x8007_0490u32 as i32;
/// The audio devices are not registered at all: no audio stack.
const REGDB_E_CLASSNOTREG: i32 = 0x8004_0154u32 as i32;
/// The device that was open has gone away.
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004u32 as i32;
/// The audio service is not running.
const AUDCLNT_E_SERVICE_NOT_RUNNING: i32 = 0x8889_0007u32 as i32;

/// Why the capture could not be opened or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioError {
    /// What was being done, in words a user can read.
    pub step: &'static str,
    /// The code Windows reported, or 0 when there is none.
    pub code: i32,
}

impl AudioError {
    pub fn new(step: &'static str, code: i32) -> AudioError {
        AudioError { step, code }
    }

    /// The machine has no playback device to capture, or nothing to ask:
    /// no audio service, or a device that has gone away.
    pub fn is_unavailable(&self) -> bool {
        matches!(
            self.code,
            ERROR_NOT_FOUND
                | E_NOTFOUND
                | REGDB_E_CLASSNOTREG
                | AUDCLNT_E_DEVICE_INVALIDATED
                | AUDCLNT_E_SERVICE_NOT_RUNNING
        )
    }
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.code == 0 {
            f.write_str(self.step)
        } else {
            write!(f, "{} (Windows error 0x{:08x})", self.step, self.code)
        }
    }
}

impl std::error::Error for AudioError {}

/// The loopback capture of the default playback device.
#[cfg(windows)]
pub struct Loopback {
    enumerator: *mut std::ffi::c_void,
    device: *mut std::ffi::c_void,
    client: *mut std::ffi::c_void,
    capture: *mut std::ffi::c_void,
    event: *mut std::ffi::c_void,
    format: Format,
    event_driven: bool,
    uninitialize: bool,
}

#[cfg(windows)]
mod wasapi {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::time::Duration;

    use super::{AudioError, Format, Loopback, WAVE_FORMAT_EXTENSIBLE_BYTES, WAVE_FORMAT_EX_BYTES};

    type Handle = *mut c_void;

    /// A COM interface identifier.
    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
        Guid {
            data1,
            data2,
            data3,
            data4,
        }
    }

    // {BCDE0395-E52F-467C-8E3D-C4579291692E}
    const CLSID_MMDEVICEENUMERATOR: Guid = guid(
        0xBCDE_0395,
        0xE52F,
        0x467C,
        [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
    );
    // {A95664D2-9614-4F35-A746-DE8DB63617E6}
    const IID_IMMDEVICEENUMERATOR: Guid = guid(
        0xA956_64D2,
        0x9614,
        0x4F35,
        [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
    );
    // {1CB9AD4C-DBFA-4C32-B178-C2F568A703B2}
    const IID_IAUDIOCLIENT: Guid = guid(
        0x1CB9_AD4C,
        0xDBFA,
        0x4C32,
        [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
    );
    // {C8ADBD64-E71E-48A0-A4DE-185C395CD317}
    const IID_IAUDIOCAPTURECLIENT: Guid = guid(
        0xC8AD_BD64,
        0xE71E,
        0x48A0,
        [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
    );

    const COINIT_MULTITHREADED: u32 = 0x2;
    const CLSCTX_ALL: u32 = 0x17;
    /// The playback devices, and the role "what the user hears".
    const E_RENDER: u32 = 0;
    const E_CONSOLE: u32 = 0;
    const AUDCLNT_SHAREMODE_SHARED: u32 = 0;
    const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
    const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
    const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface: unsafe extern "system" fn(Handle, *const Guid, *mut Handle) -> i32,
        add_ref: unsafe extern "system" fn(Handle) -> u32,
        release: unsafe extern "system" fn(Handle) -> u32,
    }

    #[repr(C)]
    struct IMMDeviceEnumeratorVtbl {
        base: IUnknownVtbl,
        enum_audio_endpoints: unsafe extern "system" fn(Handle, u32, u32, *mut Handle) -> i32,
        get_default_audio_endpoint: unsafe extern "system" fn(Handle, u32, u32, *mut Handle) -> i32,
        get_device: unsafe extern "system" fn(Handle, *const u16, *mut Handle) -> i32,
        register_notification: unsafe extern "system" fn(Handle, Handle) -> i32,
        unregister_notification: unsafe extern "system" fn(Handle, Handle) -> i32,
    }

    #[repr(C)]
    struct IMMDeviceVtbl {
        base: IUnknownVtbl,
        activate: unsafe extern "system" fn(Handle, *const Guid, u32, Handle, *mut Handle) -> i32,
        open_property_store: unsafe extern "system" fn(Handle, u32, *mut Handle) -> i32,
        get_id: unsafe extern "system" fn(Handle, *mut *mut u16) -> i32,
        get_state: unsafe extern "system" fn(Handle, *mut u32) -> i32,
    }

    #[repr(C)]
    struct IAudioClientVtbl {
        base: IUnknownVtbl,
        initialize:
            unsafe extern "system" fn(Handle, u32, u32, i64, i64, Handle, *const Guid) -> i32,
        get_buffer_size: unsafe extern "system" fn(Handle, *mut u32) -> i32,
        get_stream_latency: unsafe extern "system" fn(Handle, *mut i64) -> i32,
        get_current_padding: unsafe extern "system" fn(Handle, *mut u32) -> i32,
        is_format_supported: unsafe extern "system" fn(Handle, u32, Handle, *mut Handle) -> i32,
        get_mix_format: unsafe extern "system" fn(Handle, *mut Handle) -> i32,
        get_device_period: unsafe extern "system" fn(Handle, *mut i64, *mut i64) -> i32,
        start: unsafe extern "system" fn(Handle) -> i32,
        stop: unsafe extern "system" fn(Handle) -> i32,
        reset: unsafe extern "system" fn(Handle) -> i32,
        set_event_handle: unsafe extern "system" fn(Handle, Handle) -> i32,
        get_service: unsafe extern "system" fn(Handle, *const Guid, *mut Handle) -> i32,
    }

    #[repr(C)]
    struct IAudioCaptureClientVtbl {
        base: IUnknownVtbl,
        get_buffer: unsafe extern "system" fn(
            Handle,
            *mut *mut u8,
            *mut u32,
            *mut u32,
            *mut u64,
            *mut u64,
        ) -> i32,
        release_buffer: unsafe extern "system" fn(Handle, u32) -> i32,
        get_next_packet_size: unsafe extern "system" fn(Handle, *mut u32) -> i32,
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: Handle, flags: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            class: *const Guid,
            outer: Handle,
            context: u32,
            interface: *const Guid,
            out: *mut Handle,
        ) -> i32;
        fn CoTaskMemFree(memory: Handle);
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateEventW(
            attributes: Handle,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> Handle;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    /// The vtable of a COM object.
    ///
    /// # Safety
    ///
    /// `object` must be a live object whose first field is a `T`.
    unsafe fn vtable<T>(object: Handle) -> &'static T {
        let table = *(object as *const *const T);
        &*table
    }

    /// Gives an interface back.
    ///
    /// # Safety
    ///
    /// `object` must be an interface this app owns, and not used again.
    unsafe fn release(object: Handle) {
        if !object.is_null() {
            (vtable::<IUnknownVtbl>(object).release)(object);
        }
    }

    /// The handles a call needs, closed unless the call hands them on.
    struct Owned {
        enumerator: Handle,
        device: Handle,
        client: Handle,
        capture: Handle,
        event: Handle,
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: every handle is one this app owns and is giving back.
            unsafe {
                release(self.capture);
                release(self.client);
                release(self.device);
                release(self.enumerator);
                if !self.event.is_null() {
                    CloseHandle(self.event);
                }
            }
        }
    }

    impl Loopback {
        /// Opens the loopback capture of the default playback device.
        pub fn open() -> Result<Loopback, AudioError> {
            // SAFETY: no arguments, and the result is only used to decide
            // whether this call has to be undone.
            let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
            // S_OK or S_FALSE: COM is initialised for this thread, and every
            // call that succeeds is undone by one CoUninitialize.
            let uninitialize = hr == 0 || hr == 1;
            match Self::open_device() {
                Ok(mut loopback) => {
                    loopback.uninitialize = uninitialize;
                    Ok(loopback)
                }
                Err(error) => {
                    if uninitialize {
                        // SAFETY: balances the CoInitializeEx above.
                        unsafe { CoUninitialize() };
                    }
                    Err(error)
                }
            }
        }

        /// An audio client for the device, which the caller owns.
        unsafe fn activate(device: Handle) -> Result<Handle, AudioError> {
            let mut client = null_mut();
            let hr = (vtable::<IMMDeviceVtbl>(device).activate)(
                device,
                &IID_IAUDIOCLIENT,
                CLSCTX_ALL,
                null_mut(),
                &mut client,
            );
            if hr < 0 {
                return Err(AudioError::new(
                    "the playback device could not be opened",
                    hr,
                ));
            }
            Ok(client)
        }

        fn open_device() -> Result<Loopback, AudioError> {
            let mut owned = Owned {
                enumerator: null_mut(),
                device: null_mut(),
                client: null_mut(),
                capture: null_mut(),
                event: null_mut(),
            };
            // What the unsafe block below finds out.
            let format;
            let event_driven;
            // SAFETY: the identifiers are constants, every out parameter
            // points at a local that outlives the call, and every handle is
            // released by `Owned` unless it is handed to the capture.
            unsafe {
                let hr = CoCreateInstance(
                    &CLSID_MMDEVICEENUMERATOR,
                    null_mut(),
                    CLSCTX_ALL,
                    &IID_IMMDEVICEENUMERATOR,
                    &mut owned.enumerator,
                );
                if hr < 0 {
                    return Err(AudioError::new("the audio devices could not be listed", hr));
                }
                let hr = (vtable::<IMMDeviceEnumeratorVtbl>(owned.enumerator)
                    .get_default_audio_endpoint)(
                    owned.enumerator,
                    E_RENDER,
                    E_CONSOLE,
                    &mut owned.device,
                );
                if hr < 0 {
                    return Err(AudioError::new(
                        "there is no default playback device to capture",
                        hr,
                    ));
                }
                owned.client = Self::activate(owned.device)?;
                let mut wave = null_mut();
                let hr = (vtable::<IAudioClientVtbl>(owned.client).get_mix_format)(
                    owned.client,
                    &mut wave,
                );
                if hr < 0 {
                    return Err(AudioError::new(
                        "the format of the playback device could not be read",
                        hr,
                    ));
                }
                // The device wrote a WAVEFORMATEX, or the extensible form
                // that starts with one.
                let head = std::slice::from_raw_parts(wave as *const u8, WAVE_FORMAT_EX_BYTES);
                let length = if u16::from_le_bytes([head[0], head[1]]) == 0xFFFE {
                    WAVE_FORMAT_EXTENSIBLE_BYTES
                } else {
                    WAVE_FORMAT_EX_BYTES
                };
                let parsed =
                    Format::from_wave_format(std::slice::from_raw_parts(wave as *const u8, length));
                format = match parsed {
                    Some(format) => format,
                    None => {
                        CoTaskMemFree(wave);
                        return Err(AudioError::new(
                            "the playback device plays a format this app cannot read",
                            0,
                        ));
                    }
                };
                let initialize = |client: Handle, flags: u32| {
                    (vtable::<IAudioClientVtbl>(client).initialize)(
                        client,
                        AUDCLNT_SHAREMODE_SHARED,
                        flags,
                        0,
                        0,
                        wave,
                        null(),
                    )
                };
                let mut hr = initialize(
                    owned.client,
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                );
                // Not every device signals a loopback stream. Without the
                // event the capture is polled instead, and a client that
                // was initialised wrongly is replaced rather than reused.
                event_driven = hr >= 0;
                if !event_driven {
                    release(owned.client);
                    owned.client = null_mut();
                    owned.client = Self::activate(owned.device)?;
                    hr = initialize(owned.client, AUDCLNT_STREAMFLAGS_LOOPBACK);
                }
                CoTaskMemFree(wave);
                if hr < 0 {
                    return Err(AudioError::new(
                        "the playback device could not be captured",
                        hr,
                    ));
                }
                if event_driven {
                    owned.event = CreateEventW(null_mut(), 0, 0, null());
                    if owned.event.is_null() {
                        return Err(AudioError::new("the capture could not be started", 0));
                    }
                    let hr = (vtable::<IAudioClientVtbl>(owned.client).set_event_handle)(
                        owned.client,
                        owned.event,
                    );
                    if hr < 0 {
                        return Err(AudioError::new("the capture could not be started", hr));
                    }
                }
                let hr = (vtable::<IAudioClientVtbl>(owned.client).get_service)(
                    owned.client,
                    &IID_IAUDIOCAPTURECLIENT,
                    &mut owned.capture,
                );
                if hr < 0 {
                    return Err(AudioError::new("the capture could not be started", hr));
                }
                let hr = (vtable::<IAudioClientVtbl>(owned.client).start)(owned.client);
                if hr < 0 {
                    return Err(AudioError::new("the capture could not be started", hr));
                }
            }
            let loopback = Loopback {
                enumerator: owned.enumerator,
                device: owned.device,
                client: owned.client,
                capture: owned.capture,
                event: owned.event,
                format,
                event_driven,
                uninitialize: false,
            };
            // The handles now belong to the capture.
            std::mem::forget(owned);
            Ok(loopback)
        }

        /// The format the device plays in.
        pub fn format(&self) -> Format {
            self.format
        }

        /// Waits up to `wait` for audio and returns everything that has
        /// arrived since the last call, mixed to mono at the device's rate.
        /// An empty vector means nothing was played in that time.
        pub fn read(&mut self, wait: Duration) -> Result<Vec<f32>, AudioError> {
            if self.event_driven {
                let milliseconds = wait.as_millis().min(u32::MAX as u128) as u32;
                // SAFETY: the event is one this capture owns.
                unsafe { WaitForSingleObject(self.event, milliseconds) };
            } else {
                std::thread::sleep(wait);
            }
            let mut mono = Vec::new();
            loop {
                let mut frames = 0u32;
                // SAFETY: the capture interface is live, and every out
                // parameter points at a local that outlives the call.
                let hr = unsafe {
                    (vtable::<IAudioCaptureClientVtbl>(self.capture).get_next_packet_size)(
                        self.capture,
                        &mut frames,
                    )
                };
                if hr < 0 {
                    return Err(AudioError::new("the capture could not be read", hr));
                }
                if frames == 0 {
                    break;
                }
                let mut data = null_mut();
                let mut flags = 0u32;
                // SAFETY: as above. The device keeps the bytes until they
                // are released, so they are read before the release.
                let hr = unsafe {
                    let capture = vtable::<IAudioCaptureClientVtbl>(self.capture);
                    let hr = (capture.get_buffer)(
                        self.capture,
                        &mut data,
                        &mut frames,
                        &mut flags,
                        null_mut(),
                        null_mut(),
                    );
                    if hr >= 0 {
                        if flags & AUDCLNT_BUFFERFLAGS_SILENT != 0 || data.is_null() {
                            mono.resize(mono.len() + frames as usize, 0.0);
                        } else if let Some(samples) = self.format.to_mono(
                            std::slice::from_raw_parts(
                                data,
                                frames as usize * self.format.frame_bytes(),
                            ),
                            false,
                        ) {
                            mono.extend_from_slice(&samples);
                        }
                        (capture.release_buffer)(self.capture, frames)
                    } else {
                        hr
                    }
                };
                if hr < 0 {
                    return Err(AudioError::new("the capture could not be read", hr));
                }
            }
            Ok(mono)
        }
    }

    impl Drop for Loopback {
        fn drop(&mut self) {
            // SAFETY: every handle is one this capture owns, and none is
            // used again.
            unsafe {
                if !self.client.is_null() {
                    (vtable::<IAudioClientVtbl>(self.client).stop)(self.client);
                }
                release(self.capture);
                release(self.client);
                release(self.device);
                release(self.enumerator);
                if !self.event.is_null() {
                    CloseHandle(self.event);
                }
                if self.uninitialize {
                    CoUninitialize();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `WAVEFORMATEX` as the device writes it.
    fn wave_format(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
        let block_align = channels * bits / 8;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * block_align as u32).to_le_bytes());
        bytes.extend_from_slice(&block_align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes
    }

    /// The same, in the extensible form: a sub-format identifier after it.
    fn extensible(channels: u16, rate: u32, bits: u16, valid: u16, subtype: u32) -> Vec<u8> {
        let mut bytes = wave_format(0xFFFE, channels, rate, bits);
        bytes.extend_from_slice(&valid.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&subtype.to_le_bytes());
        bytes.extend_from_slice(&SUBTYPE_TAIL);
        bytes
    }

    #[test]
    fn the_usual_mix_format_is_read() {
        let bytes = wave_format(3, 2, 48_000, 32);
        assert_eq!(bytes.len(), WAVE_FORMAT_EX_BYTES);
        let format = Format::from_wave_format(&bytes).expect("a format");
        assert_eq!(
            format,
            Format {
                sample_rate: 48_000,
                channels: 2,
                kind: SampleKind::Float32,
            }
        );
        assert_eq!(format.frame_bytes(), 8);

        let format = Format::from_wave_format(&wave_format(1, 1, 44_100, 16)).expect("a format");
        assert_eq!(format.kind, SampleKind::Int16);
        assert_eq!(format.frame_bytes(), 2);
    }

    #[test]
    fn the_extensible_form_is_read_through_its_sub_format() {
        let bytes = extensible(2, 48_000, 32, 32, 3);
        assert_eq!(bytes.len(), WAVE_FORMAT_EXTENSIBLE_BYTES);
        let format = Format::from_wave_format(&bytes).expect("a format");
        assert_eq!(format.kind, SampleKind::Float32);

        let format = Format::from_wave_format(&extensible(6, 44_100, 32, 32, 1)).expect("a format");
        assert_eq!(format.kind, SampleKind::Int32);
        assert_eq!(format.channels, 6);

        // 24-bit samples in a 32-bit container are not something this app
        // reads.
        assert!(Format::from_wave_format(&extensible(2, 48_000, 32, 24, 1)).is_none());
        assert!(Format::from_wave_format(&extensible(2, 48_000, 16, 16, 0x55)).is_none());
    }

    #[test]
    fn a_format_that_is_not_one_is_refused() {
        assert!(Format::from_wave_format(&[]).is_none());
        assert!(Format::from_wave_format(&wave_format(3, 2, 48_000, 32)[..17]).is_none());
        assert!(Format::from_wave_format(&wave_format(3, 2, 48_000, 16)).is_none());
        assert!(Format::from_wave_format(&wave_format(1, 2, 48_000, 24)).is_none());
        assert!(Format::from_wave_format(&wave_format(0xFFFE, 2, 48_000, 32)).is_none());
        assert!(Format::from_wave_format(&wave_format(1, 0, 48_000, 16)).is_none());
        assert!(Format::from_wave_format(&wave_format(1, 2, 0, 16)).is_none());
    }

    #[test]
    fn frames_are_mixed_to_mono() {
        let format = Format {
            sample_rate: 48_000,
            channels: 2,
            kind: SampleKind::Float32,
        };
        let mut bytes = Vec::new();
        for sample in [1.0f32, 0.0, -1.0, 1.0, 0.5, 0.25] {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        assert_eq!(
            format.to_mono(&bytes, false).expect("the frames"),
            vec![0.5, 0.0, 0.375]
        );
        // A frame that is cut short is not a frame.
        assert!(format.to_mono(&bytes[..20], false).is_none());
        assert!(format.to_mono(&bytes[..4], false).is_none());
        assert_eq!(format.to_mono(&[], false), Some(Vec::new()));
    }

    #[test]
    fn a_packet_the_device_marks_silent_is_silence() {
        let format = Format {
            sample_rate: 48_000,
            channels: 2,
            kind: SampleKind::Float32,
        };
        let bytes = vec![0xFF; 16];
        assert_eq!(format.to_mono(&bytes, true), Some(vec![0.0; 2]));
        // Whatever the bytes hold, even a number that is not one.
        assert_eq!(
            format.to_mono(&[0, 0, 0xC0, 0x7F, 0, 0, 0xC0, 0x7F], true),
            Some(vec![0.0])
        );
    }

    #[test]
    fn every_sample_kind_becomes_a_number_between_minus_one_and_one() {
        assert_eq!(SampleKind::Float32.sample(&1.0f32.to_le_bytes()), 1.0);
        assert_eq!(SampleKind::Float32.sample(&(-0.5f32).to_le_bytes()), -0.5);
        assert_eq!(SampleKind::Float32.sample(&f32::NAN.to_le_bytes()), 0.0);
        assert_eq!(
            SampleKind::Float32.sample(&f32::INFINITY.to_le_bytes()),
            0.0
        );
        assert_eq!(
            SampleKind::Int16.sample(&i16::MAX.to_le_bytes()),
            0.999_969_5
        );
        assert_eq!(SampleKind::Int16.sample(&i16::MIN.to_le_bytes()), -1.0);
        assert_eq!(SampleKind::Int16.sample(&0i16.to_le_bytes()), 0.0);
        assert_eq!(SampleKind::Int32.sample(&i32::MIN.to_le_bytes()), -1.0);
        assert_eq!(SampleKind::Int32.sample(&0i32.to_le_bytes()), 0.0);
    }

    #[test]
    fn an_error_says_what_failed_and_with_which_code() {
        let error = AudioError::new("the capture could not be started", 0x8889_0004u32 as i32);
        assert_eq!(
            error.to_string(),
            "the capture could not be started (Windows error 0x88890004)"
        );
        assert!(error.is_unavailable());
        assert_eq!(
            AudioError::new("the playback device plays a format this app cannot read", 0)
                .to_string(),
            "the playback device plays a format this app cannot read"
        );
        for code in [
            ERROR_NOT_FOUND,
            E_NOTFOUND,
            REGDB_E_CLASSNOTREG,
            AUDCLNT_E_DEVICE_INVALIDATED,
            AUDCLNT_E_SERVICE_NOT_RUNNING,
        ] {
            assert!(AudioError::new("x", code).is_unavailable(), "{code}");
        }
        // A format this app cannot read, or the device does not support, is
        // not a missing device.
        assert!(!AudioError::new("x", 0).is_unavailable());
        assert!(!AudioError::new("x", 0x8889_0008u32 as i32).is_unavailable());
    }

    /// The real capture. This runs on Windows only, and does nothing when
    /// the machine has no playback device, as a build machine may not.
    #[cfg(windows)]
    #[test]
    fn the_loopback_reads_whatever_the_device_plays() {
        use std::time::Duration;

        match Loopback::open() {
            Ok(mut loopback) => {
                let format = loopback.format();
                assert!(format.sample_rate >= 8_000, "{format:?}");
                assert!(format.channels >= 1, "{format:?}");
                // Nothing need be playing: silence is a valid read.
                let samples = loopback.read(Duration::from_millis(200)).expect("a read");
                assert!(samples.iter().all(|sample| sample.is_finite()));
                let again = loopback.read(Duration::from_millis(50)).expect("a read");
                assert!(again.iter().all(|sample| sample.is_finite()));
            }
            Err(error) if error.is_unavailable() => {}
            Err(error) => panic!("{error}"),
        }
    }
}
