//! Linux desktop coordinator: session lifecycle, capture, worker, paste, and model downloads.
use super::{
    autostart,
    clipboard::{self, CopyOwner},
    dbus::{Notifier, SessionBus},
    session_env::DisplayServer,
    sys,
    tray::{ModelMenuItem, TrayState},
    wayland::{self, WaylandInsertOutcome, WaylandTools},
    x11::{Window, X11},
};
use crate::{
    audio::capture::{microphones, Capture},
    cleanup::{Conservative, TextCleaner},
    config::Config,
    engine::{Backend, RunOptions, Worker, WorkerOptions},
    locale::{shortcut, text as tr},
    models,
    session::Sessions,
};
use std::ffi::c_int;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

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

enum DownloadEvent {
    Progress(u8),
    Done(Result<(String, PathBuf), String>),
}

struct DownloadJob {
    model_name: String,
    cancel: Arc<AtomicBool>,
    events: Receiver<DownloadEvent>,
    thread: Option<JoinHandle<()>>,
    notify_id: u32,
}

impl Drop for DownloadJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

enum ActivePaste {
    X11(clipboard::Paste),
    Wayland {
        rx: Receiver<Result<WaylandInsertOutcome, String>>,
        thread: Option<JoinHandle<()>>,
    },
}

impl Drop for ActivePaste {
    fn drop(&mut self) {
        if let Self::Wayland { thread, .. } = self {
            if let Some(handle) = thread.take() {
                let _ = handle.join();
            }
        }
    }
}

pub struct Application {
    pub config: Config,
    pub paused: bool,
    pub phase: Phase,
    pub last_text: Option<String>,
    pub display_server: DisplayServer,
    pub microphones: Vec<String>,
    worker: Option<Worker>,
    sessions: Sessions,
    capture: Option<Capture>,
    id: Option<u64>,
    target_window: Window,
    target_is_terminal: bool,
    paste: Option<ActivePaste>,
    injected: bool,
    began: Option<Instant>,
    finishing_since: Option<Instant>,
    download: Option<DownloadJob>,
    copy_owner: Option<CopyOwner>,
    wake_fd: c_int,
    wayland_tools: WaylandTools,
}

impl Application {
    pub fn new(
        config: Config,
        display_server: DisplayServer,
        wake_fd: c_int,
        model_override: Option<PathBuf>,
        wayland_tools: WaylandTools,
    ) -> Self {
        let initial_model = model_override.or_else(|| {
            let selected = models::selected(&config.model_id);
            let cache = selected.cache_path().ok()?;
            selected.ready(&cache).then_some(cache)
        });
        let worker = initial_model.map(|path| Self::start_worker(path, wake_fd));
        Self {
            config,
            paused: false,
            phase: Phase::Idle,
            last_text: None,
            display_server,
            microphones: microphones().unwrap_or_default(),
            worker,
            sessions: Sessions::default(),
            capture: None,
            id: None,
            target_window: 0,
            target_is_terminal: false,
            paste: None,
            injected: false,
            began: None,
            finishing_since: None,
            download: None,
            copy_owner: None,
            wake_fd,
            wayland_tools,
        }
    }

    fn start_worker(path: PathBuf, wake_fd: c_int) -> Worker {
        Worker::start_with(
            path,
            Backend::Gpu,
            WorkerOptions {
                measure_voice: false,
                on_complete: Some(Box::new(move || sys::wake_fd(wake_fd))),
            },
        )
    }

    pub fn has_model(&self) -> bool {
        self.worker.is_some()
    }

    pub fn needs_fast_poll(&self) -> bool {
        self.phase != Phase::Idle || self.download.is_some()
    }

    pub fn refresh_microphones(&mut self) {
        self.microphones = microphones().unwrap_or_default();
    }

