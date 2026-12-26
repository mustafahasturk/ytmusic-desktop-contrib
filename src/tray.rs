//! System tray icon and localized right-click menu (`Show / Hide`,
//! `Close to Tray`, `Discord Rich Presence`, `Quit`) built on `tray-icon` + `muda`.

use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::event_loop::EventLoopProxy;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::i18n::UiStrings;
use crate::icon;

pub const MENU_SHOW_HIDE_ID: &str = "tray.show_hide";
pub const MENU_CLOSE_TO_TRAY_ID: &str = "tray.close_to_tray";
pub const MENU_DISCORD_RPC_ID: &str = "tray.discord_rpc";
pub const MENU_QUIT_ID: &str = "tray.quit";

const LEFT_CLICK_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone)]
pub enum TrayAction {
    ToggleVisibility,
    ToggleCloseToTray(bool),
    ToggleDiscordRpc(bool),
    Quit,
}

pub struct AppTray {
    _tray_icon: TrayIcon,
    close_to_tray_item: CheckMenuItem,
    discord_rpc_item: CheckMenuItem,
    last_click: Option<Instant>,
}

impl AppTray {
    pub fn build<T: Send + 'static>(
        strings: UiStrings,
        close_to_tray_enabled: bool,
        discord_rpc_enabled: bool,
        proxy: EventLoopProxy<T>,
        map_tray_event: fn(TrayIconEvent) -> T,
        map_menu_event: fn(MenuEvent) -> T,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let tray_proxy = proxy.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            let _ = tray_proxy.send_event(map_tray_event(event));
        }));

        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            let _ = proxy.send_event(map_menu_event(event));
        })));

        let show_hide_item =
            MenuItem::with_id(MENU_SHOW_HIDE_ID, strings.tray_show_hide, true, None);
        let close_to_tray_item = CheckMenuItem::with_id(
            MENU_CLOSE_TO_TRAY_ID,
            strings.tray_close_to_tray,
            true,
            close_to_tray_enabled,
            None,
        );
        let discord_rpc_item = CheckMenuItem::with_id(
            MENU_DISCORD_RPC_ID,
            strings.tray_discord_rpc,
            true,
            discord_rpc_enabled,
            None,
        );
        let quit_item = MenuItem::with_id(MENU_QUIT_ID, strings.tray_quit, true, None);

        let menu = Menu::new();
        menu.append(&show_hide_item)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&close_to_tray_item)?;
        menu.append(&discord_rpc_item)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&quit_item)?;

        let tray_icon = TrayIconBuilder::new()
            .with_id("ytmusic-tray")
            .with_tooltip("YouTube Music")
            .with_icon(icon::create_tray_icon()?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;

        Ok(Self {
            _tray_icon: tray_icon,
            close_to_tray_item,
            discord_rpc_item,
            last_click: None,
        })
    }

    pub fn handle_tray_event(&mut self, event: &TrayIconEvent) -> Option<TrayAction> {
        match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => {
                let now = Instant::now();
                if let Some(prev) = self.last_click
                    && now.duration_since(prev) < LEFT_CLICK_DEBOUNCE
                {
                    return None;
                }
                self.last_click = Some(now);
                Some(TrayAction::ToggleVisibility)
            }
            _ => None,
        }
    }

    pub fn handle_menu_event(&self, event: &MenuEvent) -> Option<TrayAction> {
        let id: &MenuId = event.id();
        match id.as_ref() {
            MENU_SHOW_HIDE_ID => Some(TrayAction::ToggleVisibility),
            MENU_CLOSE_TO_TRAY_ID => {
                let checked = self.close_to_tray_item.is_checked();
                Some(TrayAction::ToggleCloseToTray(checked))
            }
            MENU_DISCORD_RPC_ID => {
                let checked = self.discord_rpc_item.is_checked();
                Some(TrayAction::ToggleDiscordRpc(checked))
            }
            MENU_QUIT_ID => Some(TrayAction::Quit),
            _ => None,
        }
    }
}
