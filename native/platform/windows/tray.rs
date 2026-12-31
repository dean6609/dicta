use super::{pw, runtime::WM_TRAY, wide};
use crate::{
    config::Config,
    locale::{shortcut, text},
    models,
};
use std::path::PathBuf;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
pub const SHORTCUT: u32 = 3;
pub const COPY: u32 = 5;
pub const EXIT: u32 = 6;
pub const AUTOSTART: u32 = 7;
pub const MODELS_MORE: u32 = 8;
pub const DEFAULT_MIC: u32 = 100;
pub const MIC_FIRST: u32 = 101;
pub const MODEL_FIRST: u32 = 1000;

pub(super) fn ready_model_path(model: &models::Model) -> Option<PathBuf> {
    if let Ok(cache) = model.cache_path() {
        if model.ready(&cache) {
            return Some(cache);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("models").join(&model.weights().filename);
            if model.ready(&bundled) {
                return Some(bundled);
            }
        }
    }
    None
}
pub struct Tray {
    data: NOTIFYICONDATAW,
}
impl Tray {
    pub fn create(hwnd: HWND) -> windows::core::Result<Self> {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: unsafe {
                LoadIconW(Some(HINSTANCE(GetModuleHandleW(None)?.0)), w!("DICTA_ICON"))?
            },
            ..Default::default()
        };
        let tip = wide("Dicta");
        data.szTip[..tip.len()].copy_from_slice(&tip);
        if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
            return Err(windows::core::Error::from_win32());
        }
        Ok(Self { data })
    }
    pub fn refresh(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.data);
        }
    }
    pub fn update(&mut self, config: &Config) {
        let text = format!(
            "Dicta · {} {} {}",
            text("Pulsa", "Press"),
            shortcut(config.key, config.modifiers),
            text("para iniciar/detener", "to start/stop")
        );
        let mut tip: Vec<u16> = text.encode_utf16().take(126).collect();
        tip.push(0);
        self.data.szTip.fill(0);
        self.data.szTip[..tip.len()].copy_from_slice(&tip);
        let mut data = self.data;
        data.uFlags = NIF_TIP;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
    pub fn notify(&self, message: &str) {
        let mut data = self.data;
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_ERROR;
        let title = wide("Dicta");
        data.szInfoTitle[..title.len()].copy_from_slice(&title);
        let mut text: Vec<u16> = message.encode_utf16().take(254).collect();
        text.push(0);
        data.szInfo[..text.len()].copy_from_slice(&text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
        }
    }
}
pub fn menu(
    hwnd: HWND,
    config: &Config,
    copy: bool,
    microphones: &[String],
    model_indices: &[usize],
    active_model_key: &str,
    autostart: bool,
) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let add = |id: u32, text: &str, flags| {
            let text = wide(text);
            let _ = AppendMenuW(menu, flags, id as usize, pw(&text));
        };
        if let Ok(microphone) = CreatePopupMenu() {
            let _ = AppendMenuW(
                microphone,
                MF_STRING
                    | if config.microphone.is_none() {
                        MF_CHECKED
                    } else {
                        MENU_ITEM_FLAGS(0)
                    },
                DEFAULT_MIC as usize,
                windows::core::PCWSTR(
                    super::wide(text("Predeterminado de Windows", "Windows default")).as_ptr(),
                ),
            );
            for (i, name) in microphones.iter().enumerate() {
                let flags = MF_STRING
                    | if config.microphone.as_deref() == Some(name.as_str()) {
                        MF_CHECKED
                    } else {
                        MENU_ITEM_FLAGS(0)
                    };
                let label = wide(name);
                let _ = AppendMenuW(microphone, flags, MIC_FIRST as usize + i, pw(&label));
            }
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                microphone.0 as usize,
                windows::core::PCWSTR(super::wide(text("Micrófono", "Microphone")).as_ptr()),
            );
        }
        if let Ok(models_menu) = CreatePopupMenu() {
            let catalog = models::catalog();
            for (i, &catalog_index) in model_indices.iter().enumerate() {
                let Some(model) = catalog.get(catalog_index) else {
                    continue;
                };
                let mb = model.weights().size_bytes / 1_048_576;
                let label = if ready_model_path(model).is_some() {
                    format!("{} · {} MiB", model.name, mb)
                } else {
                    format!(
                        "{} · {} MiB ({})",
                        model.name,
                        mb,
                        text("descargar", "download")
                    )
                };
                let flags = MF_STRING
                    | if model.key() == active_model_key {
                        MF_CHECKED
                    } else {
                        MENU_ITEM_FLAGS(0)
                    };
                let label = wide(&label);
                let _ = AppendMenuW(models_menu, flags, MODEL_FIRST as usize + i, pw(&label));
            }
            let _ = AppendMenuW(models_menu, MF_SEPARATOR, 0, windows::core::PCWSTR::null());
            let more = wide(text("Más modelos…", "More models…"));
            let _ = AppendMenuW(models_menu, MF_STRING, MODELS_MORE as usize, pw(&more));
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                models_menu.0 as usize,
                windows::core::PCWSTR(super::wide(text("Modelos", "Models")).as_ptr()),
            );
        }
        let shortcut_label = format!(
            "{} ({})…",
            text("Cambiar atajo", "Change shortcut"),
            shortcut(config.key, config.modifiers)
        );
        add(SHORTCUT, &shortcut_label, MF_STRING);
        add(
            AUTOSTART,
            text("Iniciar con Windows", "Start with Windows"),
            MF_STRING
                | if autostart {
                    MF_CHECKED
                } else {
                    MENU_ITEM_FLAGS(0)
                },
        );
        if copy {
            add(
                COPY,
                text("Copiar último resultado", "Copy last result"),
                MF_STRING,
            );
        }
        add(0, "", MF_SEPARATOR);
        add(EXIT, text("Salir", "Quit"), MF_STRING);
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            hwnd,
            None,
        )
        .0 as u32;
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        chosen
    }
}
