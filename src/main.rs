mod backdrop_window;
mod config;
mod tracker;

use crate::config::AppConfig;
use crate::tracker::WindowTracker;

fn main() {
    let config = AppConfig::default();
    let mut tracker = WindowTracker::new();
    tracker.scan_all_windows(&config);
    eprintln!(
        "[zed-backdrop] attached backdrops to {} target window(s)",
        tracker.tracked_count()
    );
}
