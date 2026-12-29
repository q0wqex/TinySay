use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use tinyasr::{lid, Event, Files, Models, Options, Session, Word};

use crate::config::DictationLang;
use crate::models::{core_by_kind, core_path, find_pack, installed_packs, pack_path, CoreKind};
use crate::wake::WakeHandle;

pub const LID_TARGET_SPEECH_SAMPLES: usize = 19_200; // ~1.2 s of VAD speech
pub const LID_MIN_SPEECH_SAMPLES: usize = 4_000; // 0.25 s hard guard
pub const LID_MAX_WAIT_SAMPLES: usize = 96_000; // 6.0 s total wait timeout
pub const LID_CONFIDENCE_THRESHOLD: f32 = 0.72;
const MAX_CACHED_PACKS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiPackLidDecision {
    pub pack_id: String,
    pub allowed: Vec<String>,
    pub start_lang: String,
    pub used_fallback: bool,
}

fn find_candidate<'a>(candidates: &'a [(&'a str, &'a str)], code: &str) -> Option<(&'a str, &'a str)> {
    candidates
        .iter()
        .copied()
        .find(|(_, c)| c.eq_ignore_ascii_case(code))
}

fn pick_fallback_candidate(candidates: &[(&str, &str)], ui_fallback: &str) -> (String, String) {
    if let Some((pack, code)) = find_candidate(candidates, ui_fallback) {
        return (pack.to_string(), code.to_string());
    }
    if let Some((pack, code)) = candidates.first().copied() {
        return (pack.to_string(), code.to_string());
    }
    (crate::models::DEFAULT_PACK_ID.to_string(), ui_fallback.to_string())
}

pub fn decide_multipack_lid(
    top_restricted: &[(&str, f32)],
    candidates: &[(&str, &str)],
    speech_samples: usize,
    ui_fallback: &str,
) -> MultiPackLidDecision {
    let (fb_pack, fb_code) = pick_fallback_candidate(candidates, ui_fallback);
    if speech_samples < LID_MIN_SPEECH_SAMPLES {
        return MultiPackLidDecision {
            pack_id: fb_pack,
            allowed: vec![fb_code.clone()],
            start_lang: fb_code,
            used_fallback: true,
        };
    }

    let filtered: Vec<(&str, &str, f32)> = top_restricted
        .iter()
        .copied()
        .filter(|(code, p)| *p > 0.0 && !code.eq_ignore_ascii_case("other"))
        .filter_map(|(code, p)| {
            let (pack, canon_code) = find_candidate(candidates, code)?;
            Some((pack, canon_code, p))
        })
        .collect();

    let Some(&(top1_pack, top1_code, top1_prob)) = filtered.first() else {
        return MultiPackLidDecision {
            pack_id: fb_pack,
            allowed: vec![fb_code.clone()],
            start_lang: fb_code,
            used_fallback: true,
        };
    };

    if top1_prob >= LID_CONFIDENCE_THRESHOLD {
        return MultiPackLidDecision {
            pack_id: top1_pack.to_string(),
            allowed: vec![top1_code.to_string()],
            start_lang: top1_code.to_string(),
            used_fallback: false,
        };
    }

    let mut allowed = vec![top1_code.to_string()];
    if let Some(&(_, top2_code, _)) = filtered.get(1) {
        let same_pack = candidates
            .iter()
            .any(|(p, c)| *p == top1_pack && c.eq_ignore_ascii_case(top2_code));
        if same_pack && !top2_code.eq_ignore_ascii_case(top1_code) {
            allowed.push(top2_code.to_string());
        }
    }

    MultiPackLidDecision {
        pack_id: top1_pack.to_string(),
        allowed,
        start_lang: top1_code.to_string(),
        used_fallback: false,
    }
}

