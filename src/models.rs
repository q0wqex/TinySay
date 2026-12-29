use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use flate2::read::GzDecoder;
use futures_util::StreamExt;
use reqwest::redirect::Policy;

use crate::wake::WakeHandle;

pub const DEFAULT_PACK_ID: &str = "en-ru-uk";
pub const PACK_MIN_BYTES: u64 = 20_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreKind {
    Vad,
    Lid,
    Par,
}

#[derive(Debug, Clone, Copy)]
pub struct CoreSpec {
    pub kind: CoreKind,
    pub filename: &'static str,
    pub gz_filename: &'static str,
    pub min_bytes: u64,
    pub magic: Option<&'static [u8]>,
    pub mirrors: &'static [&'static str],
}

pub const VAD_MIRRORS: &[&str] = &[
    "https://cdn.jsdelivr.net/gh/dkaraush/tinyasr@main/models/silero_vad.onnx.gz",
    "https://fastly.jsdelivr.net/gh/dkaraush/tinyasr@main/models/silero_vad.onnx.gz",
    "https://gcore.jsdelivr.net/gh/dkaraush/tinyasr@main/models/silero_vad.onnx.gz",
    "https://cdn.statically.io/gh/dkaraush/tinyasr/main/models/silero_vad.onnx.gz",
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/silero_vad.onnx.gz",
    "https://raw.githubusercontent.com/dkaraush/tinyasr/main/models/silero_vad.onnx.gz",
    "https://rawcdn.githack.com/dkaraush/tinyasr/main/models/silero_vad.onnx.gz",
];

pub const LID_MIRRORS: &[&str] = &[
    "https://cdn.jsdelivr.net/gh/dkaraush/tinyasr@main/models/tinylid.bin.gz",
    "https://fastly.jsdelivr.net/gh/dkaraush/tinyasr@main/models/tinylid.bin.gz",
    "https://gcore.jsdelivr.net/gh/dkaraush/tinyasr@main/models/tinylid.bin.gz",
    "https://cdn.statically.io/gh/dkaraush/tinyasr/main/models/tinylid.bin.gz",
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/tinylid.bin.gz",
    "https://raw.githubusercontent.com/dkaraush/tinyasr/main/models/tinylid.bin.gz",
    "https://rawcdn.githack.com/dkaraush/tinyasr/main/models/tinylid.bin.gz",
];

pub const PAR_MIRRORS: &[&str] = &[
    "https://cdn.jsdelivr.net/gh/dkaraush/tinyasr@main/models/tinypar.tpar.gz",
    "https://fastly.jsdelivr.net/gh/dkaraush/tinyasr@main/models/tinypar.tpar.gz",
    "https://gcore.jsdelivr.net/gh/dkaraush/tinyasr@main/models/tinypar.tpar.gz",
    "https://cdn.statically.io/gh/dkaraush/tinyasr/main/models/tinypar.tpar.gz",
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/tinypar.tpar.gz",
    "https://raw.githubusercontent.com/dkaraush/tinyasr/main/models/tinypar.tpar.gz",
    "https://rawcdn.githack.com/dkaraush/tinyasr/main/models/tinypar.tpar.gz",
];

pub const CORE_SPECS: &[CoreSpec] = &[
    CoreSpec {
        kind: CoreKind::Vad,
        filename: "silero_vad.onnx",
        gz_filename: "silero_vad.onnx.gz",
        min_bytes: 500_000,
        magic: None,
        mirrors: VAD_MIRRORS,
    },
    CoreSpec {
        kind: CoreKind::Lid,
        filename: "tinylid.bin",
        gz_filename: "tinylid.bin.gz",
        min_bytes: 2_000_000,
        magic: Some(b"TLID"),
        mirrors: LID_MIRRORS,
    },
    CoreSpec {
        kind: CoreKind::Par,
        filename: "tinypar.tpar",
        gz_filename: "tinypar.tpar.gz",
        min_bytes: 200_000,
        magic: Some(b"TPAR"),
        mirrors: PAR_MIRRORS,
    },
];

#[derive(Debug, Clone, Copy)]
pub struct LangInfo {
    pub code: &'static str,
    pub name: &'static str,
}

const fn l(code: &'static str, name: &'static str) -> LangInfo {
    LangInfo { code, name }
}

#[derive(Debug, Clone, Copy)]
pub struct PackSpec {
    pub id: &'static str,
    pub filename: &'static str,
    pub gz_filename: &'static str,
    pub name: &'static str,
    pub languages: &'static [LangInfo],
    pub approx_mb: f32,
}

