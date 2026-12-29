//! Platform-agnostic Slint application controller. All OS glue lives in `crate::platform`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::audio::{list_input_devices, rms_to_visual, AudioCapture};
use crate::config::{
    is_autostart_enabled, models_dir, set_autostart, AppConfig, DictationLang, HotkeyMode,
    OverlayMode, UiLang,
};
use crate::engine::{EngineCommand, EngineEvent, EngineHandle};
use crate::hotkey::{HotkeyEvent, HotkeyManager};
use crate::i18n::{lang_display_name, Strings};
use crate::models::{
    default_setup_ready, delete_pack, import_manual_files, installed_languages, installed_packs,
    required_models_ready, start_download_all, start_download_default, start_download_pack,
    DownloadEvent, DownloadHandle, PackSpec, PACK_CATALOG,
};
use crate::paste::paste_or_copy;
use crate::wake::{self, WakeHandle};

slint::include_modules!();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppState {
    NoModels,
    LoadingModels,
    Ready,
    Listening,
    Processing,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayPhase {
    Hidden,
    Listening,
    Processing,
    SuccessFlash,
    ErrorFlash,
}

struct OverlayData {
    phase: OverlayPhase,
    mode: OverlayMode,
    rms: f32,
    rms_history: [f32; 8],
    lang_badge: String,
    preview_text: String,
    status_text: String,
    flash_until: Option<Instant>,
}

impl Default for OverlayData {
    fn default() -> Self {
        Self {
            phase: OverlayPhase::Hidden,
            mode: OverlayMode::Droplet,
            rms: 0.0,
            rms_history: [0.0; 8],
            lang_badge: "AUTO".to_string(),
            preview_text: String::new(),
            status_text: String::new(),
            flash_until: None,
        }
    }
}

impl OverlayData {
    fn is_visible(&self) -> bool {
        self.phase != OverlayPhase::Hidden
    }

    fn push_rms(&mut self, value: f32) {
        let c = value.clamp(0.0, 1.0);
        if c > self.rms {
            self.rms = self.rms * 0.45 + c * 0.55;
        } else {
            self.rms = self.rms * 0.78 + c * 0.22;
        }
        self.rms_history.rotate_left(1);
        self.rms_history[7] = self.rms;
    }

    fn start_flash(&mut self, phase: OverlayPhase, duration: Duration, status_text: String) {
        self.phase = phase;
        self.flash_until = Some(Instant::now() + duration);
        self.status_text = status_text;
        self.rms = 0.0;
    }

    fn tick_flash(&mut self) -> bool {
        if let Some(deadline) = self.flash_until {
            if Instant::now() >= deadline {
                self.flash_until = None;
                self.phase = OverlayPhase::Hidden;
                self.preview_text.clear();
                return true;
            }
        }
        false
    }
}

struct DownloadProgressUi {
    file_name: String,
    mirror_host: String,
    file_index: usize,
    total_files: usize,
    bytes_done: u64,
    bytes_total: Option<u64>,
    overall_progress: f32,
    unpacking: bool,
}

struct AppController {
    main_ui: MainWindow,
    overlay_ui: OverlayWindow,
    wake: WakeHandle,
    anim_timer: Timer,
    start_instant: Instant,

    config: AppConfig,
    state: AppState,
    error_text: Option<String>,
    engine: EngineHandle,
    hotkeys: HotkeyManager,
    overlay: OverlayData,

    tray: Option<crate::platform::tray::TrayHandle>,

    audio_capture: Option<AudioCapture>,
    audio_rx: Option<Receiver<Vec<f32>>>,
    rms_bits: Arc<AtomicU32>,

    download: Option<DownloadHandle>,
    download_ui: Option<DownloadProgressUi>,
    models_notice: Option<(String, bool)>,
    hotkey_warning: Option<String>,
    recording_hotkey: bool,

    installed_pack_ids: HashSet<String>,
    installed_langs: Vec<(String, String)>,
    input_devices: Vec<String>,
    setup_ready: bool,

    show_packs_view: bool,
    pack_search: String,
    overlay_shown: bool,
    quitting: bool,
}

impl AppController {
    fn strings(&self) -> &'static Strings {
        Strings::for_lang(self.config.ui_lang)
    }

    fn save_config(&self) {
        let _ = self.config.save();
    }

    fn sync_ui(&self) {
        let s = self.strings();
        let ui = &self.main_ui;
        let show_setup = !self.setup_ready || self.download.is_some();

        // Adaptive height
        let h = if self.show_packs_view {
            520.0
        } else {
            let mut base = if show_setup {
                if self.download_ui.is_some() {
                    582.0
                } else {
                    534.0
                }
            } else {
                452.0
            };
            if self.state == AppState::Error || self.hotkey_warning.is_some() {
                base += 30.0;
            }
            if show_setup && self.models_notice.is_some() {
                base += 20.0;
            }
            base
        };
        ui.set_window_height(h);
        ui.set_show_packs(self.show_packs_view);
        ui.set_show_setup(show_setup);
        ui.set_ui_lang_index(if self.config.ui_lang == UiLang::Ru { 0 } else { 1 });

        let (sk, sl) = match self.state {
            AppState::NoModels => (0, s.status_no_models),
            AppState::LoadingModels => (1, s.status_loading),
            AppState::Ready => (2, s.status_ready),
            AppState::Listening => (3, s.status_listening),
            AppState::Processing => (4, s.status_processing),
            AppState::Error => (5, s.status_error),
        };
        ui.set_status_kind(sk);
        ui.set_status_label(sl.into());
        ui.set_error_text(self.error_text.as_deref().unwrap_or("").into());
        ui.set_hotkey_warning(self.hotkey_warning.as_deref().unwrap_or("").into());

        // Localized strings
        ui.set_s_app_title(s.app_title.into());
        ui.set_s_section_dictation(s.section_dictation.to_uppercase().into());
        ui.set_s_label_hotkey(s.label_hotkey.into());
        ui.set_s_hotkey_record(s.hotkey_record.into());
        ui.set_s_hotkey_recording(s.hotkey_recording.into());
        ui.set_s_hotkey_cancel(s.hotkey_cancel_hint.into());
        ui.set_s_label_mode(s.label_mode.into());
        ui.set_s_mode_toggle(s.mode_toggle.into());
        ui.set_s_mode_hold(s.mode_hold.into());
        ui.set_s_label_lang(s.label_lang.into());
        ui.set_s_packs_btn(format!("{} [{}] ›", s.packs_btn, self.installed_pack_ids.len()).into());

        ui.set_s_section_indicator(s.section_indicator.to_uppercase().into());
        ui.set_s_label_mic(s.label_mic.into());
        ui.set_s_mic_refresh(s.mic_refresh.into());
        ui.set_s_label_overlay(s.label_overlay.into());
        ui.set_s_overlay_droplet(s.overlay_droplet.into());
        ui.set_s_overlay_bar(s.overlay_bar.into());
        ui.set_s_label_options(s.label_options.into());
        ui.set_s_chk_auto_paste(s.chk_auto_paste.into());
        ui.set_s_chk_auto_paragraphs(s.chk_auto_paragraphs.into());
        ui.set_s_chk_auto_start(s.chk_auto_start.into());

        ui.set_s_preview_label(s.preview_label.into());
        ui.set_s_preview_hint(s.preview_hint.into());

        ui.set_s_models_title(s.models_title.to_uppercase().into());
        if let Some(ref p) = self.download_ui {
            ui.set_s_models_spec(
                format!("{}/{}", (p.file_index + 1).min(p.total_files), p.total_files).into(),
            );
        } else {
            ui.set_s_models_spec(s.models_spec.into());
        }
        ui.set_s_models_download(s.models_download.into());
        ui.set_s_models_more_langs(s.models_more_langs.into());
        ui.set_s_models_cancel(s.models_cancel.into());
        ui.set_s_models_import(s.models_import.into());

        ui.set_s_packs_title(s.packs_title.into());
        ui.set_s_packs_back(s.packs_back.into());
        ui.set_s_packs_search(s.packs_search.into());
        let all_installed = self.installed_pack_ids.len() >= PACK_CATALOG.len();
        ui.set_all_packs_installed(all_installed);
        ui.set_s_packs_download_all(
            if all_installed {
                s.packs_all_installed
            } else {
                s.packs_download_all
            }
            .into(),
        );
        ui.set_s_packs_download_one(s.packs_download_one.into());
        ui.set_s_packs_delete(s.packs_delete.into());
        ui.set_s_packs_count(
            format!("{}/{}", self.installed_pack_ids.len(), PACK_CATALOG.len()).into(),
        );

        // Hotkey badges
        ui.set_recording_hotkey(self.recording_hotkey);
        let badges: Vec<SharedString> = self
            .config
            .hotkey
            .badges()
            .into_iter()
            .map(SharedString::from)
            .collect();
        ui.set_hotkey_badges(ModelRc::from(Rc::new(VecModel::from(badges))));
        ui.set_hotkey_mode_index(if self.config.hotkey_mode == HotkeyMode::Toggle {
            0
        } else {
            1
        });
        ui.set_overlay_mode_index(if self.config.overlay_mode == OverlayMode::Droplet {
            0
        } else {
            1
        });
        ui.set_auto_paste(self.config.auto_paste);
        ui.set_auto_paragraphs(self.config.auto_paragraphs);
        ui.set_auto_start(self.config.auto_start);

        // Current language + dropdown options
        let current_lang = match &self.config.dictation_lang {
            DictationLang::Auto => s.lang_auto.to_string(),
            DictationLang::Fixed(code) => {
                let cname = self
                    .installed_langs
                    .iter()
                    .find(|(c, _)| c.eq_ignore_ascii_case(code))
                    .map(|(_, n)| n.as_str())
                    .unwrap_or(code.as_str());
                lang_display_name(code, cname, self.config.ui_lang)
            }
        };
        ui.set_current_lang_text(current_lang.into());
        let mut lang_opts = vec![ComboOption {
            label: s.lang_auto.into(),
            selected: self.config.dictation_lang == DictationLang::Auto,
        }];
        for (code, cname) in &self.installed_langs {
            lang_opts.push(ComboOption {
                label: lang_display_name(code, cname, self.config.ui_lang).into(),
                selected: self.config.dictation_lang == DictationLang::Fixed(code.clone()),
            });
        }
        ui.set_lang_options(ModelRc::from(Rc::new(VecModel::from(lang_opts))));

        // Current mic + dropdown options
        let mic_label = self
            .config
            .input_device
            .as_deref()
            .unwrap_or(s.mic_default);
        ui.set_current_mic_text(mic_label.into());
        let mut mic_opts = vec![ComboOption {
            label: s.mic_default.into(),
            selected: self.config.input_device.is_none(),
        }];
        for dev in &self.input_devices {
            mic_opts.push(ComboOption {
                label: dev.as_str().into(),
                selected: self.config.input_device.as_deref() == Some(dev.as_str()),
            });
        }
        ui.set_mic_options(ModelRc::from(Rc::new(VecModel::from(mic_opts))));

        // Download progress & notice
        ui.set_downloading(self.download.is_some());
        if let Some(ref p) = self.download_ui {
            ui.set_has_download_ui(true);
            let pct = (p.overall_progress.clamp(0.0, 1.0) * 100.0).round() as usize;
            ui.set_dl_left_text(
                format!(
                    "{}/{} · {}",
                    (p.file_index + 1).min(p.total_files),
                    p.total_files,
                    p.file_name
                )
                .into(),
            );
            ui.set_dl_pct_text(format!("{pct}%").into());
            ui.set_dl_progress(p.overall_progress.clamp(0.0, 1.0));
            let detail = if p.unpacking {
                format!("{} · {}", s.models_unpacking, p.file_name)
            } else {
                let done_mb = p.bytes_done as f32 / (1024.0 * 1024.0);
                match p.bytes_total {
                    Some(tot) if tot > 0 => {
                        let tot_mb = tot as f32 / (1024.0 * 1024.0);
                        format!(
                            "{} · {done_mb:.1}/{tot_mb:.1} MB · {}",
                            s.models_downloading, p.mirror_host
                        )
                    }
                    _ => format!(
                        "{} · {done_mb:.1} MB · {}",
                        s.models_downloading, p.mirror_host
                    ),
                }
            };
            ui.set_dl_detail_text(detail.into());
        } else {
            ui.set_has_download_ui(false);
        }

        if let Some((ref msg, is_err)) = self.models_notice {
            let prefix = if is_err { "×" } else { "✓" };
            ui.set_has_models_notice(true);
            ui.set_models_notice(format!("{prefix} {msg}").into());
            ui.set_models_notice_err(is_err);
        } else {
            ui.set_has_models_notice(false);
        }

        self.sync_packs_model();
    }

    fn sync_packs_model(&self) {
        let query = self.pack_search.trim().to_ascii_lowercase();
        let items: Vec<PackItem> = PACK_CATALOG
            .iter()
            .enumerate()
            .filter(|(_, p)| query.is_empty() || pack_matches_query(p, &query, self.config.ui_lang))
            .map(|(idx, p)| {
                let codes: Vec<&str> = p.languages.iter().map(|l| l.code).collect();
                PackItem {
                    index: idx as i32,
                    name: p.name.into(),
                    codes: codes.join(", ").into(),
                    size_text: format!("{:.1} MB", p.approx_mb).into(),
                    installed: self.installed_pack_ids.contains(p.id),
                }
            })
            .collect();
        self.main_ui
            .set_packs_model(ModelRc::from(Rc::new(VecModel::from(items))));
    }

    fn sync_overlay(&mut self) {
        let ov = &self.overlay_ui;
        let phase_i = match self.overlay.phase {
            OverlayPhase::Hidden => 0,
            OverlayPhase::Listening => 1,
            OverlayPhase::Processing => 2,
            OverlayPhase::SuccessFlash => 3,
            OverlayPhase::ErrorFlash => 4,
        };
        let mode_i = if self.overlay.mode == OverlayMode::Droplet {
            0
        } else {
            1
        };
        let time = self.start_instant.elapsed().as_secs_f32();
        ov.set_phase(phase_i);
        ov.set_mode(mode_i);
        ov.set_rms(self.overlay.rms);
        ov.set_pulse_r((self.overlay.rms * 5.0 + (time * 5.0).sin().abs() * 1.2).min(7.5));
        ov.set_eq_0(
            ((time * 9.0 - 1.2).sin().abs() * 0.35 + 0.65)
                * (0.35 + self.overlay.rms * 1.15)
                * 0.65,
        );
        ov.set_eq_1(
            ((time * 9.0).sin().abs() * 0.35 + 0.65) * (0.35 + self.overlay.rms * 1.15),
        );
        ov.set_eq_2(
            ((time * 9.0 + 1.2).sin().abs() * 0.35 + 0.65)
                * (0.35 + self.overlay.rms * 1.15)
                * 0.65,
        );
        ov.set_dot_angle(time * 4.5);

        let wave_val = |idx: usize, val: f32| match self.overlay.phase {
            OverlayPhase::Listening => (val * 1.15).clamp(0.12, 1.0),
            OverlayPhase::Processing => {
                0.24 + 0.35 * ((time * 6.0 + idx as f32 * 0.7).sin() * 0.5 + 0.5)
            }
            _ => 0.14,
        };
        let h = &self.overlay.rms_history;
        ov.set_wave_0(wave_val(0, h[0]));
        ov.set_wave_1(wave_val(1, h[1]));
        ov.set_wave_2(wave_val(2, h[2]));
        ov.set_wave_3(wave_val(3, h[3]));
        ov.set_wave_4(wave_val(4, h[4]));
        ov.set_wave_5(wave_val(5, h[5]));
        ov.set_wave_6(wave_val(6, h[6]));
        ov.set_wave_7(wave_val(7, h[7]));

        let badge = if self.overlay.lang_badge.is_empty() {
            "AUTO"
        } else {
            self.overlay.lang_badge.as_str()
        };
        ov.set_lang_badge(badge.into());

        let has_preview = !self.overlay.preview_text.trim().is_empty();
        let raw = if has_preview {
            self.overlay.preview_text.replace('\n', " ")
        } else {
            self.overlay.status_text.clone()
        };
        ov.set_is_preview(has_preview);
        ov.set_display_text(truncate_tail_chars(&raw, 38).into());

        let should_show = self.overlay.is_visible();
        if should_show && !self.overlay_shown {
            let (lw, lh) = if mode_i == 0 {
                (64.0, 64.0)
            } else {
                (432.0, 48.0)
            };
            crate::platform::position_overlay_bottom_center(lw, lh);
            let _ = ov.show();
            self.overlay_shown = true;
        } else if !should_show && self.overlay_shown {
            let _ = ov.hide();
            self.overlay_shown = false;
        }
    }

    fn ensure_anim_timer(&self, rc: &Rc<RefCell<AppController>>) {
        let need = self.state == AppState::Listening || self.overlay.is_visible();
        if need {
            if !self.anim_timer.running() {
                let weak = Rc::downgrade(rc);
                self.anim_timer
                    .start(TimerMode::Repeated, Duration::from_millis(33), move || {
                        if let Some(rc) = weak.upgrade() {
                            let mut app = rc.borrow_mut();
                            if app.state == AppState::Listening {
                                app.forward_audio_chunks();
                                let raw = f32::from_bits(app.rms_bits.load(Ordering::Relaxed));
                                app.overlay.push_rms(rms_to_visual(raw));
                            }
                            app.overlay.tick_flash();
                            app.sync_overlay();
                            if app.state != AppState::Listening && !app.overlay.is_visible() {
                                app.anim_timer.stop();
                            }
                        }
                    });
            }
        } else if self.anim_timer.running() {
            self.anim_timer.stop();
        }
    }

    fn refresh_installed_inventory(&mut self) {
        let mdir = models_dir();
        self.setup_ready = default_setup_ready(&mdir);
        self.installed_pack_ids = installed_packs(&mdir)
            .into_iter()
            .map(|p| p.id.to_string())
            .collect();
        self.installed_langs = installed_languages(&mdir)
            .into_iter()
            .map(|(c, n)| (c.to_string(), n.to_string()))
            .collect();
        if let DictationLang::Fixed(ref code) = self.config.dictation_lang {
            if !self
                .installed_langs
                .iter()
                .any(|(c, _)| c.eq_ignore_ascii_case(code))
            {
                self.config.dictation_lang = DictationLang::Auto;
                self.save_config();
            }
        }
    }

    fn reload_models(&mut self) {
        self.refresh_installed_inventory();
        let mdir = models_dir();
        if required_models_ready(&mdir) {
            self.state = AppState::LoadingModels;
            self.error_text = None;
            self.engine.send(EngineCommand::LoadModels {
                models_dir: mdir,
                auto_paragraphs: self.config.auto_paragraphs,
            });
        } else {
            self.state = AppState::NoModels;
        }
        self.sync_ui();
    }

    fn set_tray_active(&mut self, active: bool) {
        if let Some(ref mut t) = self.tray {
            t.set_active(active);
        }
    }

    fn start_dictation(&mut self, rc: &Rc<RefCell<AppController>>) {
        if matches!(self.state, AppState::Listening | AppState::Processing) {
            return;
        }
        if matches!(self.state, AppState::NoModels | AppState::LoadingModels) {
            let msg = self.strings().err_models_missing.to_string();
            self.overlay.mode = self.config.overlay_mode;
            self.overlay
                .start_flash(OverlayPhase::ErrorFlash, Duration::from_millis(1200), msg);
            self.sync_overlay();
            self.ensure_anim_timer(rc);
            return;
        }

        let (tx, rx) = mpsc::channel();
        self.rms_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        match AudioCapture::start(
            self.config.input_device.clone(),
            tx,
            Arc::clone(&self.rms_bits),
        ) {
            Ok(capture) => {
                self.audio_capture = Some(capture);
                self.audio_rx = Some(rx);
                self.state = AppState::Listening;
                self.error_text = None;
                self.engine.send(EngineCommand::StartSession {
                    dictation_lang: self.config.dictation_lang.clone(),
                    ui_fallback: self.config.ui_lang.code().to_string(),
                });
                self.overlay.phase = OverlayPhase::Listening;
                self.overlay.mode = self.config.overlay_mode;
                self.overlay.flash_until = None;
                self.overlay.preview_text.clear();
                self.overlay.status_text = self.strings().status_listening.to_string();
                self.overlay.lang_badge = self.config.dictation_lang.badge();
                self.overlay.rms = 0.0;
                self.overlay.rms_history = [0.0; 8];
                self.set_tray_active(true);
                self.sync_ui();
                self.sync_overlay();
                self.ensure_anim_timer(rc);
            }
            Err(err) => {
                self.state = AppState::Error;
                self.error_text = Some(err.clone());
                self.overlay.mode = self.config.overlay_mode;
                self.overlay
                    .start_flash(OverlayPhase::ErrorFlash, Duration::from_millis(1300), err);
                self.sync_ui();
                self.sync_overlay();
                self.ensure_anim_timer(rc);
            }
        }
    }

    fn stop_dictation(&mut self, rc: &Rc<RefCell<AppController>>) {
        if self.state != AppState::Listening {
            return;
        }
        self.forward_audio_chunks();
        if let Some(capture) = self.audio_capture.take() {
            capture.stop();
        }
        self.forward_audio_chunks();
        self.audio_rx = None;

        self.state = AppState::Processing;
        self.engine.send(EngineCommand::FinishSession);
        self.overlay.phase = OverlayPhase::Processing;
        self.overlay.flash_until = None;
        self.overlay.status_text = self.strings().status_processing.to_string();
        self.sync_ui();
        self.sync_overlay();
        self.ensure_anim_timer(rc);
    }

    fn toggle_dictation(&mut self, rc: &Rc<RefCell<AppController>>) {
        match self.state {
            AppState::Listening => self.stop_dictation(rc),
            AppState::Processing => {}
            _ => self.start_dictation(rc),
        }
    }

    fn forward_audio_chunks(&mut self) {
        if let Some(ref rx) = self.audio_rx {
            while let Ok(chunk) = rx.try_recv() {
                self.engine.send(EngineCommand::AudioChunk(chunk));
            }
        }
    }

    fn show_main(&self) {
        let _ = self.main_ui.show();
    }

    fn hide_main(&self) {
        let _ = self.main_ui.hide();
    }

    fn quit(&mut self) {
        if let Some(capture) = self.audio_capture.take() {
            capture.stop();
        }
        self.audio_rx = None;
        if let Some(ref dl) = self.download {
            dl.cancel();
        }
        if matches!(self.state, AppState::Listening | AppState::Processing) {
            self.engine.send(EngineCommand::CancelSession);
        }
        self.quitting = true;
        // Remove tray icon immediately so it never lingers as a ghost icon on exit.
        self.tray = None;
        let _ = self.overlay_ui.hide();
        let _ = self.main_ui.hide();
        let _ = slint::quit_event_loop();
    }

    fn poll_all(&mut self, rc: &Rc<RefCell<AppController>>) {
        let mut dirty = false;

        // Hotkeys
        let hk_events: Vec<_> = self.hotkeys.rx.try_iter().collect();
        for ev in hk_events {
            match ev {
                HotkeyEvent::Toggle => self.toggle_dictation(rc),
                HotkeyEvent::HoldStart => self.start_dictation(rc),
                HotkeyEvent::HoldStop => self.stop_dictation(rc),
                HotkeyEvent::Recorded(binding) => {
                    self.config.hotkey = binding;
                    self.recording_hotkey = false;
                    self.save_config();
                    dirty = true;
                }
                HotkeyEvent::RecordingCancelled => {
                    self.recording_hotkey = false;
                    dirty = true;
                }
                HotkeyEvent::BackendWarning(w) => {
                    self.hotkey_warning = Some(w);
                    dirty = true;
                }
            }
        }

        // Downloads
        let mut clear_dl = false;
        let mut should_reload = false;
        let mut notice = None;
        if let Some(ref handle) = self.download {
            while let Ok(ev) = handle.rx.try_recv() {
                match ev {
                    DownloadEvent::Progress {
                        file_name,
                        mirror_host,
                        file_index,
                        total_files,
                        bytes_done,
                        bytes_total,
                        overall_progress,
                        unpacking,
                    } => {
                        self.download_ui = Some(DownloadProgressUi {
                            file_name,
                            mirror_host,
                            file_index,
                            total_files,
                            bytes_done,
                            bytes_total,
                            overall_progress,
                            unpacking,
                        });
                        dirty = true;
                    }
                    DownloadEvent::PackInstalled(pack_id) => {
                        self.installed_pack_ids.insert(pack_id);
                        dirty = true;
                    }
                    DownloadEvent::Finished => {
                        notice = Some((self.strings().models_done.to_string(), false));
                        should_reload = true;
                        clear_dl = true;
                    }
                    DownloadEvent::Cancelled { installed_any_pack } => {
                        should_reload = installed_any_pack;
                        clear_dl = true;
                    }
                    DownloadEvent::Failed {
                        error,
                        installed_any_pack,
                    } => {
                        notice = Some((error, true));
                        should_reload = installed_any_pack;
                        clear_dl = true;
                    }
                }
            }
        }
        if clear_dl {
            self.download = None;
            self.download_ui = None;
            dirty = true;
        }
        if let Some(n) = notice {
            self.models_notice = Some(n);
            dirty = true;
        }
        if should_reload {
            self.reload_models();
        }

        // Engine events
        let eng_events: Vec<_> = self.engine.rx.try_iter().collect();
        for ev in eng_events {
            match ev {
                EngineEvent::ModelsLoading => {
                    self.state = AppState::LoadingModels;
                    dirty = true;
                }
                EngineEvent::ModelsLoaded { langs } => {
                    self.installed_langs = langs;
                    self.refresh_installed_inventory();
                    self.state = AppState::Ready;
                    self.error_text = None;
                    dirty = true;
                }
                EngineEvent::ModelsError(e) => {
                    self.state = AppState::Error;
                    self.error_text = Some(e);
                    dirty = true;
                }
                EngineEvent::SessionStarted { lang_badge } => {
                    self.overlay.lang_badge = lang_badge;
                    self.sync_overlay();
                }
                EngineEvent::LanguageChanged(code) => {
                    self.overlay.lang_badge = code.to_ascii_uppercase();
                    self.sync_overlay();
                }
                EngineEvent::PartialText(text) => {
                    self.overlay.preview_text = text;
                    self.sync_overlay();
                }
                EngineEvent::FinalText(text) => {
                    self.set_tray_active(false);
                    let s = self.strings();
                    if text.trim().is_empty() {
                        self.state = AppState::Ready;
                        self.overlay.phase = OverlayPhase::Hidden;
                        self.overlay.preview_text.clear();
                        self.overlay.flash_until = None;
                    } else {
                        match paste_or_copy(&text, self.config.auto_paste) {
                            Ok(()) => {
                                self.state = AppState::Ready;
                                self.error_text = None;
                                self.overlay.mode = self.config.overlay_mode;
                                self.overlay.start_flash(
                                    OverlayPhase::SuccessFlash,
                                    Duration::from_millis(750),
                                    s.status_pasted.to_string(),
                                );
                            }
                            Err(err) => {
                                self.state = AppState::Error;
                                self.error_text = Some(err.clone());
                                self.overlay.mode = self.config.overlay_mode;
                                self.overlay.start_flash(
                                    OverlayPhase::ErrorFlash,
                                    Duration::from_millis(1200),
                                    err,
                                );
                            }
                        }
                    }
                    dirty = true;
                    self.sync_overlay();
                    self.ensure_anim_timer(rc);
                }
                EngineEvent::SessionError(err) => {
                    if let Some(capture) = self.audio_capture.take() {
                        capture.stop();
                    }
                    self.audio_rx = None;
                    self.set_tray_active(false);
                    self.state = AppState::Error;
                    self.error_text = Some(err.clone());
                    self.overlay.mode = self.config.overlay_mode;
                    self.overlay.start_flash(
                        OverlayPhase::ErrorFlash,
                        Duration::from_millis(1200),
                        err,
                    );
                    dirty = true;
                    self.sync_overlay();
                    self.ensure_anim_timer(rc);
                }
            }
        }

        if dirty {
            self.sync_ui();
        }
    }

    fn import_models_dialog(&mut self) {
        let paths = crate::platform::dialog::pick_model_files();
        if paths.is_empty() {
            return;
        }
        let s = self.strings();
        match import_manual_files(&paths, &models_dir()) {
            Ok(0) => self.models_notice = Some((s.models_import_none.to_string(), true)),
            Ok(n) => {
                self.models_notice = Some((format!("{} {n}", s.models_import_ok), false));
                self.reload_models();
            }
            Err(e) => self.models_notice = Some((e, true)),
        }
        self.sync_ui();
    }
}

