//! macOS main-thread coordinator: session lifecycle, capture, worker, safe paste,
//! floating overlay, menu bar state, and background model downloads.
use super::{
    autostart,
    ffi::{self, MenuHandle, OverlayAction, PasteboardTransaction, StatusIcon},
};
use crate::{
    audio::capture::{microphones, Capture},
    cleanup::{Conservative, TextCleaner},
    config::{valid_shortcut, Config},
    engine::{Backend, RunOptions, Worker, WorkerOptions},
    locale::{shortcut, text as tr},
    models,
    session::Sessions,
};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const ACCESSIBILITY_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
const PASTE_RESTORE_DELAY: Duration = Duration::from_millis(200);
const PASTE_MODIFIER_TIMEOUT: Duration = Duration::from_millis(1500);
const SUCCESS_OVERLAY_DURATION: Duration = Duration::from_millis(260);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Idle,
    Listening,
    Processing,
    Pasting,
    Finishing,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Listening => "listening",
            Self::Processing => "processing",
            Self::Pasting => "pasting",
            Self::Finishing => "finishing",
        }
    }
}

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind {
    Toggle = 1,
    Cancel = 2,
    PauseToggle = 3,
    DefaultMic = 4,
    SelectMic = 5,
    RefreshMics = 6,
    ChangeShortcut = 7,
    SelectModel = 8,
    CleanupToggle = 9,
    AutostartToggle = 10,
    OpenAccessibility = 11,
    CopyLast = 12,
    Quit = 13,
}

impl MenuKind {
    pub fn from_raw(raw: i32) -> Option<Self> {
        match raw {
            1 => Some(Self::Toggle),
            2 => Some(Self::Cancel),
            3 => Some(Self::PauseToggle),
            4 => Some(Self::DefaultMic),
            5 => Some(Self::SelectMic),
            6 => Some(Self::RefreshMics),
            7 => Some(Self::ChangeShortcut),
            8 => Some(Self::SelectModel),
            9 => Some(Self::CleanupToggle),
            10 => Some(Self::AutostartToggle),
            11 => Some(Self::OpenAccessibility),
            12 => Some(Self::CopyLast),
            13 => Some(Self::Quit),
            _ => None,
        }
    }
}

enum DownloadEvent {
    Progress(u8),
    Done(Result<(String, PathBuf), String>),
}

struct DownloadJob {
    model_name: String,
    percent: u8,
    cancel: Arc<AtomicBool>,
    events: Receiver<DownloadEvent>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for DownloadJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct PendingRestore {
    transaction: PasteboardTransaction,
    restore_at: Instant,
}

pub struct Application {
    pub config: Config,
    pub paused: bool,
    pub phase: Phase,
    pub last_text: Option<String>,
    pub microphones: Vec<String>,
    worker: Option<Worker>,
    sessions: Sessions,
    capture: Option<Capture>,
    id: Option<u64>,
    target_pid: i32,
    began: Option<Instant>,
    processing_started: Instant,
    paste_wait_since: Option<Instant>,
    finishing_since: Option<Instant>,
    levels: [f32; 9],
    overlay_error: bool,
    ax_prompted: bool,
    pending_restore: Option<PendingRestore>,
    download: Option<DownloadJob>,
}

impl Application {
    pub fn new(config: Config, model_override: Option<PathBuf>) -> Self {
        let initial_model = model_override.or_else(|| {
            let selected = models::selected(&config.model_id);
            let cache = selected.cache_path().ok()?;
            selected.ready(&cache).then_some(cache)
        });
        let worker = initial_model.map(Self::start_worker);
        Self {
            config,
            paused: false,
            phase: Phase::Idle,
            last_text: None,
            microphones: microphones().unwrap_or_default(),
            worker,
            sessions: Sessions::default(),
            capture: None,
            id: None,
            target_pid: -1,
            began: None,
            processing_started: Instant::now(),
            paste_wait_since: None,
            finishing_since: None,
            levels: [0.0; 9],
            overlay_error: false,
            ax_prompted: false,
            pending_restore: None,
            download: None,
        }
    }