pub const PACK_CATALOG: &[PackSpec] = &[
    PackSpec {
        id: "en-ru-uk",
        filename: "en-ru-uk.tzf",
        gz_filename: "en-ru-uk.tzf.gz",
        name: "English, Russian & Ukrainian",
        languages: &[l("en", "English"), l("ru", "Russian"), l("uk", "Ukrainian")],
        approx_mb: 31.9,
    },
    PackSpec {
        id: "en-es-it-pt",
        filename: "en-es-it-pt.tzf",
        gz_filename: "en-es-it-pt.tzf.gz",
        name: "English, Spanish, Italian & Portuguese",
        languages: &[
            l("en", "English"),
            l("es", "Spanish"),
            l("it", "Italian"),
            l("pt", "Portuguese"),
        ],
        approx_mb: 30.7,
    },
    PackSpec {
        id: "fr-de",
        filename: "fr-de.tzf",
        gz_filename: "fr-de.tzf.gz",
        name: "French & German",
        languages: &[l("fr", "French"), l("de", "German")],
        approx_mb: 30.8,
    },
    PackSpec {
        id: "pl-cs-sk",
        filename: "pl-cs-sk.tzf",
        gz_filename: "pl-cs-sk.tzf.gz",
        name: "Polish, Czech & Slovak",
        languages: &[l("pl", "Polish"), l("cs", "Czech"), l("sk", "Slovak")],
        approx_mb: 30.3,
    },
    PackSpec {
        id: "nl-sv-no-da-is-af",
        filename: "nl-sv-no-da-is-af.tzf",
        gz_filename: "nl-sv-no-da-is-af.tzf.gz",
        name: "Dutch & Nordic Languages",
        languages: &[
            l("nl", "Dutch"),
            l("sv", "Swedish"),
            l("no", "Norwegian"),
            l("da", "Danish"),
            l("is", "Icelandic"),
            l("af", "Afrikaans"),
        ],
        approx_mb: 36.5,
    },
    PackSpec {
        id: "bg-sr-hr-bs-sl-mk",
        filename: "bg-sr-hr-bs-sl-mk.tzf",
        gz_filename: "bg-sr-hr-bs-sl-mk.tzf.gz",
        name: "South Slavic Languages",
        languages: &[
            l("bg", "Bulgarian"),
            l("sr", "Serbian"),
            l("hr", "Croatian"),
            l("bs", "Bosnian"),
            l("sl", "Slovenian"),
            l("mk", "Macedonian"),
        ],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "hu-fi-et",
        filename: "hu-fi-et.tzf",
        gz_filename: "hu-fi-et.tzf.gz",
        name: "Hungarian, Finnish & Estonian",
        languages: &[l("hu", "Hungarian"), l("fi", "Finnish"), l("et", "Estonian")],
        approx_mb: 36.0,
    },
    PackSpec {
        id: "ro-sq",
        filename: "ro-sq.tzf",
        gz_filename: "ro-sq.tzf.gz",
        name: "Romanian & Albanian",
        languages: &[l("ro", "Romanian"), l("sq", "Albanian")],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "lt-lv",
        filename: "lt-lv.tzf",
        gz_filename: "lt-lv.tzf.gz",
        name: "Lithuanian & Latvian",
        languages: &[l("lt", "Lithuanian"), l("lv", "Latvian")],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "el",
        filename: "el.tzf",
        gz_filename: "el.tzf.gz",
        name: "Greek",
        languages: &[l("el", "Greek")],
        approx_mb: 34.2,
    },
    PackSpec {
        id: "be",
        filename: "be.tzf",
        gz_filename: "be.tzf.gz",
        name: "Belarusian",
        languages: &[l("be", "Belarusian")],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "tr-az",
        filename: "tr-az.tzf",
        gz_filename: "tr-az.tzf.gz",
        name: "Turkish & Azerbaijani",
        languages: &[l("tr", "Turkish"), l("az", "Azerbaijani")],
        approx_mb: 29.9,
    },
    PackSpec {
        id: "kk-ky",
        filename: "kk-ky.tzf",
        gz_filename: "kk-ky.tzf.gz",
        name: "Kazakh & Kyrgyz",
        languages: &[l("kk", "Kazakh"), l("ky", "Kyrgyz")],
        approx_mb: 36.0,
    },
    PackSpec {
        id: "uz",
        filename: "uz.tzf",
        gz_filename: "uz.tzf.gz",
        name: "Uzbek",
        languages: &[l("uz", "Uzbek")],
        approx_mb: 32.6,
    },
    PackSpec {
        id: "tk",
        filename: "tk.tzf",
        gz_filename: "tk.tzf.gz",
        name: "Turkmen",
        languages: &[l("tk", "Turkmen")],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "tt-ba",
        filename: "tt-ba.tzf",
        gz_filename: "tt-ba.tzf.gz",
        name: "Tatar & Bashkir",
        languages: &[l("tt", "Tatar"), l("ba", "Bashkir")],
        approx_mb: 36.0,
    },
    PackSpec {
        id: "tg",
        filename: "tg.tzf",
        gz_filename: "tg.tzf.gz",
        name: "Tajik",
        languages: &[l("tg", "Tajik")],
        approx_mb: 35.0,
    },
    PackSpec {
        id: "ka-hy",
        filename: "ka-hy.tzf",
        gz_filename: "ka-hy.tzf.gz",
        name: "Georgian & Armenian",
        languages: &[l("ka", "Georgian"), l("hy", "Armenian")],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "mn",
        filename: "mn.tzf",
        gz_filename: "mn.tzf.gz",
        name: "Mongolian",
        languages: &[l("mn", "Mongolian")],
        approx_mb: 35.0,
    },
    PackSpec {
        id: "ar",
        filename: "ar.tzf",
        gz_filename: "ar.tzf.gz",
        name: "Arabic",
        languages: &[l("ar", "Arabic")],
        approx_mb: 29.8,
    },
    PackSpec {
        id: "he",
        filename: "he.tzf",
        gz_filename: "he.tzf.gz",
        name: "Hebrew",
        languages: &[l("he", "Hebrew")],
        approx_mb: 36.0,
    },
    PackSpec {
        id: "fa",
        filename: "fa.tzf",
        gz_filename: "fa.tzf.gz",
        name: "Persian (Farsi)",
        languages: &[l("fa", "Persian")],
        approx_mb: 34.2,
    },
    PackSpec {
        id: "en-fa",
        filename: "en-fa.tzf",
        gz_filename: "en-fa.tzf.gz",
        name: "English & Persian",
        languages: &[l("en", "English"), l("fa", "Persian")],
        approx_mb: 28.7,
    },
    PackSpec {
        id: "ku",
        filename: "ku.tzf",
        gz_filename: "ku.tzf.gz",
        name: "Kurdish",
        languages: &[l("ku", "Kurdish")],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "am",
        filename: "am.tzf",
        gz_filename: "am.tzf.gz",
        name: "Amharic",
        languages: &[l("am", "Amharic")],
        approx_mb: 35.0,
    },
    PackSpec {
        id: "hi-mr-ur",
        filename: "hi-mr-ur.tzf",
        gz_filename: "hi-mr-ur.tzf.gz",
        name: "Hindi, Marathi & Urdu",
        languages: &[l("hi", "Hindi"), l("mr", "Marathi"), l("ur", "Urdu")],
        approx_mb: 30.4,
    },
    PackSpec {
        id: "bn",
        filename: "bn.tzf",
        gz_filename: "bn.tzf.gz",
        name: "Bengali",
        languages: &[l("bn", "Bengali")],
        approx_mb: 34.2,
    },
    PackSpec {
        id: "gu-bn-pa-si-or-as",
        filename: "gu-bn-pa-si-or-as.tzf",
        gz_filename: "gu-bn-pa-si-or-as.tzf.gz",
        name: "Indic Languages (GU/BN/PA/SI/OR/AS)",
        languages: &[
            l("gu", "Gujarati"),
            l("bn", "Bengali"),
            l("pa", "Punjabi"),
            l("si", "Sinhala"),
            l("or", "Odia"),
            l("as", "Assamese"),
        ],
        approx_mb: 36.5,
    },
    PackSpec {
        id: "ta-te-kn-ml",
        filename: "ta-te-kn-ml.tzf",
        gz_filename: "ta-te-kn-ml.tzf.gz",
        name: "Dravidian Languages (TA/TE/KN/ML)",
        languages: &[
            l("ta", "Tamil"),
            l("te", "Telugu"),
            l("kn", "Kannada"),
            l("ml", "Malayalam"),
        ],
        approx_mb: 37.0,
    },
    PackSpec {
        id: "zh",
        filename: "zh.tzf",
        gz_filename: "zh.tzf.gz",
        name: "Chinese (Mandarin)",
        languages: &[l("zh", "Chinese")],
        approx_mb: 35.5,
    },
    PackSpec {
        id: "yue",
        filename: "yue.tzf",
        gz_filename: "yue.tzf.gz",
        name: "Cantonese",
        languages: &[l("yue", "Cantonese")],
        approx_mb: 37.9,
    },
    PackSpec {
        id: "ja",
        filename: "ja.tzf",
        gz_filename: "ja.tzf.gz",
        name: "Japanese",
        languages: &[l("ja", "Japanese")],
        approx_mb: 37.0,
    },
    PackSpec {
        id: "ko",
        filename: "ko.tzf",
        gz_filename: "ko.tzf.gz",
        name: "Korean",
        languages: &[l("ko", "Korean")],
        approx_mb: 36.0,
    },
    PackSpec {
        id: "vi",
        filename: "vi.tzf",
        gz_filename: "vi.tzf.gz",
        name: "Vietnamese",
        languages: &[l("vi", "Vietnamese")],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "th-lo",
        filename: "th-lo.tzf",
        gz_filename: "th-lo.tzf.gz",
        name: "Thai & Lao",
        languages: &[l("th", "Thai"), l("lo", "Lao")],
        approx_mb: 35.1,
    },
    PackSpec {
        id: "id-ms",
        filename: "id-ms.tzf",
        gz_filename: "id-ms.tzf.gz",
        name: "Indonesian & Malay",
        languages: &[l("id", "Indonesian"), l("ms", "Malay")],
        approx_mb: 29.9,
    },
    PackSpec {
        id: "my",
        filename: "my.tzf",
        gz_filename: "my.tzf.gz",
        name: "Burmese (Myanmar)",
        languages: &[l("my", "Burmese")],
        approx_mb: 34.2,
    },
    PackSpec {
        id: "en-km",
        filename: "en-km.tzf",
        gz_filename: "en-km.tzf.gz",
        name: "English & Khmer",
        languages: &[l("en", "English"), l("km", "Khmer")],
        approx_mb: 28.7,
    },
];

