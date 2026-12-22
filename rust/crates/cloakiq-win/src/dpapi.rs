//! The store's seal: the Windows Data Protection API.
//!
//! `cloakiq-core::store` writes a JSON document and hands the bytes to a
//! [`Protector`]. On Windows that is DPAPI: what is sealed can be opened
//! again by the same signed-in user on the same machine, and by nobody
//! else. No key of the app's own is involved, and nothing has to be typed
//! in or backed up.
//!
//! The API is behind the [`DataProtection`] trait, so what this module adds
//! around it — the fixed extra value, the refusals and the wording of an
//! error — is tested on any machine, and only the two `crypt32.dll` calls
//! are compiled on Windows.

use cloakiq_core::store::Protector;

/// The extra value mixed into every blob this app seals. It is not a
/// secret: it is here so that a blob copied out of the store is not opened
/// by another program that merely calls the same API for the same user.
pub const ENTROPY: &[u8] = b"CloakIQ Rust store v1";

const NTE_BAD_KEY: u32 = 0x8009_0003;
const NTE_BAD_DATA: u32 = 0x8009_0005;
const NTE_BAD_FLAGS: u32 = 0x8009_0009;
const NTE_BAD_KEY_STATE: u32 = 0x8009_000B;
const NTE_NO_KEY: u32 = 0x8009_000D;
const NTE_BAD_KEYSET: u32 = 0x8009_0016;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// The two Data Protection API calls, behind a seam the tests replace.
/// An error is the code Windows reports.
pub trait DataProtection {
    /// Seals `plain` for the signed-in user, with `entropy` mixed in.
    fn protect(&self, plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, u32>;
    /// Opens what [`DataProtection::protect`] sealed, with the same
    /// `entropy`.
    fn unprotect(&self, sealed: &[u8], entropy: &[u8]) -> Result<Vec<u8>, u32>;
}

/// The store's protector.
pub struct Dpapi<P> {
    api: P,
}

impl<P: DataProtection> Dpapi<P> {
    pub fn new(api: P) -> Self {
        Dpapi { api }
    }
}

impl<P: DataProtection> Protector for Dpapi<P> {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        if plain.is_empty() {
            return Err("there is nothing to protect".to_string());
        }
        self.api
            .protect(plain, ENTROPY)
            .map_err(|code| describe(code, "seal"))
    }

    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        if sealed.is_empty() {
            return Err("the sealed data is empty".to_string());
        }
        self.api
            .unprotect(sealed, ENTROPY)
            .map_err(|code| describe(code, "open"))
    }
}

/// A failed call in words a user can read. The code is kept at the end.
fn describe(code: u32, action: &str) -> String {
    let reason = match code {
        NTE_BAD_DATA => "the data was not sealed by this app for this user",
        NTE_BAD_KEY_STATE => "the key of the signed-in user could not be used",
        NTE_NO_KEY => "the signed-in user has no key on this machine",
        NTE_BAD_KEY => "the key of the signed-in user is not usable",
        NTE_BAD_KEYSET => "the key store of the signed-in user could not be opened",
        NTE_BAD_FLAGS => "Windows refused the options of the request",
        ERROR_INVALID_PARAMETER => "Windows refused the request as invalid",
        ERROR_NOT_ENOUGH_MEMORY => "Windows is out of memory",
        _ => return format!("Windows could not {action} the store (error 0x{code:08x})"),
    };
    format!("Windows could not {action} the store: {reason} (error 0x{code:08x})")
}

