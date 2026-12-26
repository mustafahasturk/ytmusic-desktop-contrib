//! Persistent window geometry and user preferences stored in
//! `%LOCALAPPDATA%\ytmusic-desktop\state.json`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_DIR_NAME: &str = "ytmusic-desktop";
pub const DEFAULT_WIDTH: u32 = 1200;
pub const DEFAULT_HEIGHT: u32 = 760;
pub const MIN_LOGICAL_WIDTH: f64 = 420.0;
pub const MIN_LOGICAL_HEIGHT: f64 = 560.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppState {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub close_to_tray: bool,
    #[serde(default = "default_true")]
    pub discord_rpc: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            maximized: false,
            close_to_tray: true,
            discord_rpc: true,
        }
    }
}

impl AppState {
    /// Returns `%LOCALAPPDATA%\ytmusic-desktop` (falling back to `.ytmusic-desktop`).
    pub fn app_data_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(APP_DIR_NAME)
    }

    /// Persistent WebView2 user-data directory so Google login/cookies survive restarts.
    pub fn webview_data_dir() -> PathBuf {
        Self::app_data_dir().join("WebView2")
    }

    pub fn state_file_path() -> PathBuf {
        Self::app_data_dir().join("state.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::state_file_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(contents) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut state: Self = serde_json::from_str(&contents).unwrap_or_default();
        state.sanitize_dimensions();
        state
    }

    pub fn save(&self) {
        let _ = self.save_to(&Self::state_file_path());
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        fs::write(path, json)
    }

    fn sanitize_dimensions(&mut self) {
        self.width = self.width.clamp(MIN_LOGICAL_WIDTH as u32, 7680);
        self.height = self.height.clamp(MIN_LOGICAL_HEIGHT as u32, 4320);
    }

    /// Clamps saved window geometry against active monitor work areas so the
    /// window is never restored off-screen (e.g. after disconnecting a monitor).
    pub fn clamp_to_monitors(&mut self, monitors: &[MonitorRect]) {
        self.sanitize_dimensions();
        if monitors.is_empty() {
            return;
        }

        let (Some(x), Some(y)) = (self.x, self.y) else {
            // Center on primary monitor if no position was saved.
            let primary = monitors[0];
            self.width = self.width.min(primary.width.max(MIN_LOGICAL_WIDTH as u32));
            self.height = self
                .height
                .min(primary.height.max(MIN_LOGICAL_HEIGHT as u32));
            self.x = Some(primary.x + ((primary.width.saturating_sub(self.width)) / 2) as i32);
            self.y = Some(primary.y + ((primary.height.saturating_sub(self.height)) / 2) as i32);
            return;
        };

        // Choose the monitor with the largest overlap with the saved rectangle;
        // if none overlaps enough (>= 100px visible), fall back to primary monitor.
        let win_right = x.saturating_add(self.width as i32);
        let win_bottom = y.saturating_add(self.height as i32);

        let best_monitor = monitors
            .iter()
            .copied()
            .filter_map(|m| {
                let m_right = m.x.saturating_add(m.width as i32);
                let m_bottom = m.y.saturating_add(m.height as i32);
                let overlap_w = (win_right.min(m_right) - x.max(m.x)).max(0) as u64;
                let overlap_h = (win_bottom.min(m_bottom) - y.max(m.y)).max(0) as u64;
                if overlap_w >= 80 && overlap_h >= 60 {
                    Some((overlap_w * overlap_h, m))
                } else {
                    None
                }
            })
            .max_by_key(|(area, _)| *area)
            .map(|(_, m)| m)
            .unwrap_or(monitors[0]);

        self.width = self
            .width
            .min(best_monitor.width.max(MIN_LOGICAL_WIDTH as u32));
        self.height = self
            .height
            .min(best_monitor.height.max(MIN_LOGICAL_HEIGHT as u32));

        let max_x = best_monitor
            .x
            .saturating_add(best_monitor.width.saturating_sub(self.width) as i32);
        let max_y = best_monitor
            .y
            .saturating_add(best_monitor.height.saturating_sub(self.height) as i32);

        self.x = Some(x.clamp(best_monitor.x, max_x));
        self.y = Some(y.clamp(best_monitor.y, max_y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_state_json() {
        let dir =
            std::env::temp_dir().join(format!("ytmusic-desktop-state-test-{}", std::process::id()));
        let path = dir.join("state.json");

        let original = AppState {
            x: Some(120),
            y: Some(80),
            width: 1280,
            height: 820,
            maximized: true,
            close_to_tray: false,
            discord_rpc: true,
        };

        original.save_to(&path).expect("save should succeed");
        let loaded = AppState::load_from(&path);
        assert_eq!(loaded, original);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn clamps_offscreen_window_back_onto_primary_monitor() {
        let monitors = vec![MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        }];

        let mut state = AppState {
            x: Some(4000),
            y: Some(2500),
            width: 1200,
            height: 760,
            maximized: false,
            close_to_tray: true,
            discord_rpc: true,
        };

        state.clamp_to_monitors(&monitors);
        assert!(state.x.unwrap() >= 0 && state.x.unwrap() <= 1920 - 1200);
        assert!(state.y.unwrap() >= 0 && state.y.unwrap() <= 1040 - 760);
    }

    #[test]
    fn preserves_window_on_secondary_monitor() {
        let monitors = vec![
            MonitorRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1040,
            },
            MonitorRect {
                x: 1920,
                y: 0,
                width: 2560,
                height: 1400,
            },
        ];

        let mut state = AppState {
            x: Some(2100),
            y: Some(150),
            width: 1200,
            height: 800,
            maximized: false,
            close_to_tray: true,
            discord_rpc: true,
        };

        state.clamp_to_monitors(&monitors);
        assert_eq!(state.x, Some(2100));
        assert_eq!(state.y, Some(150));
    }

    #[test]
    fn enforces_minimum_and_monitor_maximum_dimensions() {
        let monitors = vec![MonitorRect {
            x: 0,
            y: 0,
            width: 1366,
            height: 728,
        }];

        let mut tiny = AppState {
            x: None,
            y: None,
            width: 100,
            height: 100,
            maximized: false,
            close_to_tray: true,
            discord_rpc: true,
        };
        tiny.clamp_to_monitors(&monitors);
        assert_eq!(tiny.width, MIN_LOGICAL_WIDTH as u32);
        assert_eq!(tiny.height, MIN_LOGICAL_HEIGHT as u32);
        assert!(tiny.x.is_some());
        assert!(tiny.y.is_some());

        let mut huge = AppState {
            x: Some(0),
            y: Some(0),
            width: 5000,
            height: 3000,
            maximized: false,
            close_to_tray: true,
            discord_rpc: true,
        };
        huge.clamp_to_monitors(&monitors);
        assert_eq!(huge.width, 1366);
        assert_eq!(huge.height, 728);
    }
}