pub fn core_by_kind(kind: CoreKind) -> &'static CoreSpec {
    CORE_SPECS
        .iter()
        .find(|s| s.kind == kind)
        .expect("all core kinds exist in CORE_SPECS")
}

pub fn find_pack(id: &str) -> Option<&'static PackSpec> {
    PACK_CATALOG.iter().find(|p| p.id == id)
}

pub fn core_path(models_dir: &Path, spec: &CoreSpec) -> PathBuf {
    models_dir.join(spec.filename)
}

pub fn pack_path(models_dir: &Path, pack: &PackSpec) -> PathBuf {
    models_dir.join(pack.filename)
}

pub fn pack_mirrors(gz_filename: &str) -> [String; 4] {
    [
        format!("https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/{gz_filename}"),
        format!("https://raw.githubusercontent.com/dkaraush/tinyasr/main/models/{gz_filename}"),
        format!("https://rawcdn.githack.com/dkaraush/tinyasr/main/models/{gz_filename}"),
        format!("https://hf-mirror.com/TelegramMessenger/TinyASR/resolve/main/models/{gz_filename}"),
    ]
}

pub fn validate_bytes(
    filename: &str,
    min_bytes: u64,
    magic: Option<&[u8]>,
    prefix: &[u8],
    total_len: u64,
) -> Result<(), String> {
    if total_len < min_bytes {
        return Err(format!(
            "{filename}: file too small ({total_len} bytes < {min_bytes} min)"
        ));
    }
    if let Some(m) = magic {
        if prefix.len() < m.len() || &prefix[..m.len()] != m {
            return Err(format!("{filename}: invalid file header"));
        }
    } else {
        let trimmed = prefix.iter().copied().find(|b| !b.is_ascii_whitespace());
        if matches!(trimmed, Some(b'<') | Some(b'{')) {
            return Err(format!("{filename}: unexpected HTML/JSON response"));
        }
    }
    Ok(())
}