pub fn join_words(words: &[Word]) -> String {
    let mut out = String::new();
    for w in words {
        if w.text == "\n" || w.text == "\n\n" {
            while out.ends_with(' ') {
                out.pop();
            }
            if !out.is_empty() {
                out.push_str(&w.text);
            }
            continue;
        }
        if !w.join && !out.is_empty() && !out.ends_with('\n') && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out.trim().to_string()
}

pub enum EngineCommand {
    LoadModels {
        models_dir: PathBuf,
        auto_paragraphs: bool,
    },
    SetAutoParagraphs {
        enabled: bool,
        models_dir: PathBuf,
    },
    StartSession {
        dictation_lang: DictationLang,
        ui_fallback: String,
    },
    AudioChunk(Vec<f32>),
    FinishSession,
    CancelSession,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    ModelsLoading,
    ModelsLoaded {
        langs: Vec<(String, String)>,
    },
    ModelsError(String),
    SessionStarted {
        lang_badge: String,
    },
    LanguageChanged(String),
    PartialText(String),
    FinalText(String),
    SessionError(String),
}

pub struct EngineHandle {
    tx: Sender<EngineCommand>,
    pub rx: Receiver<EngineEvent>,
    join: Option<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn spawn(wake: WakeHandle) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("tinysay-engine".into())
            .spawn(move || engine_loop(cmd_rx, evt_tx, wake))
            .ok();
        Self {
            tx: cmd_tx,
            rx: evt_rx,
            join,
        }
    }

    pub fn send(&self, cmd: EngineCommand) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(EngineCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

struct LoadedRuntime {
    models_dir: PathBuf,
    auto_paragraphs: bool,
    threads: usize,
    has_lid: bool,
    installed_pack_ids: Vec<String>,
    loaded_packs: HashMap<String, Models>,
    lru_order: Vec<String>,
}

impl LoadedRuntime {
    fn load(models_dir: PathBuf, auto_paragraphs: bool) -> Result<Self, String> {
        let vad_path = core_path(&models_dir, core_by_kind(CoreKind::Vad));
        let lid_path = core_path(&models_dir, core_by_kind(CoreKind::Lid));
        if !vad_path.exists() {
            return Err(format!("missing {}", vad_path.display()));
        }
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4))
            .unwrap_or(2);

        let installed_pack_ids: Vec<String> = installed_packs(&models_dir)
            .into_iter()
            .map(|p| p.id.to_string())
            .collect();
        if installed_pack_ids.is_empty() {
            return Err("no language packs installed".to_string());
        }

        // Keep `tinylid.bin` unloaded at idle (~33.7 MB RAM dequantized to f32).
        // It is loaded transiently on Auto dictation (~150 ms while buffering 1.2 s of speech)
        // and dropped immediately after the language is selected.
        let has_lid = lid_path.exists();

        let mut rt = Self {
            models_dir,
            auto_paragraphs,
            threads,
            has_lid,
            installed_pack_ids,
            loaded_packs: HashMap::new(),
            lru_order: Vec::new(),
        };

        // Preload default / first installed pack so first dictation is instant.
        let preload_id = rt.installed_pack_ids[0].clone();
        let _ = rt.get_or_load_pack(&preload_id)?;
        Ok(rt)
    }

    fn load_transient_lid(&self) -> Option<lid::Model> {
        if !self.has_lid {
            return None;
        }
        let lid_path = core_path(&self.models_dir, core_by_kind(CoreKind::Lid));
        let vad_path = core_path(&self.models_dir, core_by_kind(CoreKind::Vad));
        let lid_bytes = fs::read(&lid_path).ok()?;
        let mut m = lid::Model::from_bytes(&lid_bytes).ok()?;
        drop(lid_bytes);
        if let Ok(vad_bytes) = fs::read(&vad_path) {
            let _ = m.set_vad(&vad_bytes);
        }
        m.set_threads(self.threads);
        Some(m)
    }

    fn candidates(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = Vec::new();
        for id in &self.installed_pack_ids {
            if let Some(pack) = find_pack(id) {
                for lang in pack.languages {
                    out.push((pack.id, lang.code));
                }
            }
        }
        out
    }

    fn unique_langs(&self) -> Vec<(String, String)> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for id in &self.installed_pack_ids {
            if let Some(pack) = find_pack(id) {
                for lang in pack.languages {
                    if seen.insert(lang.code) {
                        out.push((lang.code.to_string(), lang.name.to_string()));
                    }
                }
            }
        }
        out
    }

    fn get_or_load_pack(&mut self, pack_id: &str) -> Result<&Models, String> {
        if !self.loaded_packs.contains_key(pack_id) {
            let Some(pack) = find_pack(pack_id) else {
                return Err(format!("unknown pack: {pack_id}"));
            };
            let vad_path = core_path(&self.models_dir, core_by_kind(CoreKind::Vad));
            let vad_bytes =
                fs::read(&vad_path).map_err(|e| format!("read {}: {e}", vad_path.display()))?;
            let path = pack_path(&self.models_dir, pack);
            let asr_bytes = fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            let mut models = Models::load(Files {
                asr: &asr_bytes,
                vad: &vad_bytes,
            })
            .map_err(|e| format!("tinyasr load {}: {e}", pack.id))?;
            drop(asr_bytes);
            drop(vad_bytes);
            models.set_threads(self.threads);
            if self.auto_paragraphs {
                let par_path = core_path(&self.models_dir, core_by_kind(CoreKind::Par));
                if let Ok(pbytes) = fs::read(&par_path) {
                    let _ = models.set_para(Some(&pbytes));
                }
            }
            if self.loaded_packs.len() >= MAX_CACHED_PACKS {
                if let Some(evict) = self.lru_order.first().cloned() {
                    self.lru_order.remove(0);
                    self.loaded_packs.remove(&evict);
                }
            }
            self.loaded_packs.insert(pack_id.to_string(), models);
        }

        self.lru_order.retain(|id| id != pack_id);
        self.lru_order.push(pack_id.to_string());
        Ok(self.loaded_packs.get(pack_id).expect("pack cached"))
    }
}

