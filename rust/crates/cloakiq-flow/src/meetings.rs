//! Noticing when a meeting app is in a call.
//!
//! `cloakiq-core`'s detector reads the list of processes every few seconds
//! and says when the apps in a call change; this is what the app does with
//! that: it offers to listen, or listens at once when the user chose that.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use cloakiq_core::meetings::{Detector, MeetingApp};
use cloakiq_win::tasklist::Tasklist;

use crate::app::{spawn, App};
use crate::state::{Screen, Tab};

impl App {
    /// Starts watching the list of processes, once.
    pub fn start_meetings(&self) {
        if self.inner.meetings_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        let stop = Arc::clone(&self.inner.meetings_stop);
        spawn("cloakiq-meetings", move || {
            let mut detector = Detector::new(Tasklist);
            detector.watch(&stop, &mut |apps| app.meeting_changed(apps));
        });
    }

    /// The apps in a call are not what they were.
    pub fn meeting_changed(&self, apps: &[MeetingApp]) {
        let Some(first) = apps.first() else {
            // The call ended. Listening that was started for it is asked
            // about; listening the user started is left alone.
            let mut st = self.lock();
            st.meeting = None;
            if st.live.by_meeting && st.live.active {
                st.meeting_ended = true;
            }
            return;
        };
        let start = {
            let mut st = self.lock();
            st.meeting_ended = false;
            if st.settings.auto_start_meetings {
                // Always-start: no prompt.
                st.meeting = None;
                st.screen = Screen::Interview;
                st.tab = Tab::Answers;
                true
            } else {
                // One prompt at a time, and none while already listening.
                if st.meeting.is_none() && !st.live.active {
                    st.meeting = Some(first.clone());
                }
                false
            }
        };
        if start {
            self.start_live(true);
        }
    }
}