fn validate_file(
    path: &Path,
    filename: &str,
    min_bytes: u64,
    magic: Option<&[u8]>,
) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("{filename}: {e}"))?;
    let mut file = File::open(path).map_err(|e| format!("{filename}: {e}"))?;
    let mut prefix = [0u8; 16];
    let n = file
        .read(&mut prefix)
        .map_err(|e| format!("{filename}: {e}"))?;
    validate_bytes(filename, min_bytes, magic, &prefix[..n], meta.len())
}

pub fn is_core_installed(models_dir: &Path, spec: &CoreSpec) -> bool {
    validate_file(
        &core_path(models_dir, spec),
        spec.filename,
        spec.min_bytes,
        spec.magic,
    )
    .is_ok()
}

pub fn is_pack_installed(models_dir: &Path, pack: &PackSpec) -> bool {
    validate_file(
        &pack_path(models_dir, pack),
        pack.filename,
        PACK_MIN_BYTES,
        Some(b"TZF"),
    )
    .is_ok()
}

pub fn installed_packs(models_dir: &Path) -> Vec<&'static PackSpec> {
    PACK_CATALOG
        .iter()
        .filter(|p| is_pack_installed(models_dir, p))
        .collect()
}

pub fn installed_languages(models_dir: &Path) -> Vec<(&'static str, &'static str)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for pack in installed_packs(models_dir) {
        for lang in pack.languages {
            if seen.insert(lang.code) {
                out.push((lang.code, lang.name));
            }
        }
    }
    out
}