    pub fn tray_state(&self) -> TrayState {
        let icon_name = if self.paused {
            "microphone-disabled-symbolic"
        } else if self.phase == Phase::Listening {
            "media-record-symbolic"
        } else if matches!(self.phase, Phase::Processing | Phase::Pasting)
            || self.download.is_some()
        {
            "emblem-synchronizing-symbolic"
        } else {
            "audio-input-microphone-symbolic"
        };

        let tooltip = if self.paused {
            format!("Dicta · {}", tr("Pausado", "Paused"))
        } else if let Some(job) = &self.download {
            format!(
                "Dicta · {} {}",
                tr("Descargando", "Downloading"),
                job.model_name
            )
        } else if !self.has_model() {
            format!(
                "Dicta · {}",
                tr("Sin modelo descargado", "No model downloaded")
            )
        } else {
            match self.display_server {
                DisplayServer::X11 => format!(
                    "Dicta · {} {} {}",
                    tr("Pulsa", "Press"),
                    shortcut(self.config.key, self.config.modifiers),
                    tr("para iniciar/detener", "to start/stop")
                ),
                DisplayServer::Wayland { .. } => format!(
                    "Dicta · {}",
                    tr("Listo (dicta --toggle)", "Ready (dicta --toggle)")
                ),
            }
        };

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
        let model_items = indices
            .into_iter()
            .filter_map(|idx| {
                let model = catalog.get(idx)?;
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
                Some(ModelMenuItem {
                    catalog_index: idx,
                    label: format!("{} ({size_mb} MiB · {suffix})", model.name),
                    checked: model.key() == active_key && ready,
                })
            })
            .collect();

        TrayState {
            icon_name,
            tooltip,
            listening: self.phase == Phase::Listening,
            paused: self.paused,
            model_ready: self.has_model(),
            cleanup: self.config.cleanup,
            autostart: autostart::enabled(),
            has_last_text: self.last_text.is_some(),
            selected_mic: self.config.microphone.clone(),
            microphones: self.microphones.clone(),
            models: model_items,
        }
    }

    pub fn toggle(&mut self, x11: Option<&mut X11>, bus: Option<&SessionBus>, notifier: &Notifier) {
        if self.phase == Phase::Listening {
            self.stop(x11, bus, notifier);
        } else {
            self.start(x11, bus, notifier);
        }
    }