    fn start_worker(path: PathBuf) -> Worker {
        Worker::start_with(
            path,
            Backend::Gpu,
            WorkerOptions {
                measure_voice: false,
                on_complete: Some(Box::new(ffi::wake_main)),
            },
        )
    }

    pub fn has_model(&self) -> bool {
        self.worker.is_some()
    }

    pub fn register_configured_hotkey(&mut self) -> bool {
        if self.paused {
            ffi::unregister_hotkey();
            return true;
        }
        ffi::register_hotkey(self.config.key, self.config.modifiers)
    }

    pub fn sync_ui(&self) {
        let icon = if self.paused {
            StatusIcon::Paused
        } else if self.phase == Phase::Listening {
            StatusIcon::Listening
        } else if matches!(self.phase, Phase::Processing | Phase::Pasting)
            || self.download.is_some()
        {
            StatusIcon::Working
        } else if !self.has_model() || self.overlay_error {
            StatusIcon::Warning
        } else {
            StatusIcon::Idle
        };

        let tooltip = if self.paused {
            format!("Dicta · {}", tr("Pausado", "Paused"))
        } else if let Some(job) = &self.download {
            format!(
                "Dicta · {} {}: {}%",
                tr("Descargando", "Downloading"),
                job.model_name,
                job.percent
            )
        } else if !self.has_model() {
            format!(
                "Dicta · {}",
                tr("Sin modelo descargado", "No model downloaded")
            )
        } else {
            format!(
                "Dicta · {} {} {}",
                tr("Pulsa", "Press"),
                shortcut(self.config.key, self.config.modifiers),
                tr("para iniciar/detener", "to start/stop")
            )
        };

        ffi::set_status_bar(icon, &tooltip);
        ffi::set_timer_active(self.phase != Phase::Idle || self.pending_restore.is_some());
    }

    pub fn show_startup_notice(&mut self, message: &str) {
        self.overlay_error = true;
        self.show_error_card(message);
        self.sync_ui();
    }

    fn show_error_card(&self, message: &str) {
        ffi::overlay_error(
            message,
            self.last_text.is_some(),
            tr("Copiar", "Copy"),
            tr("Reintentar", "Retry"),
            tr("Cerrar", "Dismiss"),
        );
    }