pub fn missing_packs(models_dir: &Path) -> Vec<&'static PackSpec> {
    PACK_CATALOG
        .iter()
        .filter(|p| !is_pack_installed(models_dir, p))
        .collect()
}

pub fn missing_core(models_dir: &Path) -> Vec<&'static CoreSpec> {
    CORE_SPECS
        .iter()
        .filter(|s| !is_core_installed(models_dir, s))
        .collect()
}

pub fn required_models_ready(models_dir: &Path) -> bool {
    is_core_installed(models_dir, core_by_kind(CoreKind::Vad))
        && !installed_packs(models_dir).is_empty()
}

pub fn default_setup_ready(models_dir: &Path) -> bool {
    missing_core(models_dir).is_empty() && !installed_packs(models_dir).is_empty()
}

pub fn delete_pack(models_dir: &Path, pack_id: &str) -> Result<(), String> {
    let Some(pack) = find_pack(pack_id) else {
        return Err(format!("unknown pack: {pack_id}"));
    };
    let path = pack_path(models_dir, pack);
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("delete {}: {e}", pack.filename))?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum DownloadTarget {
    Core(&'static CoreSpec),
    Pack(&'static PackSpec),
}

impl DownloadTarget {
    fn filename(self) -> &'static str {
        match self {
            Self::Core(c) => c.filename,
            Self::Pack(p) => p.filename,
        }
    }

    fn gz_filename(self) -> &'static str {
        match self {
            Self::Core(c) => c.gz_filename,
            Self::Pack(p) => p.gz_filename,
        }
    }

    fn min_bytes(self) -> u64 {
        match self {
            Self::Core(c) => c.min_bytes,
            Self::Pack(_) => PACK_MIN_BYTES,
        }
    }

    fn magic(self) -> Option<&'static [u8]> {
        match self {
            Self::Core(c) => c.magic,
            Self::Pack(_) => Some(b"TZF"),
        }
    }

    fn mirrors(self) -> Vec<String> {
        match self {
            Self::Core(c) => c.mirrors.iter().map(|s| (*s).to_string()).collect(),
            Self::Pack(p) => pack_mirrors(p.gz_filename).into_iter().collect(),
        }
    }

    fn pack_id(self) -> Option<&'static str> {
        match self {
            Self::Core(_) => None,
            Self::Pack(p) => Some(p.id),
        }
    }
}

#[derive(Debug, Clone)]
pub enum DownloadEvent {
    Progress {
        file_name: String,
        mirror_host: String,
        file_index: usize,
        total_files: usize,
        bytes_done: u64,
        bytes_total: Option<u64>,
        overall_progress: f32,
        unpacking: bool,
    },
    PackInstalled(String),
    Finished,
    Cancelled {
        installed_any_pack: bool,
    },
    Failed {
        error: String,
        installed_any_pack: bool,
    },
}

pub struct DownloadHandle {
    pub rx: Receiver<DownloadEvent>,
    cancel: Arc<AtomicBool>,
}

impl DownloadHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn host_of(url: &str) -> String {
    url.split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url)
        .to_string()
}

pub fn start_download_default(
    models_dir: PathBuf,
    wake: WakeHandle,
) -> Option<DownloadHandle> {
    let mut queue: Vec<DownloadTarget> = missing_core(&models_dir)
        .into_iter()
        .map(DownloadTarget::Core)
        .collect();
    if installed_packs(&models_dir).is_empty() {
        if let Some(default_pack) = find_pack(DEFAULT_PACK_ID) {
            queue.push(DownloadTarget::Pack(default_pack));
        }
    }
    start_download_queue(models_dir, queue, wake)
}

pub fn start_download_pack(
    models_dir: PathBuf,
    pack: &'static PackSpec,
    wake: WakeHandle,
) -> Option<DownloadHandle> {
    let mut queue: Vec<DownloadTarget> = missing_core(&models_dir)
        .into_iter()
        .map(DownloadTarget::Core)
        .collect();
    if !is_pack_installed(&models_dir, pack) {
        queue.push(DownloadTarget::Pack(pack));
    }
    start_download_queue(models_dir, queue, wake)
}

pub fn start_download_all(
    models_dir: PathBuf,
    wake: WakeHandle,
) -> Option<DownloadHandle> {
    let mut queue: Vec<DownloadTarget> = missing_core(&models_dir)
        .into_iter()
        .map(DownloadTarget::Core)
        .collect();
    for pack in missing_packs(&models_dir) {
        queue.push(DownloadTarget::Pack(pack));
    }
    start_download_queue(models_dir, queue, wake)
}