    pub fn start(
        &mut self,
        mut x11: Option<&mut X11>,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) {
        if !self.has_model() {
            notifier.notify(
                bus,
                0,
                "Dicta",
                tr(
                    "No hay ningún modelo descargado. Elige uno en Modelos o ejecuta: dicta --download-model",
                    "No speech model downloaded. Pick one under Models or run: dicta --download-model",
                ),
                5000,
            );
            return;
        }
        if self.phase == Phase::Finishing {
            self.phase = Phase::Idle;
            self.finishing_since = None;
        }
        if self.phase != Phase::Idle || self.paused {
            return;
        }
        let Some(id) = self.sessions.begin() else {
            return;
        };
        self.id = Some(id);
        self.last_text = None;
        if let Some(x) = x11.as_deref() {
            let win = x.focused_window();
            self.target_window = win;
            self.target_is_terminal = x.is_terminal_window(win);
        } else {
            self.target_window = 0;
            self.target_is_terminal = false;
        }
        match Capture::start(self.config.microphone.as_deref()) {
            Ok(capture) => {
                self.capture = Some(capture);
                self.began = Some(Instant::now());
                self.phase = Phase::Listening;
                if let Some(x) = x11.as_deref_mut() {
                    x.set_escape_grab(true);
                }
            }
            Err(error) => {
                self.fail(
                    &format!("Microphone unavailable: {error}"),
                    x11,
                    bus,
                    notifier,
                );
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

    pub fn stop(&mut self, x11: Option<&mut X11>, bus: Option<&SessionBus>, notifier: &Notifier) {
        if self
            .began
            .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
        {
            self.cancel(x11);
            return;
        }
        let Some(capture) = self.capture.take() else {
            return;
        };
        let Some(id) = self.id else {
            self.cancel(x11);
            return;
        };
        let options = self.run_options();
        let Some(worker) = self.worker.as_mut() else {
            self.cancel(x11);
            return;
        };
        match capture
            .finish()
            .and_then(|recording| worker.submit_recording_with(id, recording, options))
        {
            Ok(_) => {
                self.phase = Phase::Processing;
            }
            Err(error) => self.fail(&error.to_string(), x11, bus, notifier),
        }
    }

    pub fn cancel(&mut self, x11: Option<&mut X11>) {
        self.sessions.cancel();
        drop(self.capture.take());
        if let Some(worker) = &self.worker {
            worker.cancel();
        }
        drop(self.paste.take());
        if let Some(x) = x11 {
            x.set_escape_grab(false);
        }
        self.id = None;
        self.injected = false;
        self.finishing_since = None;
        self.phase = Phase::Idle;
    }

    pub fn set_paused(&mut self, paused: bool, mut x11: Option<&mut X11>) {
        self.cancel(x11.as_deref_mut());
        if paused {
            if let Some(worker) = &self.worker {
                let _ = worker.unload();
            }
        }
        self.paused = paused;
        self.sessions.set_paused(paused);
        if let Some(x) = x11 {
            x.set_paused(paused);
        }
    }

    pub fn toggle_cleanup(&mut self, bus: Option<&SessionBus>, notifier: &Notifier) {
        self.config.cleanup = !self.config.cleanup;
        if let Err(error) = self.config.save() {
            notifier.notify(
                bus,
                0,
                "Dicta",
                &format!(
                    "{} {error}",
                    tr(
                        "No se pudieron guardar los ajustes.",
                        "Could not save settings."
                    )
                ),
                4000,
            );
        }
    }

    pub fn select_microphone(
        &mut self,
        mic: Option<String>,
        x11: Option<&mut X11>,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) {
        self.cancel(x11);
        self.config.microphone = mic;
        if let Err(error) = self.config.save() {
            notifier.notify(
                bus,
                0,
                "Dicta",
                &format!(
                    "{} {error}",
                    tr(
                        "No se pudieron guardar los ajustes.",
                        "Could not save settings."
                    )
                ),
                4000,
            );
        }
    }

    pub fn select_model(
        &mut self,
        catalog_index: usize,
        x11: Option<&mut X11>,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) {
        let Some(model) = models::catalog().get(catalog_index) else {
            return;
        };
        if let Ok(cache) = model.cache_path() {
            if model.ready(&cache) {
                self.activate_model(model.key(), cache, x11, bus, notifier);
                return;
            }
        }
        // Start background download with throttled progress notifications.
        drop(self.download.take());
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, events) = mpsc::channel();
        let wake_fd = self.wake_fd;
        let key = model.key();
        let name = model.name.clone();
        let notify_id = notifier.notify(
            bus,
            0,
            "Dicta",
            &format!("{} {name}…", tr("Descargando", "Downloading")),
            3000,
        );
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
                    sys::wake_fd(wake_fd);
                }
                true
            });
            let done_msg = match result {
                Ok(path) => Ok((key, path)),
                Err(error) => Err(error.to_string()),
            };
            let _ = tx.send(DownloadEvent::Done(done_msg));
            sys::wake_fd(wake_fd);
        });
        self.download = Some(DownloadJob {
            model_name: name,
            cancel,
            events,
            thread: Some(thread),
            notify_id,
        });
    }

    fn activate_model(
        &mut self,
        key: String,
        path: PathBuf,
        x11: Option<&mut X11>,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) {
        self.cancel(x11);
        self.worker = Some(Self::start_worker(path, self.wake_fd));
        self.config.model_id = key;
        self.config.choose_model = false;
        let _ = self.config.save();
        notifier.notify(
            bus,
            0,
            "Dicta",
            tr("Modelo listo para dictar.", "Model ready for dictation."),
            3000,
        );
    }

    pub fn copy_last(
        &mut self,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) -> Result<(), String> {
        let Some(text) = self.last_text.clone() else {
            return Err("No recent dictation text available".into());
        };
        match self.display_server {
            DisplayServer::X11 => {
                self.copy_owner = Some(CopyOwner::start(text)?);
            }
            DisplayServer::Wayland { .. } => {
                wayland::copy_text(&text)?;
            }
        }
        notifier.notify(
            bus,
            0,
            "Dicta",
            tr(
                "Texto copiado al portapapeles.",
                "Copied text to clipboard.",
            ),
            2500,
        );
        Ok(())
    }

    pub fn poll_events(
        &mut self,
        mut x11: Option<&mut X11>,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) {
        if self
            .capture
            .as_ref()
            .is_some_and(|c| c.levels.error.load(Ordering::Relaxed) != 0)
        {
            self.fail(
                "Microphone disconnected or recording limit reached",
                x11.as_deref_mut(),
                bus,
                notifier,
            );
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
                    if let Some(x) = x11.as_deref() {
                        if self.target_window != 0 && x.focused_window() != self.target_window {
                            self.fail(
                                "Target window changed; text kept for recovery",
                                x11.as_deref_mut(),
                                bus,
                                notifier,
                            );
                            return;
                        }
                    }
                    self.injected = false;
                    self.phase = Phase::Pasting;
                }
                Ok(_) => {
                    self.fail(
                        tr(
                            "Sin texto. Revisa el micrófono y vuelve a dictar.",
                            "No text. Check your microphone and try dictating again.",
                        ),
                        x11.as_deref_mut(),
                        bus,
                        notifier,
                    );
                    return;
                }
                Err(error) => {
                    self.fail(&error.to_string(), x11.as_deref_mut(), bus, notifier);
                    return;
                }
            }
        }

        if self.phase == Phase::Pasting {
            self.drive_paste(x11.as_deref_mut(), bus, notifier);
        }

        if self.phase == Phase::Finishing
            && self
                .finishing_since
                .is_some_and(|at| at.elapsed() >= Duration::from_millis(300))
        {
            self.finishing_since = None;
            self.phase = Phase::Idle;
        }

        self.poll_download(x11, bus, notifier);
    }

    fn drive_paste(
        &mut self,
        mut x11: Option<&mut X11>,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) {
        match self.display_server {
            DisplayServer::X11 => {
                if !self.injected && x11.as_deref().is_none_or(X11::modifiers_released) {
                    if self.paste.is_none() {
                        if let Some(x) = x11.as_deref() {
                            if self.target_window != 0 && x.focused_window() != self.target_window {
                                self.fail(
                                    "Target window changed; text kept for recovery",
                                    x11,
                                    bus,
                                    notifier,
                                );
                                return;
                            }
                        }
                        let Some(text) = self.last_text.clone() else {
                            self.cancel(x11);
                            return;
                        };
                        self.paste = Some(ActivePaste::X11(clipboard::Paste::start(
                            text,
                            self.wake_fd,
                        )));
                    }
                    let ready = match self.paste.as_ref() {
                        Some(ActivePaste::X11(p)) => p.published.try_recv().ok(),
                        _ => None,
                    };
                    if let Some(ready) = ready {
                        match ready {
                            Ok(()) => {
                                let inject_res = match x11.as_deref() {
                                    Some(x) => {
                                        if self.target_window != 0
                                            && x.focused_window() != self.target_window
                                        {
                                            Err("Target window changed".into())
                                        } else {
                                            x.inject_paste(self.target_is_terminal)
                                        }
                                    }
                                    None => Err("X11 unavailable".into()),
                                };
                                if let Some(ActivePaste::X11(p)) = self.paste.as_ref() {
                                    match inject_res {
                                        Ok(()) => {
                                            p.mark_injected();
                                            self.injected = true;
                                        }
                                        Err(error) => {
                                            p.mark_failed();
                                            self.fail(&error, x11, bus, notifier);
                                            return;
                                        }
                                    }
                                }
                            }
                            Err(error) => {
                                self.fail(&error, x11, bus, notifier);
                                return;
                            }
                        }
                    }
                }
                let outcome = match self.paste.as_ref() {
                    Some(ActivePaste::X11(p)) => p.outcomes.try_recv().ok(),
                    _ => None,
                };
                if let Some(outcome) = outcome {
                    drop(self.paste.take());
                    if let Some(x) = x11.as_deref_mut() {
                        x.set_escape_grab(false);
                    }
                    let _ = outcome.received_at;
                    match outcome.result {
                        Ok(()) => {
                            self.last_text = None;
                            self.id = None;
                            self.injected = false;
                            self.phase = Phase::Finishing;
                            self.finishing_since = Some(Instant::now());
                        }
                        Err(error) => self.fail(&error, x11, bus, notifier),
                    }
                }
            }
            DisplayServer::Wayland { .. } => {
                if self.paste.is_none() {
                    let Some(text) = self.last_text.clone() else {
                        self.cancel(x11);
                        return;
                    };
                    let tools = self.wayland_tools;
                    let wake_fd = self.wake_fd;
                    let (tx, rx) = mpsc::channel();
                    let thread = thread::spawn(move || {
                        let res = wayland::insert_text(&text, &tools);
                        let _ = tx.send(res);
                        sys::wake_fd(wake_fd);
                    });
                    self.paste = Some(ActivePaste::Wayland {
                        rx,
                        thread: Some(thread),
                    });
                }
                let result = match self.paste.as_ref() {
                    Some(ActivePaste::Wayland { rx, .. }) => rx.try_recv().ok(),
                    _ => None,
                };
                if let Some(result) = result {
                    drop(self.paste.take());
                    match result {
                        Ok(WaylandInsertOutcome::Pasted) => {
                            self.last_text = None;
                            self.id = None;
                            self.phase = Phase::Finishing;
                            self.finishing_since = Some(Instant::now());
                        }
                        Ok(WaylandInsertOutcome::CopiedOnly) => {
                            self.id = None;
                            self.phase = Phase::Idle;
                            notifier.notify(
                                bus,
                                0,
                                "Dicta",
                                tr(
                                    "Texto copiado al portapapeles — pulsa Ctrl+V.",
                                    "Copied to clipboard — press Ctrl+V.",
                                ),
                                3500,
                            );
                        }
                        Err(error) => self.fail(&error, x11, bus, notifier),
                    }
                }
            }
        }
    }

    fn poll_download(
        &mut self,
        x11: Option<&mut X11>,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) {
        let mut finished: Option<Result<(String, PathBuf), String>> = None;
        if let Some(job) = self.download.as_mut() {
            while let Ok(ev) = job.events.try_recv() {
                match ev {
                    DownloadEvent::Progress(pct) => {
                        job.notify_id = notifier.notify(
                            bus,
                            job.notify_id,
                            "Dicta",
                            &format!(
                                "{} {}: {pct}%",
                                tr("Descargando", "Downloading"),
                                job.model_name
                            ),
                            2500,
                        );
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
                Ok((key, path)) => self.activate_model(key, path, x11, bus, notifier),
                Err(error) => {
                    notifier.notify(
                        bus,
                        0,
                        "Dicta",
                        &format!(
                            "{} {error}",
                            tr("Error al descargar el modelo:", "Model download failed:")
                        ),
                        5000,
                    );
                }
            }
        }
    }

    fn fail(
        &mut self,
        error: &str,
        x11: Option<&mut X11>,
        bus: Option<&SessionBus>,
        notifier: &Notifier,
    ) {
        let retained = self.last_text.take();
        self.cancel(x11);
        self.last_text = retained;
        let message = if self.last_text.is_some() {
            tr(
                "No se confirmó el pegado. Usa 'Copiar último resultado' en la bandeja o `dicta --copy-last`.",
                "Paste was not confirmed. Use 'Copy last result' from the tray or `dicta --copy-last`.",
            )
            .to_string()
        } else {
            error.to_string()
        };
        notifier.notify(bus, 0, "Dicta", &message, 5000);
    }

    pub fn status_json(&self) -> serde_json::Value {
        let (display, xwayland) = match self.display_server {
            DisplayServer::X11 => ("x11", false),
            DisplayServer::Wayland { has_xwayland } => ("wayland", has_xwayland),
        };
        serde_json::json!({
            "ok": true,
            "phase": self.phase.as_str(),
            "paused": self.paused,
            "model_ready": self.has_model(),
            "downloading": self.download.is_some(),
            "has_last_text": self.last_text.is_some(),
            "display": display,
            "xwayland": xwayland,
        })
    }
}

impl Drop for Application {
    fn drop(&mut self) {
        self.cancel(None);
        drop(self.download.take());
        drop(self.copy_owner.take());
    }
}