    pub fn populate_menu(&self, menu: MenuHandle) {
        let toggle_label = if self.phase == Phase::Listening {
            tr("Detener dictado", "Stop dictation")
        } else {
            tr("Iniciar dictado", "Start dictation")
        };
        menu.add_item(
            toggle_label,
            MenuKind::Toggle as i32,
            0,
            false,
            !self.paused,
        );
        if self.phase != Phase::Idle {
            menu.add_item(
                tr("Cancelar dictado", "Cancel dictation"),
                MenuKind::Cancel as i32,
                0,
                false,
                true,
            );
        }
        menu.add_item(
            if self.paused {
                tr("Reanudar", "Resume")
            } else {
                tr("Pausar", "Pause")
            },
            MenuKind::PauseToggle as i32,
            0,
            false,
            true,
        );
        menu.add_separator();

        let mic_menu = menu.add_submenu(tr("Micrófono", "Microphone"));
        mic_menu.add_item(
            tr("Predeterminado de macOS", "macOS default"),
            MenuKind::DefaultMic as i32,
            0,
            self.config.microphone.is_none(),
            true,
        );
        for (i, name) in self.microphones.iter().enumerate() {
            let checked = self.config.microphone.as_deref() == Some(name.as_str());
            mic_menu.add_item(name, MenuKind::SelectMic as i32, i as i32, checked, true);
        }
        mic_menu.add_separator();
        mic_menu.add_item(
            tr("Actualizar micrófonos", "Refresh microphones"),
            MenuKind::RefreshMics as i32,
            0,
            false,
            true,
        );

        let shortcut_label = format!(
            "{} ({})",
            tr("Cambiar atajo…", "Change shortcut…"),
            shortcut(self.config.key, self.config.modifiers)
        );
        menu.add_item(
            &shortcut_label,
            MenuKind::ChangeShortcut as i32,
            0,
            false,
            true,
        );

        let models_menu = menu.add_submenu(tr("Modelos", "Models"));
        if let Some(job) = &self.download {
            let progress = format!(
                "{} {}: {}%",
                tr("Descargando", "Downloading"),
                job.model_name,
                job.percent
            );
            models_menu.add_item(&progress, 0, 0, false, false);
            models_menu.add_separator();
        }
        let mut indices = models::recommendations();
        let catalog = models::catalog();
        for (idx, model) in catalog.iter().enumerate() {
            if !indices.contains(&idx)
                && model
                    .cache_path()
                    .ok()
                    .is_some_and(|path| model.ready(&path))
            {
                indices.push(idx);
            }
        }
        let active_key = models::selected(&self.config.model_id).key();
        for idx in indices {
            let Some(model) = catalog.get(idx) else {
                continue;
            };
            let ready = model
                .cache_path()
                .ok()
                .is_some_and(|path| model.ready(&path));
            let size_mb = model.weights().size_bytes / (1024 * 1024);
            let suffix = if ready {
                tr("listo", "ready")
            } else {
                tr("descargar", "download")
            };
            let label = format!("{} ({size_mb} MiB · {suffix})", model.name);
            models_menu.add_item(
                &label,
                MenuKind::SelectModel as i32,
                idx as i32,
                model.key() == active_key && ready,
                true,
            );
        }

        menu.add_item(
            tr("Limpieza básica", "Basic cleanup"),
            MenuKind::CleanupToggle as i32,
            0,
            self.config.cleanup,
            true,
        );
        menu.add_item(
            tr("Iniciar al iniciar sesión", "Start at login"),
            MenuKind::AutostartToggle as i32,
            0,
            autostart::enabled(),
            true,
        );

        if !ffi::ax_trusted(false) {
            menu.add_item(
                tr(
                    "Permitir Accesibilidad para pegar…",
                    "Grant Accessibility to paste…",
                ),
                MenuKind::OpenAccessibility as i32,
                0,
                false,
                true,
            );
        }

        if self.last_text.is_some() {
            menu.add_item(
                tr("Copiar último resultado", "Copy last result"),
                MenuKind::CopyLast as i32,
                0,
                false,
                true,
            );
        }

        menu.add_separator();
        menu.add_item(tr("Salir", "Quit"), MenuKind::Quit as i32, 0, false, true);
    }

    pub fn handle_menu_action(&mut self, kind: i32, index: i32) {
        let Some(action) = MenuKind::from_raw(kind) else {
            return;
        };
        match action {
            MenuKind::Toggle => self.toggle(),
            MenuKind::Cancel => self.cancel(),
            MenuKind::PauseToggle => self.set_paused(!self.paused),
            MenuKind::DefaultMic => self.select_microphone(None),
            MenuKind::SelectMic => {
                if let Some(name) = usize::try_from(index)
                    .ok()
                    .and_then(|idx| self.microphones.get(idx).cloned())
                {
                    self.select_microphone(Some(name));
                }
            }
            MenuKind::RefreshMics => {
                self.microphones = microphones().unwrap_or_default();
            }
            MenuKind::ChangeShortcut => {
                ffi::open_shortcut_picker(
                    tr("Cambiar atajo de Dicta", "Change Dicta shortcut"),
                    tr(
                        "Pulsa la nueva combinación (usa Control u Option + tecla, o F1–F12). Pulsa Esc para cancelar.",
                        "Press the new shortcut (Control or Option + key, or F1–F12). Press Esc to cancel.",
                    ),
                    tr("Cancelar", "Cancel"),
                );
            }
            MenuKind::SelectModel => {
                if let Ok(idx) = usize::try_from(index) {
                    self.select_model(idx);
                }
            }
            MenuKind::CleanupToggle => self.toggle_cleanup(),
            MenuKind::AutostartToggle => {
                if let Err(error) = autostart::set_enabled(!autostart::enabled()) {
                    self.fail(&format!(
                        "{} {error}",
                        tr(
                            "No se pudo cambiar el inicio automático:",
                            "Could not update login item:"
                        )
                    ));
                }
            }
            MenuKind::OpenAccessibility => {
                ffi::ax_trusted(true);
                ffi::open_url(ACCESSIBILITY_URL);
            }
            MenuKind::CopyLast => {
                let _ = self.copy_last();
            }
            MenuKind::Quit => {
                ffi::stop();
            }
        }
    }

