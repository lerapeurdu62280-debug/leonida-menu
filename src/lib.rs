//! Leonida Menu : mod du moteur (DLL dans `mods\`). Écrit de zéro. Parle au moteur par la table C
//! documentée (`victory_mod_init`) ; l'overlay vit dans son propre thread (voir `overlay`).
pub mod game;
pub mod metrics;
pub mod overlay;
pub mod scan;
pub mod settings;
pub mod stats;
pub mod ui;

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;

/// Ligne ajoutée par un autre mod (version 2 de la table).
#[repr(C)]
pub struct OtherModLine {
    pub label: [u8; 96],
    pub switch: bool,
    pub on: bool,
}

#[repr(C)]
pub struct ModApi {
    pub version: u32,
    pub image_base: usize,
    pub image_size: usize,
    pub read: extern "C" fn(usize, *mut u8, usize) -> bool,
    pub write: extern "C" fn(usize, *const u8, usize) -> bool,
    pub log: extern "C" fn(*const c_char),
    pub add_switch: extern "C" fn(*const c_char, extern "C" fn(bool, *mut c_void), *mut c_void),
    pub add_action: extern "C" fn(*const c_char, extern "C" fn(*mut c_void), *mut c_void),
    pub on_frame: extern "C" fn(extern "C" fn(*mut c_void), *mut c_void),
    // --- version 2 : ne lire qu'avec version >= 2 ---
    pub mods_dir: *const c_char,
    pub show_page: *const c_void,
    pub page_open: extern "C" fn(bool),
    pub settings_open: *const c_void,
    pub close_settings: *const c_void,
    pub other_mod_line: extern "C" fn(usize, *mut OtherModLine) -> bool,
    pub other_mod_run: extern "C" fn(usize),
}

// SAFETY: la table est remplie une fois par le moteur puis seulement lue.
unsafe impl Sync for ModApi {}
unsafe impl Send for ModApi {}

pub struct Shared {
    pub stats: stats::Stats,
    pub lines: Vec<ui::Line>,
    pub run: Vec<usize>,
    pub hold: bool,
    pub scan: scan::Scanner,
    frame: u64,
    held: bool,
}

pub static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(|| {
    Mutex::new(Shared { stats: Default::default(), lines: vec![], run: vec![], hold: false, scan: Default::default(), frame: 0, held: false })
});
static API: OnceLock<&'static ModApi> = OnceLock::new();

pub fn log(msg: &str) {
    if let (Some(api), Ok(c)) = (API.get(), CString::new(msg)) {
        (api.log)(c.as_ptr());
    }
}

/// Accès mémoire du jeu pour le scanner.
pub fn mem_read(at: usize, out: &mut [u8]) -> bool {
    API.get().is_some_and(|a| (a.read)(at, out.as_mut_ptr(), out.len()))
}
pub fn mem_write(at: usize, data: &[u8]) -> bool {
    API.get().is_some_and(|a| (a.write)(at, data.as_ptr(), data.len()))
}
pub fn image() -> (usize, usize) {
    API.get().map_or((0, 0), |a| (a.image_base, a.image_size))
}

/// Appelée à chaque image, sur le fil du jeu : reste courte.
extern "C" fn tick(_: *mut c_void) {
    let Some(api) = API.get() else { return };
    let mut sh = SHARED.lock().unwrap();
    sh.stats.push(Instant::now());
    sh.frame += 1;
    sh.scan.freeze_tick();
    if api.version >= 2 {
        if sh.frame % 30 == 0 {
            let mut lines = vec![];
            let mut l = OtherModLine { label: [0; 96], switch: false, on: false };
            while lines.len() < 64 && (api.other_mod_line)(lines.len(), &mut l) {
                let end = l.label.iter().position(|b| *b == 0).unwrap_or(96);
                lines.push(ui::Line { label: String::from_utf8_lossy(&l.label[..end]).into_owned(), switch: l.switch, on: l.on });
            }
            sh.lines = lines;
        }
        for i in std::mem::take(&mut sh.run) {
            (api.other_mod_run)(i);
        }
        if sh.hold != sh.held {
            sh.held = sh.hold;
            (api.page_open)(sh.hold);
        }
    }
}

/// # Safety
/// Appelée par le moteur avec un pointeur de table valide pour toute la durée du processus.
#[no_mangle]
pub unsafe extern "C" fn victory_mod_init(api: *const ModApi) -> i32 {
    let Some(api) = api.as_ref() else { return 1 };
    if api.version < 1 {
        return 1;
    }
    let api: &'static ModApi = &*(api as *const ModApi);
    let _ = API.set(api);
    (api.on_frame)(tick, std::ptr::null_mut());
    let dir = (api.version >= 2 && !api.mods_dir.is_null()).then(|| PathBuf::from(CStr::from_ptr(api.mods_dir).to_string_lossy().into_owned()));
    overlay::spawn(dir);
    game::install_when_ready();
    log("leonida-menu: charge (INSERT ouvre le menu)");
    0
}
