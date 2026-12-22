//! What is written to disk: the store, and the Electron app's store.
//!
//! The app has a store of its own, sealed by the platform. The Electron
//! app's file is only ever read: on a first run, so that a user who already
//! has keys, a resume and a history does not start over, and when the user
//! asks for it in the settings.

use std::fs;

use cloakiq_core::store::{self, Data};

use crate::app::App;

impl App {
    /// Reads the store. A first run takes what the Electron app has, when
    /// there is anything to take.
    pub(crate) fn load(&self) {
        let protector = self.inner.platform.protector();
        match store::load(&self.inner.store_path, protector.as_ref()) {
            Ok(Some(data)) => self.lock().adopt(data),
            Ok(None) => {
                if let Some(data) = self.electron_store() {
                    self.lock().adopt(data);
                    self.save();
                }
            }
            Err(error) => {
                self.lock().store_error = Some(format!(
                    "The saved settings could not be read ({error}). The defaults are used."
                ));
            }
        }
    }

    /// Writes the store. What could not be written is named in the state.
    pub fn save(&self) {
        let data = self.lock().data();
        let protector = self.inner.platform.protector();
        let written = store::save(&self.inner.store_path, &data, protector.as_ref());
        let mut st = self.lock();
        st.store_error = written
            .err()
            .map(|error| format!("The settings could not be saved ({error})."));
    }

    /// What the Electron app saved, when it saved anything this app can read.
    fn electron_store(&self) -> Option<Data> {
        let path = store::electron_store_path(&self.inner.platform.app_data());
        let bytes = fs::read(path).ok()?;
        store::import_electron_store(&bytes, store::ELECTRON_STORE_KEY).ok()
    }

    /// Takes the settings, the history and the resume of the Electron app.
    /// The shortcuts it used are registered in place of the current ones.
    pub fn import_electron(&self) {
        let Some(data) = self.electron_store() else {
            self.lock().import_status = Some(String::from(
                "No store of the Electron app was found, or it could not be read.",
            ));
            return;
        };
        let bindings = {
            let mut st = self.lock();
            st.adopt(data);
            st.shortcuts.clone()
        };
        self.register_shortcuts(&bindings);
        self.save();
        self.lock().import_status = Some(String::from(
            "Imported the settings, the history and the resume of the Electron app.",
        ));
    }
}