    pub fn handle_shortcut_captured(&mut self, vk: u16, mods: u8) {
        if !valid_shortcut(vk, mods) {
            return;
        }
        let prev_key = self.config.key;
        let prev_mods = self.config.modifiers;
        self.config.key = vk;
        self.config.modifiers = mods;
        if !self.register_configured_hotkey() {
            self.config.key = prev_key;
            self.config.modifiers = prev_mods;
            let _ = self.register_configured_hotkey();
            self.fail(tr(
                "No se pudo registrar ese atajo. Prueba otra combinación.",
                "Could not register that shortcut. Try another combination.",
            ));
            return;
        }
        if let Err(error) = self.config.save() {
            self.fail(&format!(
                "{} {error}",
                tr(
                    "No se pudieron guardar los ajustes.",
                    "Could not save settings."
                )
            ));
            return;
        }
        self.sync_ui();
    }

    pub fn handle_overlay_action(&mut self, raw: i32) {
        let Some(action) = OverlayAction::from_raw(raw) else {
            return;
        };
        match action {
            OverlayAction::Copy => {
                if self.copy_last().is_ok() {
                    self.overlay_error = false;
                    ffi::overlay_hide();
                    self.sync_ui();
                }
            }
            OverlayAction::Retry => {
                self.overlay_error = false;
                if self.last_text.is_some() {
                    self.retry_paste();
                } else {
                    ffi::overlay_hide();
                    self.start();
                }
            }
            OverlayAction::Dismiss => {
                self.overlay_error = false;
                ffi::overlay_hide();
                self.sync_ui();
            }
        }
    }

    pub fn toggle(&mut self) {
        if self.phase == Phase::Listening {
            self.stop();
        } else {
            self.start();
        }
    }

    pub fn start(&mut self) {
        if !self.has_model() {
            self.show_startup_notice(tr(
                "No hay ningún modelo descargado. Elige uno en Modelos en la barra de menú o ejecuta: dicta --download-model",
                "No speech model downloaded. Pick one under Models in the menu bar or run: dicta --download-model",
            ));
            return;
        }
        if self.phase == Phase::Finishing {
            self.phase = Phase::Idle;
            self.finishing_since = None;
            ffi::overlay_hide();
        }
        if self.phase != Phase::Idle || self.paused {
            return;
        }
        let Some(id) = self.sessions.begin() else {
            return;
        };
        self.id = Some(id);
        self.last_text = None;
        self.overlay_error = false;
        self.target_pid = ffi::frontmost_pid();
        match Capture::start(self.config.microphone.as_deref()) {
            Ok(capture) => {
                self.capture = Some(capture);
                self.began = Some(Instant::now());
                self.levels = [0.0; 9];
                self.phase = Phase::Listening;
                ffi::set_escape_tap_enabled(true);
                ffi::overlay_listening(&self.levels);
                self.sync_ui();
            }
            Err(error) => {
                self.fail(&format!("Microphone unavailable: {error}"));
            }
        }
    }

    fn run_options(&self) -> RunOptions {
        if self.config.cleanup {
            RunOptions {
                cleanup: true,
                vocabulary: Conservative::load().vocabulary_owned(),
            }
        } else {
            RunOptions::default()
        }
    }

    pub fn stop(&mut self) {
        if self
            .began
            .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
        {
            self.cancel();
            return;
        }
        let Some(capture) = self.capture.take() else {
            return;
        };
        let Some(id) = self.id else {
            self.cancel();
            return;
        };
        let options = self.run_options();
        let Some(worker) = self.worker.as_mut() else {
            self.cancel();
            return;
        };
        match capture
            .finish()
            .and_then(|recording| worker.submit_recording_with(id, recording, options))
        {
            Ok(_) => {
                self.phase = Phase::Processing;
                self.processing_started = Instant::now();
                ffi::overlay_processing(0.0);
                self.sync_ui();
            }
            Err(error) => self.fail(&error.to_string()),
        }
    }