pub fn run() -> Result<(), slint::PlatformError> {
    crate::platform::install_ui_platform()?;

    let autostart_launch = std::env::args().any(|a| a == "--autostart");
    let setup_ready = default_setup_ready(&models_dir());
    let start_hidden = autostart_launch && setup_ready;

    let main_ui = MainWindow::new()?;
    let overlay_ui = OverlayWindow::new()?;

    let mut config = AppConfig::load();
    config.auto_start = is_autostart_enabled();
    if config.auto_start {
        let _ = set_autostart(true);
    }
    let strings = Strings::for_lang(config.ui_lang);
    let mdir = models_dir();
    let req_ready = required_models_ready(&mdir);
    let installed_pack_ids: HashSet<String> = installed_packs(&mdir)
        .into_iter()
        .map(|p| p.id.to_string())
        .collect();
    let installed_langs: Vec<(String, String)> = installed_languages(&mdir)
        .into_iter()
        .map(|(c, n)| (c.to_string(), n.to_string()))
        .collect();

    // Install global wake BEFORE spawning engine/hotkeys so initial ModelsLoaded never gets missed.
    thread_local! {
        static POLL_FN: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    }
    wake::install_global_wake(|| {
        let _ = slint::invoke_from_event_loop(|| {
            let f = POLL_FN.with(|slot| slot.borrow().clone());
            if let Some(cb) = f {
                cb();
            }
        });
    });

    let wake = WakeHandle::new();
    let engine = EngineHandle::spawn(wake.clone());
    if req_ready {
        engine.send(EngineCommand::LoadModels {
            models_dir: mdir,
            auto_paragraphs: config.auto_paragraphs,
        });
    }
    let hotkeys = HotkeyManager::start(config.hotkey.clone(), config.hotkey_mode, wake.clone());

    let controller = Rc::new(RefCell::new(AppController {
        main_ui: main_ui.clone_strong(),
        overlay_ui: overlay_ui.clone_strong(),
        wake,
        anim_timer: Timer::default(),
        start_instant: Instant::now(),
        overlay: OverlayData {
            mode: config.overlay_mode,
            lang_badge: config.dictation_lang.badge(),
            ..Default::default()
        },
        config,
        state: if req_ready {
            AppState::LoadingModels
        } else {
            AppState::NoModels
        },
        error_text: None,
        engine,
        hotkeys,
        tray: None,
        audio_capture: None,
        audio_rx: None,
        rms_bits: Arc::new(AtomicU32::new(0.0f32.to_bits())),
        download: None,
        download_ui: None,
        models_notice: None,
        hotkey_warning: None,
        recording_hotkey: false,
        installed_pack_ids,
        installed_langs,
        input_devices: list_input_devices(),
        setup_ready,
        show_packs_view: false,
        pack_search: String::new(),
        overlay_shown: false,
        quitting: false,
    }));

    // Bind POLL_FN to the live controller and drain any events that arrived during init.
    {
        let weak = Rc::downgrade(&controller);
        POLL_FN.with(|slot| {
            *slot.borrow_mut() = Some(Rc::new(move || {
                wake::clear_pending();
                if let Some(rc) = weak.upgrade() {
                    let rc_clone = Rc::clone(&rc);
                    rc.borrow_mut().poll_all(&rc_clone);
                }
            }));
        });
    }
    {
        wake::clear_pending();
        let rc_clone = Rc::clone(&controller);
        controller.borrow_mut().poll_all(&rc_clone);
    }

    // Attach platform tray after controller exists (zero borrows held across OS menu loop).
    {
        let weak = Rc::downgrade(&controller);
        let tray = crate::platform::tray::create(strings, move |action| {
            let Some(rc) = weak.upgrade() else {
                return;
            };
            let rc_clone = Rc::clone(&rc);
            match action {
                crate::platform::tray::TrayAction::Open => rc.borrow().show_main(),
                crate::platform::tray::TrayAction::ToggleDictate => {
                    rc.borrow_mut().toggle_dictation(&rc_clone);
                }
                crate::platform::tray::TrayAction::Quit => rc.borrow_mut().quit(),
            }
        });
        controller.borrow_mut().tray = Some(tray);
    }

    // Wire UI callbacks
    {
        let weak = Rc::downgrade(&controller);
        main_ui.window().on_close_requested(move || {
            if let Some(rc) = weak.upgrade() {
                if rc.borrow().quitting {
                    return slint::CloseRequestResponse::HideWindow;
                }
                rc.borrow().hide_main();
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    {
        main_ui.on_drag_window(|| {
            crate::platform::start_window_drag();
        });
    }
    {
        main_ui.on_minimize_window(|| {
            crate::platform::minimize_main_window();
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_close_window(move || {
            if let Some(rc) = weak.upgrade() {
                rc.borrow().hide_main();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_ui_lang_changed(move |idx| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.config.ui_lang = if idx == 0 { UiLang::Ru } else { UiLang::En };
                app.save_config();
                let s = app.strings();
                if let Some(ref mut t) = app.tray {
                    t.update_locale(s);
                }
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_hotkey_record_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.recording_hotkey = true;
                app.hotkeys.set_recording(true);
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_hotkey_cancel_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.recording_hotkey = false;
                app.hotkeys.set_recording(false);
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_hotkey_mode_changed(move |idx| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                let mode = if idx == 0 {
                    HotkeyMode::Toggle
                } else {
                    HotkeyMode::Hold
                };
                app.config.hotkey_mode = mode;
                app.hotkeys.set_mode(mode);
                app.save_config();
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_lang_selected(move |idx| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                if idx == 0 {
                    app.config.dictation_lang = DictationLang::Auto;
                } else if let Some((code, _)) = app.installed_langs.get((idx - 1) as usize) {
                    app.config.dictation_lang = DictationLang::Fixed(code.clone());
                }
                app.save_config();
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_mic_selected(move |idx| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                if idx == 0 {
                    app.config.input_device = None;
                } else if let Some(dev) = app.input_devices.get((idx - 1) as usize) {
                    app.config.input_device = Some(dev.clone());
                }
                app.save_config();
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_mic_refresh_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.input_devices = list_input_devices();
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_overlay_mode_changed(move |idx| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                let mode = if idx == 0 {
                    OverlayMode::Droplet
                } else {
                    OverlayMode::Bar
                };
                app.config.overlay_mode = mode;
                app.overlay.mode = mode;
                app.save_config();
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_auto_paste_toggled(move |v| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.config.auto_paste = v;
                app.save_config();
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_auto_paragraphs_toggled(move |v| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.config.auto_paragraphs = v;
                app.engine.send(EngineCommand::SetAutoParagraphs {
                    enabled: v,
                    models_dir: models_dir(),
                });
                app.save_config();
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_auto_start_toggled(move |v| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                match set_autostart(v) {
                    Ok(()) => {
                        app.config.auto_start = v;
                        app.save_config();
                    }
                    Err(e) => {
                        app.state = AppState::Error;
                        app.error_text = Some(e);
                    }
                }
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_open_packs_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.show_packs_view = true;
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_packs_back_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.show_packs_view = false;
                app.sync_ui();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_pack_search_changed(move |text| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                app.pack_search = text.to_string();
                app.sync_packs_model();
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_download_default_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                if app.download.is_none() {
                    app.models_notice = None;
                    if let Some(h) = start_download_default(models_dir(), app.wake.clone()) {
                        app.download = Some(h);
                    } else {
                        app.reload_models();
                    }
                    app.sync_ui();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_download_all_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                if app.download.is_none() {
                    app.models_notice = None;
                    if let Some(h) = start_download_all(models_dir(), app.wake.clone()) {
                        app.download = Some(h);
                    } else {
                        app.reload_models();
                    }
                    app.sync_ui();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_download_pack_clicked(move |idx| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                if app.download.is_none() {
                    if let Some(pack) = PACK_CATALOG.get(idx as usize) {
                        app.models_notice = None;
                        if let Some(h) =
                            start_download_pack(models_dir(), pack, app.wake.clone())
                        {
                            app.download = Some(h);
                        } else {
                            app.reload_models();
                        }
                        app.sync_ui();
                    }
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_delete_pack_clicked(move |idx| {
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                if app.download.is_none() {
                    if let Some(pack) = PACK_CATALOG.get(idx as usize) {
                        match delete_pack(&models_dir(), pack.id) {
                            Ok(()) => {
                                app.models_notice = None;
                                app.reload_models();
                            }
                            Err(e) => {
                                app.models_notice = Some((e, true));
                                app.sync_ui();
                            }
                        }
                    }
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_cancel_download_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                if let Some(ref h) = rc.borrow().download {
                    h.cancel();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(&controller);
        main_ui.on_import_models_clicked(move || {
            if let Some(rc) = weak.upgrade() {
                rc.borrow_mut().import_models_dialog();
            }
        });
    }

    controller.borrow().sync_ui();
    if !start_hidden {
        controller.borrow().show_main();
    }

    slint::run_event_loop_until_quit()
}

fn truncate_tail_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let skip = count.saturating_sub(max_chars - 1);
    let mut out = String::with_capacity(max_chars + 4);
    out.push('…');
    out.extend(s.chars().skip(skip));
    out
}

fn pack_matches_query(pack: &PackSpec, query_lower: &str, ui_lang: UiLang) -> bool {
    if pack.id.to_ascii_lowercase().contains(query_lower)
        || pack.name.to_ascii_lowercase().contains(query_lower)
    {
        return true;
    }
    pack.languages.iter().any(|l| {
        l.code.to_ascii_lowercase().contains(query_lower)
            || l.name.to_ascii_lowercase().contains(query_lower)
            || lang_display_name(l.code, l.name, ui_lang)
                .to_lowercase()
                .contains(query_lower)
    })
}