fn start_download_queue(
    models_dir: PathBuf,
    queue: Vec<DownloadTarget>,
    wake: WakeHandle,
) -> Option<DownloadHandle> {
    if queue.is_empty() {
        return None;
    }

    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_thread = Arc::clone(&cancel);

    std::thread::Builder::new()
        .name("tinysay-downloader".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = tx.send(DownloadEvent::Failed {
                        error: format!("tokio runtime: {e}"),
                        installed_any_pack: false,
                    });
                    wake.wake();
                    return;
                }
            };

            rt.block_on(download_all(models_dir, queue, cancel_thread, tx, wake));
        })
        .ok()?;

    Some(DownloadHandle { rx, cancel })
}

async fn download_all(
    models_dir: PathBuf,
    targets: Vec<DownloadTarget>,
    cancel: Arc<AtomicBool>,
    tx: Sender<DownloadEvent>,
    wake: WakeHandle,
) {
    if let Err(e) = fs::create_dir_all(&models_dir) {
        let _ = tx.send(DownloadEvent::Failed {
            error: format!("create models dir: {e}"),
            installed_any_pack: false,
        });
        wake.wake();
        return;
    }

    let client = match reqwest::Client::builder()
        .redirect(Policy::limited(10))
        .connect_timeout(Duration::from_secs(15))
        .user_agent("TinySay/0.1")
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(DownloadEvent::Failed {
                error: format!("http client: {e}"),
                installed_any_pack: false,
            });
            wake.wake();
            return;
        }
    };

    let mut installed_any_pack = false;
    let total_files = targets.len();
    for (idx, target) in targets.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(DownloadEvent::Cancelled { installed_any_pack });
            wake.wake();
            return;
        }

        match download_one(
            &client,
            &models_dir,
            target,
            idx,
            total_files,
            &cancel,
            &tx,
            &wake,
        )
        .await
        {
            Ok(()) => {
                if let Some(pack_id) = target.pack_id() {
                    installed_any_pack = true;
                    let _ = tx.send(DownloadEvent::PackInstalled(pack_id.to_string()));
                    wake.wake();
                }
            }
            Err(_) if cancel.load(Ordering::Relaxed) => {
                let _ = tx.send(DownloadEvent::Cancelled { installed_any_pack });
                wake.wake();
                return;
            }
            Err(error) => {
                let _ = tx.send(DownloadEvent::Failed {
                    error,
                    installed_any_pack,
                });
                wake.wake();
                return;
            }
        }
    }

    let _ = tx.send(DownloadEvent::Finished);
    wake.wake();
}