    pub fn cancel(&mut self) {
        self.sessions.cancel();
        drop(self.capture.take());
        if let Some(worker) = &self.worker {
            worker.cancel();
        }
        ffi::set_escape_tap_enabled(false);
        self.id = None;
        self.paste_wait_since = None;
        self.finishing_since = None;
        self.overlay_error = false;
        self.phase = Phase::Idle;
        ffi::overlay_hide();
        self.sync_ui();
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.cancel();
        if paused {
            if let Some(worker) = &self.worker {
                let _ = worker.unload();
            }
        }
        self.paused = paused;
        self.sessions.set_paused(paused);
        let _ = self.register_configured_hotkey();
        self.sync_ui();
    }

    fn toggle_cleanup(&mut self) {
        self.config.cleanup = !self.config.cleanup;
        if let Err(error) = self.config.save() {
            self.fail(&format!(
                "{} {error}",
                tr(
                    "No se pudieron guardar los ajustes.",
                    "Could not save settings."
                )
            ));
        }
    }

    fn select_microphone(&mut self, mic: Option<String>) {
        self.cancel();
        self.config.microphone = mic;
        if let Err(error) = self.config.save() {
            self.fail(&format!(
                "{} {error}",
                tr(
                    "No se pudieron guardar los ajustes.",
                    "Could not save settings."
                )
            ));
        }
    }

    fn select_model(&mut self, catalog_index: usize) {
        let Some(model) = models::catalog().get(catalog_index) else {
            return;
        };
        if let Some(cache) = model.cache_path().ok().filter(|path| model.ready(path)) {
            self.activate_model(model.key(), cache);
            return;
        }
        drop(self.download.take());
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, events) = mpsc::channel();
        let key = model.key();
        let name = model.name.clone();
        let thread = thread::spawn(move || {
            let mut last_reported: Option<u8> = None;
            let result = models::download(model, |done, total| {
                if worker_cancel.load(Ordering::Acquire) {
                    return false;
                }
                let pct = ((done.saturating_mul(100)) / total.max(1)).min(100) as u8;
                if last_reported.is_none_or(|prev| pct >= prev.saturating_add(5) || pct == 100) {
                    last_reported = Some(pct);
                    let _ = tx.send(DownloadEvent::Progress(pct));
                    ffi::wake_main();
                }
                true
            });
            let done_msg = match result {
                Ok(path) => Ok((key, path)),
                Err(error) => Err(error.to_string()),
            };
            let _ = tx.send(DownloadEvent::Done(done_msg));
            ffi::wake_main();
        });
        self.download = Some(DownloadJob {
            model_name: name,
            percent: 0,
            cancel,
            events,
            thread: Some(thread),
        });
        self.sync_ui();
    }

    fn activate_model(&mut self, key: String, path: PathBuf) {
        self.cancel();
        self.worker = Some(Self::start_worker(path));
        self.config.model_id = key;
        self.config.choose_model = false;
        let _ = self.config.save();
        self.sync_ui();
    }

    pub fn copy_last(&mut self) -> Result<(), String> {
        let Some(text) = self.last_text.clone() else {
            return Err("No recent dictation text available".into());
        };
        if !ffi::copy_text(&text) {
            return Err("Could not copy text to macOS pasteboard".into());
        }
        Ok(())
    }

    fn retry_paste(&mut self) {
        if !ffi::ax_trusted(false) {
            ffi::ax_trusted(true);
            ffi::open_url(ACCESSIBILITY_URL);
            self.fail_retained(tr(
                "Permiso de Accesibilidad necesario para pegar. El texto sigue disponible.",
                "Accessibility permission required to paste. Your text is still available.",
            ));
            return;
        }
        self.target_pid = ffi::frontmost_pid();
        self.paste_wait_since = Some(Instant::now());
        self.phase = Phase::Pasting;
        self.processing_started = Instant::now();
        ffi::overlay_processing(0.0);
        self.sync_ui();
    }