/// The real calls, on Windows.
#[cfg(windows)]
pub struct Crypt32;

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    use super::{Crypt32, DataProtection};

    /// `DATA_BLOB`: a length and the bytes it counts.
    #[repr(C)]
    struct DataBlob {
        length: u32,
        bytes: *mut u8,
    }

    impl DataBlob {
        fn of(bytes: &[u8]) -> DataBlob {
            DataBlob {
                length: bytes.len() as u32,
                // The API never writes through this pointer, and it is only
                // read while `bytes` is borrowed.
                bytes: bytes.as_ptr() as *mut u8,
            }
        }

        /// Takes what Windows allocated, and gives it back.
        ///
        /// # Safety
        ///
        /// The blob must be one Windows filled in and still owns.
        unsafe fn take(blob: DataBlob) -> Vec<u8> {
            if blob.bytes.is_null() || blob.length == 0 {
                if !blob.bytes.is_null() {
                    LocalFree(blob.bytes as *mut c_void);
                }
                return Vec::new();
            }
            let bytes = std::slice::from_raw_parts(blob.bytes, blob.length as usize).to_vec();
            LocalFree(blob.bytes as *mut c_void);
            bytes
        }
    }

    /// No dialog may be shown: the store is opened while the app starts.
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *mut DataBlob,
            description: *const u16,
            entropy: *mut DataBlob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *mut DataBlob,
            description: *mut *mut u16,
            entropy: *mut DataBlob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    /// Runs one call that fills in `data_out`.
    fn run(
        call: impl FnOnce(*mut DataBlob, *mut DataBlob, *mut DataBlob) -> i32,
        input: &[u8],
        entropy: &[u8],
    ) -> Result<Vec<u8>, u32> {
        let mut data_in = DataBlob::of(input);
        let mut extra = DataBlob::of(entropy);
        let mut data_out = DataBlob {
            length: 0,
            bytes: null_mut(),
        };
        // The closure makes the call. It is given two blobs that are valid
        // for the length they carry and an empty `data_out` for Windows to
        // fill in; its other arguments are the null values the API
        // documents as "none".
        let ok = call(&mut data_in, &mut extra, &mut data_out);
        if ok == 0 {
            // SAFETY: no arguments, no state.
            return Err(unsafe { GetLastError() });
        }
        // SAFETY: Windows has just filled in `data_out` and handed its
        // buffer over.
        Ok(unsafe { DataBlob::take(data_out) })
    }

    impl DataProtection for Crypt32 {
        fn protect(&self, plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, u32> {
            run(
                |data_in, extra, data_out| {
                    // SAFETY: the pointers come from `run`, which holds the
                    // blobs it points at for the length of the call.
                    unsafe {
                        CryptProtectData(
                            data_in,
                            null(),
                            extra,
                            null_mut(),
                            null_mut(),
                            CRYPTPROTECT_UI_FORBIDDEN,
                            data_out,
                        )
                    }
                },
                plain,
                entropy,
            )
        }

        fn unprotect(&self, sealed: &[u8], entropy: &[u8]) -> Result<Vec<u8>, u32> {
            run(
                |data_in, extra, data_out| {
                    // SAFETY: as above. No description is asked for, so
                    // none has to be freed.
                    unsafe {
                        CryptUnprotectData(
                            data_in,
                            null_mut(),
                            extra,
                            null_mut(),
                            null_mut(),
                            CRYPTPROTECT_UI_FORBIDDEN,
                            data_out,
                        )
                    }
                },
                sealed,
                entropy,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A stand-in for the API that keeps the extra value with the blob, as
    /// the real one does: a blob sealed with one value does not open with
    /// another.
    struct Fake {
        calls: Mutex<Vec<(&'static str, Vec<u8>)>>,
        refuse: Option<u32>,
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                calls: Mutex::new(Vec::new()),
                refuse: None,
            }
        }

        fn refusing(code: u32) -> Fake {
            Fake {
                calls: Mutex::new(Vec::new()),
                refuse: Some(code),
            }
        }

        fn calls(&self) -> Vec<(&'static str, Vec<u8>)> {
            self.calls.lock().expect("the calls").clone()
        }
    }

    impl DataProtection for Fake {
        fn protect(&self, plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, u32> {
            self.calls
                .lock()
                .expect("the calls")
                .push(("protect", entropy.to_vec()));
            if let Some(code) = self.refuse {
                return Err(code);
            }
            let mut sealed = b"sealed:".to_vec();
            sealed.extend_from_slice(entropy);
            sealed.push(0);
            sealed.extend_from_slice(plain);
            Ok(sealed)
        }

        fn unprotect(&self, sealed: &[u8], entropy: &[u8]) -> Result<Vec<u8>, u32> {
            self.calls
                .lock()
                .expect("the calls")
                .push(("unprotect", entropy.to_vec()));
            if let Some(code) = self.refuse {
                return Err(code);
            }
            let rest = sealed.strip_prefix(b"sealed:").ok_or(NTE_BAD_DATA)?;
            let (extra, plain) = rest.split_at_checked(entropy.len()).ok_or(NTE_BAD_DATA)?;
            if extra != entropy || plain.first() != Some(&0) {
                return Err(NTE_BAD_DATA);
            }
            Ok(plain[1..].to_vec())
        }
    }

    #[test]
    fn what_is_sealed_is_opened_again() {
        let protector = Dpapi::new(Fake::new());
        let plain = "{\"settings\":{\"opacity\":0.9}}";
        let sealed = protector.protect(plain.as_bytes()).expect("sealed");
        assert_ne!(sealed, plain.as_bytes());
        assert_eq!(
            protector.unprotect(&sealed).expect("opened"),
            plain.as_bytes()
        );
    }

    #[test]
    fn the_same_extra_value_goes_out_both_ways() {
        let fake = Fake::new();
        let protector = Dpapi::new(fake);
        let sealed = protector.protect(b"x").expect("sealed");
        protector.unprotect(&sealed).expect("opened");
        let calls = protector.api.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "protect");
        assert_eq!(calls[1].0, "unprotect");
        assert_eq!(calls[0].1, ENTROPY);
        assert_eq!(calls[1].1, ENTROPY);
    }

    #[test]
    fn a_blob_sealed_with_another_extra_value_is_not_opened() {
        let sealed = Fake::new()
            .protect(b"x", b"another program")
            .expect("sealed");
        let message = Dpapi::new(Fake::new())
            .unprotect(&sealed)
            .expect_err("not opened");
        assert!(message.contains("not sealed by this app"), "{message}");
        assert!(message.contains("0x80090005"), "{message}");
    }

    #[test]
    fn nothing_is_asked_of_windows_for_nothing() {
        let protector = Dpapi::new(Fake::new());
        assert_eq!(
            protector.protect(b"").expect_err("nothing to protect"),
            "there is nothing to protect"
        );
        assert_eq!(
            protector.unprotect(b"").expect_err("nothing to open"),
            "the sealed data is empty"
        );
        assert!(protector.api.calls().is_empty());
    }

    #[test]
    fn a_refusal_is_shown_in_words_with_its_code() {
        let message = Dpapi::new(Fake::refusing(NTE_BAD_KEY_STATE))
            .protect(b"x")
            .expect_err("refused");
        assert!(message.contains("could not seal the store"), "{message}");
        assert!(message.contains("key of the signed-in user"), "{message}");
        assert!(message.contains("0x8009000b"), "{message}");

        let message = Dpapi::new(Fake::refusing(NTE_NO_KEY))
            .unprotect(b"x")
            .expect_err("refused");
        assert!(message.contains("could not open the store"), "{message}");
        assert!(message.contains("no key on this machine"), "{message}");

        let message = Dpapi::new(Fake::refusing(0x8009_0028))
            .protect(b"x")
            .expect_err("refused");
        assert_eq!(
            message,
            "Windows could not seal the store (error 0x80090028)"
        );
    }

    /// The real calls. These run on Windows only.
    #[cfg(windows)]
    mod real {
        use super::*;
        use cloakiq_core::store::{self, Data};

        fn protector() -> Dpapi<Crypt32> {
            Dpapi::new(Crypt32)
        }

        #[test]
        fn what_windows_seals_this_user_can_open() {
            let protector = protector();
            let plain = "{\"settings\":{\"opacity\":0.9},\"text\":\"hello — 日本語\"}";
            let sealed = protector.protect(plain.as_bytes()).expect("sealed");
            assert_ne!(sealed, plain.as_bytes());
            assert!(
                !sealed
                    .windows(plain.len())
                    .any(|window| window == plain.as_bytes()),
                "the text is in the blob"
            );
            assert_eq!(
                protector.unprotect(&sealed).expect("opened"),
                plain.as_bytes()
            );
        }

        #[test]
        fn two_blobs_of_the_same_text_differ() {
            let protector = protector();
            let first = protector.protect(b"same").expect("sealed");
            let second = protector.protect(b"same").expect("sealed");
            assert_ne!(first, second);
            assert_eq!(protector.unprotect(&first).expect("opened"), b"same");
            assert_eq!(protector.unprotect(&second).expect("opened"), b"same");
        }

        #[test]
        fn a_blob_that_was_changed_is_not_opened() {
            let protector = protector();
            let mut sealed = protector.protect(b"secret").expect("sealed");
            let middle = sealed.len() / 2;
            sealed[middle] ^= 0x01;
            let message = protector.unprotect(&sealed).expect_err("not opened");
            assert!(message.contains("could not open the store"), "{message}");
            assert!(message.contains("0x"), "{message}");
        }

        #[test]
        fn a_blob_sealed_with_another_extra_value_is_not_opened() {
            let sealed = Crypt32
                .protect(b"secret", b"another program")
                .expect("sealed");
            let message = protector().unprotect(&sealed).expect_err("not opened");
            assert!(message.contains("could not open the store"), "{message}");
        }

        #[test]
        fn the_store_round_trips_through_windows() {
            let path = std::env::temp_dir().join(format!(
                "cloakiq-dpapi-{}-{}.store",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .expect("the clock")
                    .as_nanos()
            ));
            let protector = protector();
            assert!(store::load(&path, &protector).expect("no file").is_none());
            let data = Data::default();
            store::save(&path, &data, &protector).expect("saved");
            let bytes = std::fs::read(&path).expect("the file");
            assert!(!bytes.windows(8).any(|window| window == b"settings"));
            let loaded = store::load(&path, &protector)
                .expect("loaded")
                .expect("a store");
            assert_eq!(loaded.to_json(), data.to_json());
            let _ = std::fs::remove_file(&path);
        }
    }
}