#[allow(clippy::too_many_arguments)]
async fn download_one(
    client: &reqwest::Client,
    models_dir: &Path,
    target: DownloadTarget,
    file_index: usize,
    total_files: usize,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<DownloadEvent>,
    wake: &WakeHandle,
) -> Result<(), String> {
    let filename = target.filename();
    let gz_filename = target.gz_filename();
    let min_bytes = target.min_bytes();
    let magic = target.magic();
    let dest = models_dir.join(filename);
    let gz_part = models_dir.join(format!("{gz_filename}.part"));
    let out_part = models_dir.join(format!("{filename}.part"));

    let mut errors = Vec::new();
    for mirror in target.mirrors() {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&gz_part);
            let _ = fs::remove_file(&out_part);
            return Err("cancelled".to_string());
        }

        let mirror_host = host_of(&mirror);
        let resp = match client.get(&mirror).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                errors.push(format!("{mirror_host}: HTTP {}", r.status()));
                continue;
            }
            Err(e) => {
                errors.push(format!("{mirror_host}: {e}"));
                continue;
            }
        };

        let bytes_total = resp.content_length();
        let mut bytes_done = 0u64;
        let mut last_ui_report = std::time::Instant::now();

        let mut tmp_file = match File::create(&gz_part) {
            Ok(f) => f,
            Err(e) => return Err(format!("create {}: {e}", gz_part.display())),
        };

        let mut stream = resp.bytes_stream();
        let mut stream_err = None;

        while let Some(chunk_res) = stream.next().await {
            if cancel.load(Ordering::Relaxed) {
                drop(tmp_file);
                let _ = fs::remove_file(&gz_part);
                return Err("cancelled".to_string());
            }
            match chunk_res {
                Ok(chunk) => {
                    if let Err(e) = tmp_file.write_all(&chunk) {
                        stream_err = Some(format!("write failed: {e}"));
                        break;
                    }
                    bytes_done += chunk.len() as u64;
                    if last_ui_report.elapsed() >= Duration::from_millis(60) {
                        let frac = bytes_total
                            .filter(|&t| t > 0)
                            .map(|t| (bytes_done as f32 / t as f32).clamp(0.0, 1.0))
                            .unwrap_or(0.0);
                        let overall = (file_index as f32 + frac * 0.9) / total_files as f32;
                        let _ = tx.send(DownloadEvent::Progress {
                            file_name: filename.to_string(),
                            mirror_host: mirror_host.clone(),
                            file_index,
                            total_files,
                            bytes_done,
                            bytes_total,
                            overall_progress: overall.clamp(0.0, 1.0),
                            unpacking: false,
                        });
                        wake.wake();
                        last_ui_report = std::time::Instant::now();
                    }
                }
                Err(e) => {
                    stream_err = Some(e.to_string());
                    break;
                }
            }
        }

        if let Err(e) = tmp_file.flush() {
            stream_err = Some(format!("flush failed: {e}"));
        }
        drop(tmp_file);

        if let Some(err) = stream_err {
            let _ = fs::remove_file(&gz_part);
            errors.push(format!("{mirror_host}: {err}"));
            continue;
        }

        let overall_unpack = (file_index as f32 + 0.92) / total_files as f32;
        let _ = tx.send(DownloadEvent::Progress {
            file_name: filename.to_string(),
            mirror_host: mirror_host.clone(),
            file_index,
            total_files,
            bytes_done,
            bytes_total,
            overall_progress: overall_unpack.clamp(0.0, 1.0),
            unpacking: true,
        });
        wake.wake();

        let gz_clone = gz_part.clone();
        let out_clone = out_part.clone();
        let dest_clone = dest.clone();
        let unpack_res = tokio::task::spawn_blocking(move || {
            unpack_and_commit_gz(&gz_clone, &out_clone, &dest_clone, filename, min_bytes, magic)
        })
        .await
        .map_err(|e| format!("unpack task panicked: {e}"))?;

        let _ = fs::remove_file(&gz_part);

        match unpack_res {
            Ok(()) => {
                let overall_done = (file_index as f32 + 1.0) / total_files as f32;
                let _ = tx.send(DownloadEvent::Progress {
                    file_name: filename.to_string(),
                    mirror_host,
                    file_index,
                    total_files,
                    bytes_done,
                    bytes_total: Some(bytes_done),
                    overall_progress: overall_done.clamp(0.0, 1.0),
                    unpacking: false,
                });
                wake.wake();
                return Ok(());
            }
            Err(e) => {
                let _ = fs::remove_file(&out_part);
                errors.push(format!("{mirror_host}: {e}"));
            }
        }
    }

    Err(format!("Failed to download {filename}: {}", errors.join("; ")))
}

fn unpack_and_commit_gz(
    gz_path: &Path,
    out_part: &Path,
    dest: &Path,
    filename: &str,
    min_bytes: u64,
    magic: Option<&[u8]>,
) -> Result<(), String> {
    let gz_file = File::open(gz_path).map_err(|e| format!("open gz: {e}"))?;
    let mut decoder = GzDecoder::new(gz_file);
    let mut out_file = File::create(out_part).map_err(|e| format!("create part: {e}"))?;
    if let Err(e) = io::copy(&mut decoder, &mut out_file) {
        let _ = fs::remove_file(out_part);
        return Err(format!("gzip unpack: {e}"));
    }
    out_file.flush().map_err(|e| format!("flush part: {e}"))?;
    drop(out_file);

    if let Err(e) = validate_file(out_part, filename, min_bytes, magic) {
        let _ = fs::remove_file(out_part);
        return Err(e);
    }

    commit_part_file(out_part, dest)
}

fn commit_part_file(part: &Path, dest: &Path) -> Result<(), String> {
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(part, dest).map_err(|e| {
        let _ = fs::remove_file(part);
        format!("commit {}: {e}", dest.display())
    })
}

fn match_target_for_path(path: &Path) -> Option<DownloadTarget> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    for spec in CORE_SPECS {
        if name == spec.filename || name == spec.gz_filename {
            return Some(DownloadTarget::Core(spec));
        }
    }
    for pack in PACK_CATALOG {
        if name == pack.filename || name == pack.gz_filename {
            return Some(DownloadTarget::Pack(pack));
        }
    }

    let stripped = name.strip_suffix(".gz").unwrap_or(&name);
    if stripped.ends_with(".onnx") {
        return Some(DownloadTarget::Core(core_by_kind(CoreKind::Vad)));
    }
    if stripped.ends_with(".bin") || stripped.contains("tinylid") {
        return Some(DownloadTarget::Core(core_by_kind(CoreKind::Lid)));
    }
    if stripped.ends_with(".tpar") || stripped.contains("tinypar") {
        return Some(DownloadTarget::Core(core_by_kind(CoreKind::Par)));
    }
    if stripped.ends_with(".tzf") {
        return find_pack(DEFAULT_PACK_ID).map(DownloadTarget::Pack);
    }

    if let Ok(mut f) = File::open(path) {
        let mut head = [0u8; 4];
        if f.read_exact(&mut head).is_ok() {
            if &head[..3] == b"TZF" {
                return find_pack(DEFAULT_PACK_ID).map(DownloadTarget::Pack);
            }
            if &head == b"TLID" {
                return Some(DownloadTarget::Core(core_by_kind(CoreKind::Lid)));
            }
            if &head == b"TPAR" {
                return Some(DownloadTarget::Core(core_by_kind(CoreKind::Par)));
            }
        }
    }
    None
}