    pub fn poll_events(&mut self) {
        self.poll_pending_restore();

        if self
            .capture
            .as_ref()
            .is_some_and(|c| c.levels.error.load(Ordering::Relaxed) != 0)
        {
            self.fail("Microphone disconnected or recording limit reached");
            return;
        }

        let mut completions = Vec::new();
        if let Some(worker) = &self.worker {
            while let Ok(item) = worker.completions.try_recv() {
                completions.push(item);
            }
        }
        for completion in completions {
            if !self.sessions.accept(completion.id) || self.id != Some(completion.id) {
                continue;
            }
            match completion.result {
                Ok(text) if !text.trim().is_empty() => {
                    let text = if self.config.cleanup {
                        Conservative::load().clean(&text)
                    } else {
                        text
                    };
                    self.last_text = Some(text);
                    if self.target_pid > 0 && ffi::frontmost_pid() != self.target_pid {
                        self.fail_retained(tr(
                            "Cambió la aplicación de destino. El texto sigue disponible.",
                            "Target application changed. Your text is still available.",
                        ));
                        return;
                    }
                    if !ffi::ax_trusted(false) {
                        if !self.ax_prompted {
                            self.ax_prompted = true;
                            ffi::ax_trusted(true);
                        }
                        self.fail_retained(tr(
                            "Permiso de Accesibilidad necesario para pegar. El texto sigue disponible.",
                            "Accessibility permission required to paste. Your text is still available.",
                        ));
                        return;
                    }
                    self.paste_wait_since = Some(Instant::now());
                    self.phase = Phase::Pasting;
                    self.sync_ui();
                }
                Ok(_) => {
                    self.fail(tr(
                        "Sin texto. Revisa el micrófono y vuelve a dictar.",
                        "No text. Check your microphone and try dictating again.",
                    ));
                    return;
                }
                Err(error) => {
                    self.fail(&error.to_string());
                    return;
                }
            }
        }

        if self.phase == Phase::Pasting {
            self.drive_paste();
        }

        if self.phase == Phase::Finishing
            && self
                .finishing_since
                .is_some_and(|at| at.elapsed() >= SUCCESS_OVERLAY_DURATION)
        {
            self.finishing_since = None;
            self.phase = Phase::Idle;
            ffi::overlay_hide();
            self.sync_ui();
        }

        self.poll_download();
    }

    pub fn tick(&mut self) {
        self.poll_events();
        match self.phase {
            Phase::Listening => {
                let raw = self
                    .capture
                    .as_ref()
                    .map(|c| c.levels.read())
                    .unwrap_or([0.0; 9]);
                for (cur, next) in self.levels.iter_mut().zip(raw) {
                    *cur += (next - *cur) * if next > *cur { 0.65 } else { 0.20 };
                }
                ffi::overlay_listening(&self.levels);
            }
            Phase::Processing | Phase::Pasting => {
                ffi::overlay_processing(self.processing_started.elapsed().as_secs_f32());
            }
            Phase::Finishing | Phase::Idle => {}
        }
    }