fn engine_loop(cmd_rx: Receiver<EngineCommand>, evt_tx: Sender<EngineEvent>, wake: WakeHandle) {
    let mut runtime: Option<LoadedRuntime> = None;
    let emit = |ev: EngineEvent| {
        let _ = evt_tx.send(ev);
        wake.wake();
    };

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            EngineCommand::Shutdown => break,
            EngineCommand::LoadModels {
                models_dir,
                auto_paragraphs,
            } => {
                emit(EngineEvent::ModelsLoading);
                match LoadedRuntime::load(models_dir, auto_paragraphs) {
                    Ok(rt) => {
                        let ev = EngineEvent::ModelsLoaded {
                            langs: rt.unique_langs(),
                        };
                        runtime = Some(rt);
                        emit(ev);
                    }
                    Err(err) => {
                        runtime = None;
                        emit(EngineEvent::ModelsError(err));
                    }
                }
            }
            EngineCommand::SetAutoParagraphs {
                enabled,
                models_dir,
            } => {
                if let Some(rt) = runtime.as_mut() {
                    rt.auto_paragraphs = enabled;
                    if enabled {
                        let par_path = core_path(&models_dir, core_by_kind(CoreKind::Par));
                        if let Ok(bytes) = fs::read(par_path) {
                            for models in rt.loaded_packs.values_mut() {
                                let _ = models.set_para(Some(&bytes));
                            }
                        }
                    } else {
                        for models in rt.loaded_packs.values_mut() {
                            let _ = models.set_para(None);
                        }
                    }
                }
            }
            EngineCommand::StartSession {
                dictation_lang,
                ui_fallback,
            } => {
                let Some(rt) = runtime.as_mut() else {
                    emit(EngineEvent::SessionError("models are not loaded".into()));
                    continue;
                };
                if let Some(pending) =
                    run_session(rt, dictation_lang, &ui_fallback, &cmd_rx, &emit)
                {
                    match pending {
                        EngineCommand::Shutdown => break,
                        EngineCommand::LoadModels {
                            models_dir,
                            auto_paragraphs,
                        } => {
                            emit(EngineEvent::ModelsLoading);
                            match LoadedRuntime::load(models_dir, auto_paragraphs) {
                                Ok(new_rt) => {
                                    let ev = EngineEvent::ModelsLoaded {
                                        langs: new_rt.unique_langs(),
                                    };
                                    runtime = Some(new_rt);
                                    emit(ev);
                                }
                                Err(err) => {
                                    runtime = None;
                                    emit(EngineEvent::ModelsError(err));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            EngineCommand::AudioChunk(_)
            | EngineCommand::FinishSession
            | EngineCommand::CancelSession => {}
        }
    }
}

struct TranscriptAccumulator {
    committed: Vec<Word>,
    open: Vec<Word>,
    tail: Vec<Word>,
}

impl TranscriptAccumulator {
    fn new() -> Self {
        Self {
            committed: Vec::new(),
            open: Vec::new(),
            tail: Vec::new(),
        }
    }

    fn apply(&mut self, events: Vec<Event>, emit: &impl Fn(EngineEvent)) {
        let mut preview_dirty = false;
        for ev in events {
            match ev {
                Event::Commit(words) => {
                    self.committed.extend(words);
                    self.open.clear();
                    self.tail.clear();
                    preview_dirty = true;
                }
                Event::Replace(words) => {
                    self.committed = words;
                    self.open.clear();
                    self.tail.clear();
                    preview_dirty = true;
                }
                Event::Partial { open, tail } => {
                    self.open = open;
                    self.tail = tail;
                    preview_dirty = true;
                }
                Event::Language(code) => {
                    emit(EngineEvent::LanguageChanged(code));
                }
                Event::Eou { .. } => {}
            }
        }
        if preview_dirty {
            emit(EngineEvent::PartialText(self.current_text()));
        }
    }

    fn current_text(&self) -> String {
        let mut all =
            Vec::with_capacity(self.committed.len() + self.open.len() + self.tail.len());
        all.extend_from_slice(&self.committed);
        all.extend_from_slice(&self.open);
        all.extend_from_slice(&self.tail);
        join_words(&all)
    }
}

/// Maps catalog codes (e.g. "uz", "sr") onto actual `models.langs()` entries (handling script variants).
fn map_codes_to_model_langs(models: &Models, requested: &[String], start_lang: &str) -> (Vec<String>, String) {
    let available = models.langs();
    let mut matched = Vec::new();
    for code in requested {
        if let Some(exact) = available.iter().find(|a| a.eq_ignore_ascii_case(code)) {
            if !matched.iter().any(|m: &String| m.eq_ignore_ascii_case(exact)) {
                matched.push((*exact).to_string());
            }
            continue;
        }
        for a in &available {
            let base = a.split(['_', '-']).next().unwrap_or(a);
            if base.eq_ignore_ascii_case(code)
                && !matched.iter().any(|m: &String| m.eq_ignore_ascii_case(a))
            {
                matched.push((*a).to_string());
            }
        }
    }
    if matched.is_empty() {
        matched = available.into_iter().map(str::to_string).collect();
    }
    let resolved_start = matched
        .iter()
        .find(|m| {
            m.eq_ignore_ascii_case(start_lang)
                || m.split(['_', '-'])
                    .next()
                    .unwrap_or(m)
                    .eq_ignore_ascii_case(start_lang)
        })
        .cloned()
        .unwrap_or_else(|| matched.first().cloned().unwrap_or_default());
    (matched, resolved_start)
}

fn create_session<'m>(
    models: &'m Models,
    requested_allowed: &[String],
    requested_start: &str,
) -> Session<'m> {
    let (allowed, start_lang) = map_codes_to_model_langs(models, requested_allowed, requested_start);
    let refs: Vec<&str> = allowed.iter().map(String::as_str).collect();
    let opts = Options {
        start_lang,
        ..Default::default()
    };
    Session::new(models, &refs, opts)
}

fn resolve_auto_lid(
    lid_model: Option<&lid::Model>,
    candidates: &[(&str, &str)],
    audio_buf: &[f32],
    ui_fallback: &str,
) -> MultiPackLidDecision {
    let Some(lid) = lid_model else {
        return decide_multipack_lid(&[], candidates, 0, ui_fallback);
    };

    let speech = lid.speech(audio_buf).unwrap_or_default();
    if speech.len() < LID_MIN_SPEECH_SAMPLES {
        return decide_multipack_lid(&[], candidates, speech.len(), ui_fallback);
    }

    let mut unique_codes: Vec<&str> = Vec::new();
    for (_, code) in candidates {
        if !unique_codes.iter().any(|c| c.eq_ignore_ascii_case(code)) {
            unique_codes.push(*code);
        }
    }

    let probs = lid.predict_parallel(&speech, lid::Mode::Exact);
    let restricted = lid.restrict(&probs, &unique_codes);
    let top = lid.top(&restricted, 6);
    decide_multipack_lid(&top, candidates, speech.len(), ui_fallback)
}

fn run_active_session_loop(
    models: &Models,
    allowed: &[String],
    start_lang: &str,
    replay_buf: &[f32],
    acc: &mut TranscriptAccumulator,
    cmd_rx: &Receiver<EngineCommand>,
    emit: &impl Fn(EngineEvent),
) -> Option<EngineCommand> {
    let mut session = create_session(models, allowed, start_lang);
    if !replay_buf.is_empty() {
        let events = session.push(replay_buf);
        acc.apply(events, emit);
    }

    loop {
        match cmd_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(EngineCommand::AudioChunk(chunk)) => {
                let events = session.push(&chunk);
                acc.apply(events, emit);
            }
            Ok(EngineCommand::FinishSession) => {
                let events = session.finish();
                acc.apply(events, emit);
                emit(EngineEvent::FinalText(acc.current_text()));
                return None;
            }
            Ok(EngineCommand::CancelSession) => return None,
            Ok(other @ EngineCommand::Shutdown)
            | Ok(other @ EngineCommand::LoadModels { .. }) => return Some(other),
            Ok(EngineCommand::SetAutoParagraphs { .. })
            | Ok(EngineCommand::StartSession { .. }) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Some(EngineCommand::Shutdown),
        }
    }
}

fn run_session(
    rt: &mut LoadedRuntime,
    dictation_lang: DictationLang,
    ui_fallback: &str,
    cmd_rx: &Receiver<EngineCommand>,
    emit: &impl Fn(EngineEvent),
) -> Option<EngineCommand> {
    let candidates = rt.candidates();
    let mut acc = TranscriptAccumulator::new();

    let (decision, replay_buf) = match dictation_lang {
        DictationLang::Fixed(ref code) => {
            let (pack_id, chosen) = pick_fallback_candidate(&candidates, code);
            emit(EngineEvent::SessionStarted {
                lang_badge: chosen.to_ascii_uppercase(),
            });
            (
                MultiPackLidDecision {
                    pack_id,
                    allowed: vec![chosen.clone()],
                    start_lang: chosen,
                    used_fallback: false,
                },
                Vec::new(),
            )
        }
        DictationLang::Auto => {
            emit(EngineEvent::SessionStarted {
                lang_badge: "AUTO".to_string(),
            });
            // Lazy-load LID only for the duration of Auto language detection, then drop it (~33.7 MB freed).
            let transient_lid = rt.load_transient_lid();
            if transient_lid.is_none() {
                let (pack_id, fb) = pick_fallback_candidate(&candidates, ui_fallback);
                emit(EngineEvent::LanguageChanged(fb.clone()));
                (
                    MultiPackLidDecision {
                        pack_id,
                        allowed: vec![fb.clone()],
                        start_lang: fb,
                        used_fallback: true,
                    },
                    Vec::new(),
                )
            } else {
                // Buffer audio until VAD finds ~1.2 s speech or 6 s timeout expires.
                let mut pending_lid_buf = Vec::new();
                let mut samples_since_check = 0usize;
                let mut finished_early = false;

                loop {
                    match cmd_rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(EngineCommand::AudioChunk(chunk)) => {
                            pending_lid_buf.extend_from_slice(&chunk);
                            samples_since_check += chunk.len();
                            let timed_out = pending_lid_buf.len() >= LID_MAX_WAIT_SAMPLES;
                            if timed_out || samples_since_check >= 3_200 {
                                samples_since_check = 0;
                                let speech_len = transient_lid
                                    .as_ref()
                                    .and_then(|l| l.speech(&pending_lid_buf))
                                    .map_or(0, |s| s.len());
                                if speech_len >= LID_TARGET_SPEECH_SAMPLES || timed_out {
                                    break;
                                }
                            }
                        }
                        Ok(EngineCommand::FinishSession) => {
                            finished_early = true;
                            break;
                        }
                        Ok(EngineCommand::CancelSession) => return None,
                        Ok(other @ EngineCommand::Shutdown)
                        | Ok(other @ EngineCommand::LoadModels { .. }) => return Some(other),
                        Ok(EngineCommand::SetAutoParagraphs { .. })
                        | Ok(EngineCommand::StartSession { .. }) => {}
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            return Some(EngineCommand::Shutdown);
                        }
                    }
                }

                if finished_early && pending_lid_buf.is_empty() {
                    emit(EngineEvent::FinalText(String::new()));
                    return None;
                }

                let decision = resolve_auto_lid(
                    transient_lid.as_ref(),
                    &candidates,
                    &pending_lid_buf,
                    ui_fallback,
                );
                // Immediately free ~33.7 MB of dequantized LID weights before running ASR.
                drop(transient_lid);
                emit(EngineEvent::LanguageChanged(decision.start_lang.clone()));

                if finished_early {
                    let models = match rt.get_or_load_pack(&decision.pack_id) {
                        Ok(m) => m,
                        Err(err) => {
                            emit(EngineEvent::SessionError(err));
                            return None;
                        }
                    };
                    let mut session =
                        create_session(models, &decision.allowed, &decision.start_lang);
                    acc.apply(session.push(&pending_lid_buf), emit);
                    acc.apply(session.finish(), emit);
                    emit(EngineEvent::FinalText(acc.current_text()));
                    return None;
                }

                (decision, pending_lid_buf)
            }
        }
    };

    let models = match rt.get_or_load_pack(&decision.pack_id) {
        Ok(m) => m,
        Err(err) => {
            emit(EngineEvent::SessionError(err));
            return None;
        }
    };

    run_active_session_loop(
        models,
        &decision.allowed,
        &decision.start_lang,
        &replay_buf,
        &mut acc,
        cmd_rx,
        emit,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tinyasr_version_is_nine() {
        assert_eq!(tinyasr::version(), 9);
    }

    #[test]
    fn join_words_respects_join_flag_and_breaks() {
        let words = vec![
            Word {
                text: "Привет,".into(),
                start: 0.0,
                end: 0.4,
                join: false,
            },
            Word {
                text: "мир".into(),
                start: 0.4,
                end: 0.8,
                join: false,
            },
            Word {
                text: "!".into(),
                start: 0.8,
                end: 0.9,
                join: true,
            },
            Word {
                text: "\n\n".into(),
                start: 0.9,
                end: 0.9,
                join: false,
            },
            Word {
                text: "Новый".into(),
                start: 1.0,
                end: 1.4,
                join: false,
            },
            Word {
                text: "абзац.".into(),
                start: 1.4,
                end: 1.8,
                join: false,
            },
        ];
        assert_eq!(join_words(&words), "Привет, мир!\n\nНовый абзац.");
    }

    #[test]
    fn multipack_lid_empty_or_short_falls_back_to_ui_lang() {
        let cands = [
            ("en-ru-uk", "en"),
            ("en-ru-uk", "ru"),
            ("en-ru-uk", "uk"),
            ("fr-de", "fr"),
            ("fr-de", "de"),
        ];
        let d_empty = decide_multipack_lid(&[], &cands, 0, "ru");
        assert!(d_empty.used_fallback);
        assert_eq!(d_empty.pack_id, "en-ru-uk");
        assert_eq!(d_empty.allowed, vec!["ru"]);
        assert_eq!(d_empty.start_lang, "ru");

        let d_short = decide_multipack_lid(&[("de", 0.95)], &cands, 3_999, "ru");
        assert!(d_short.used_fallback);
        assert_eq!(d_short.pack_id, "en-ru-uk");
        assert_eq!(d_short.allowed, vec!["ru"]);
    }

    #[test]
    fn multipack_lid_confident_picks_matching_pack() {
        let cands = [
            ("en-ru-uk", "en"),
            ("en-ru-uk", "ru"),
            ("en-ru-uk", "uk"),
            ("fr-de", "fr"),
            ("fr-de", "de"),
        ];
        let d = decide_multipack_lid(&[("de", 0.91), ("ru", 0.05)], &cands, 20_000, "en");
        assert!(!d.used_fallback);
        assert_eq!(d.pack_id, "fr-de");
        assert_eq!(d.allowed, vec!["de"]);
        assert_eq!(d.start_lang, "de");
    }

    #[test]
    fn multipack_lid_uncertain_same_pack_uses_top_two() {
        let cands = [
            ("en-ru-uk", "en"),
            ("en-ru-uk", "ru"),
            ("en-ru-uk", "uk"),
            ("fr-de", "fr"),
            ("fr-de", "de"),
        ];
        let d = decide_multipack_lid(
            &[("other", 0.6), ("ru", 0.52), ("uk", 0.41), ("de", 0.07)],
            &cands,
            20_000,
            "en",
        );
        assert!(!d.used_fallback);
        assert_eq!(d.pack_id, "en-ru-uk");
        assert_eq!(d.allowed, vec!["ru", "uk"]);
        assert_eq!(d.start_lang, "ru");
    }

    #[test]
    fn multipack_lid_uncertain_cross_pack_uses_top_one_pack() {
        let cands = [
            ("en-ru-uk", "en"),
            ("en-ru-uk", "ru"),
            ("fr-de", "fr"),
            ("fr-de", "de"),
        ];
        let d = decide_multipack_lid(&[("ru", 0.55), ("de", 0.40)], &cands, 20_000, "en");
        assert!(!d.used_fallback);
        assert_eq!(d.pack_id, "en-ru-uk");
        assert_eq!(d.allowed, vec!["ru"]);
        assert_eq!(d.start_lang, "ru");
    }
}