pub fn import_manual_files(paths: &[PathBuf], models_dir: &Path) -> Result<usize, String> {
    fs::create_dir_all(models_dir).map_err(|e| format!("create models dir: {e}"))?;
    let mut imported = 0usize;

    for path in paths {
        let Some(target) = match_target_for_path(path) else {
            continue;
        };
        let filename = target.filename();
        let dest = models_dir.join(filename);
        let out_part = models_dir.join(format!("{filename}.part"));

        let is_gz = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gz"));

        if is_gz {
            unpack_and_commit_gz(
                path,
                &out_part,
                &dest,
                filename,
                target.min_bytes(),
                target.magic(),
            )?;
        } else {
            fs::copy(path, &out_part).map_err(|e| format!("copy {filename}: {e}"))?;
            if let Err(e) = validate_file(&out_part, filename, target.min_bytes(), target.magic())
            {
                let _ = fs::remove_file(&out_part);
                return Err(e);
            }
            commit_part_file(&out_part, &dest)?;
        }
        imported += 1;
    }

    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_38_unique_packs() {
        assert_eq!(PACK_CATALOG.len(), 38);
        assert_eq!(PACK_CATALOG[0].id, DEFAULT_PACK_ID);
        let mut ids = HashSet::new();
        let mut files = HashSet::new();
        for p in PACK_CATALOG {
            assert!(ids.insert(p.id), "duplicate id: {}", p.id);
            assert!(files.insert(p.filename), "duplicate file: {}", p.filename);
            assert!(!p.languages.is_empty(), "empty pack: {}", p.id);
        }
    }

    #[test]
    fn pack_mirrors_use_four_non_cdn_urls() {
        let mirrors = pack_mirrors("en-ru-uk.tzf.gz");
        assert_eq!(mirrors.len(), 4);
        assert!(mirrors[0].contains("huggingface.co"));
        assert!(mirrors[1].contains("raw.githubusercontent.com"));
        assert!(mirrors[2].contains("rawcdn.githack.com"));
        assert!(mirrors[3].contains("hf-mirror.com"));
        for url in &mirrors {
            assert!(!url.contains("jsdelivr"));
            assert!(!url.contains("statically"));
        }
    }

    #[test]
    fn core_models_use_seven_direct_mirrors() {
        for spec in CORE_SPECS {
            assert_eq!(spec.mirrors.len(), 7, "{}", spec.filename);
            assert!(spec.mirrors[0].contains("cdn.jsdelivr.net"));
            assert!(spec.mirrors[1].contains("fastly.jsdelivr.net"));
            assert!(spec.mirrors[2].contains("gcore.jsdelivr.net"));
            assert!(spec.mirrors[3].contains("cdn.statically.io"));
            assert!(spec.mirrors[4].contains("huggingface.co"));
            assert!(spec.mirrors[5].contains("raw.githubusercontent.com"));
            assert!(spec.mirrors[6].contains("rawcdn.githack.com"));
        }
    }

    #[test]
    fn validate_checks_size_and_magic() {
        assert!(validate_bytes("en-ru-uk.tzf", PACK_MIN_BYTES, Some(b"TZF"), b"TZF7xxxx", 1024).is_err());
        assert!(validate_bytes("en-ru-uk.tzf", PACK_MIN_BYTES, Some(b"TZF"), b"<html>404", 30_000_000).is_err());
        assert!(validate_bytes("en-ru-uk.tzf", PACK_MIN_BYTES, Some(b"TZF"), b"TZF7xxxx", 30_000_000).is_ok());

        let vad = core_by_kind(CoreKind::Vad);
        assert!(validate_bytes(vad.filename, vad.min_bytes, vad.magic, b"<!DOCTYPE html>", 1_000_000).is_err());
        assert!(validate_bytes(vad.filename, vad.min_bytes, vad.magic, b"\x08\x07\x12", 1_000_000).is_ok());

        let lid = core_by_kind(CoreKind::Lid);
        assert!(validate_bytes(lid.filename, lid.min_bytes, lid.magic, b"BAD!", 3_000_000).is_err());
        assert!(validate_bytes(lid.filename, lid.min_bytes, lid.magic, b"TLID\x01\x00\x00\x00", 3_000_000).is_ok());
    }
}