    fn drive_paste(&mut self) {
        if !ffi::modifiers_released() {
            if self
                .paste_wait_since
                .is_some_and(|at| at.elapsed() >= PASTE_MODIFIER_TIMEOUT)
            {
                self.fail_retained(tr(
                    "Suelta las teclas modificadoras y reintenta. El texto sigue disponible.",
                    "Release modifier keys and retry. Your text is still available.",
                ));
            }
            return;
        }
        if self.target_pid > 0 && ffi::frontmost_pid() != self.target_pid {
            self.fail_retained(tr(
                "Cambió la aplicación de destino. El texto sigue disponible.",
                "Target application changed. Your text is still available.",
            ));
            return;
        }
        if !ffi::ax_trusted(false) {
            self.fail_retained(tr(
                "Permiso de Accesibilidad necesario para pegar. El texto sigue disponible.",
                "Accessibility permission required to paste. Your text is still available.",
            ));
            return;
        }
        let Some(text) = self.last_text.clone() else {
            self.cancel();
            return;
        };
        let Some(tx) = PasteboardTransaction::prepare(&text) else {
            self.fail_retained(tr(
                "No se pudo acceder al portapapeles. El texto sigue disponible.",
                "Could not access the pasteboard. Your text is still available.",
            ));
            return;
        };
        if !ffi::paste_cmd_v() {
            tx.restore_if_unchanged();
            self.fail_retained(tr(
                "No se pudo enviar Cmd+V. El texto sigue disponible.",
                "Could not send Cmd+V. Your text is still available.",
            ));
            return;
        }

        // Restore any previously queued snapshot before replacing it.
        if let Some(prev) = self.pending_restore.take() {
            prev.transaction.restore_if_unchanged();
        }
        self.pending_restore = Some(PendingRestore {
            transaction: tx,
            restore_at: Instant::now() + PASTE_RESTORE_DELAY,
        });
        ffi::set_escape_tap_enabled(false);
        self.last_text = None;
        self.id = None;
        self.paste_wait_since = None;
        self.phase = Phase::Finishing;
        self.finishing_since = Some(Instant::now());
        ffi::overlay_success();
        self.sync_ui();
    }

    fn poll_pending_restore(&mut self) {
        if self
            .pending_restore
            .as_ref()
            .is_some_and(|pending| Instant::now() >= pending.restore_at)
        {
            if let Some(pending) = self.pending_restore.take() {
                pending.transaction.restore_if_unchanged();
            }
            self.sync_ui();
        }
    }

    fn poll_download(&mut self) {
        let mut finished: Option<Result<(String, PathBuf), String>> = None;
        let mut progress_changed = false;
        if let Some(job) = self.download.as_mut() {
            while let Ok(ev) = job.events.try_recv() {
                match ev {
                    DownloadEvent::Progress(pct) => {
                        job.percent = pct;
                        progress_changed = true;
                    }
                    DownloadEvent::Done(res) => {
                        finished = Some(res);
                    }
                }
            }
        }
        if let Some(result) = finished {
            drop(self.download.take());
            match result {
                Ok((key, path)) => self.activate_model(key, path),
                Err(error) => {
                    self.fail(&format!(
                        "{} {error}",
                        tr("Error al descargar el modelo:", "Model download failed:")
                    ));
                }
            }
        } else if progress_changed {
            self.sync_ui();
        }
    }

    fn fail_retained(&mut self, message: &str) {
        let retained = self.last_text.take();
        self.cancel();
        self.last_text = retained;
        self.overlay_error = true;
        self.show_error_card(message);
        self.sync_ui();
    }

    pub fn fail(&mut self, error: &str) {
        let retained = self.last_text.take();
        self.cancel();
        self.last_text = retained;
        let message = if self.last_text.is_some() {
            tr(
                "No se confirmó el pegado. El texto sigue disponible.",
                "Paste was not confirmed. Your text is still available.",
            )
            .to_string()
        } else if error.contains("micrófono") || error.to_lowercase().contains("microphone") {
            tr(
                "El micrófono no está disponible. Revisa la selección.",
                "Microphone unavailable. Check the selected input.",
            )
            .to_string()
        } else {
            error.to_string()
        };
        self.overlay_error = true;
        self.show_error_card(&message);
        self.sync_ui();
    }

    pub fn status_json(&self) -> serde_json::Value {
        serde_json::json!({
            "ok": true,
            "phase": self.phase.as_str(),
            "paused": self.paused,
            "model_ready": self.has_model(),
            "downloading": self.download.is_some(),
            "has_last_text": self.last_text.is_some(),
            "accessibility": ffi::ax_trusted(false),
            "shortcut": shortcut(self.config.key, self.config.modifiers),
        })
    }
}

impl Drop for Application {
    fn drop(&mut self) {
        self.cancel();
        drop(self.download.take());
        if let Some(pending) = self.pending_restore.take() {
            pending.transaction.restore_if_unchanged();
        }
    }
}
