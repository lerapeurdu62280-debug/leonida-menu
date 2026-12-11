//! Leonida Menu : mod du moteur (DLL dans `mods\`). Écrit de zéro. Parle au moteur par la table C
//! documentée (`victory_mod_init`) ; l'overlay vit dans son propre thread (voir `overlay`).
pub mod commands;
pub mod money;
pub mod game;
pub mod metrics;
pub mod overlay;
pub mod scan;
pub mod settings;
pub mod stats;
pub mod teleport;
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

/// Accès mémoire du jeu pour le scanner : par le moteur s'il fournit la table, sinon directement (mode autonome).
pub fn mem_read(at: usize, out: &mut [u8]) -> bool {
    match API.get() {
        Some(a) => (a.read)(at, out.as_mut_ptr(), out.len()),
        None => unsafe {
            use windows::Win32::System::{Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess};
            ReadProcessMemory(GetCurrentProcess(), at as *const c_void, out.as_mut_ptr().cast(), out.len(), None).is_ok()
        },
    }
}
pub fn mem_write(at: usize, data: &[u8]) -> bool {
    match API.get() {
        Some(a) => (a.write)(at, data.as_ptr(), data.len()),
        None => unsafe {
            use windows::Win32::System::{Diagnostics::Debug::WriteProcessMemory, Threading::GetCurrentProcess};
            WriteProcessMemory(GetCurrentProcess(), at as *const c_void, data.as_ptr().cast(), data.len(), None).is_ok()
        },
    }
}
pub fn image() -> (usize, usize) {
    if let Some(a) = API.get() {
        return (a.image_base, a.image_size);
    }
    // Mode autonome : LARP place lui-même le jeu en mémoire (ce n'est pas un module Windows, et l'exécutable du
    // processus est larp.exe) : on cherche la réservation dont la fonction de manette du jeu est à sa place.
    if let Some(g) = GAME_IMAGE.get() {
        return *g;
    }
    match find_game_image() {
        Some(g) => *GAME_IMAGE.get_or_init(|| g),
        None => (0, 0),
    }
}

static GAME_IMAGE: OnceLock<(usize, usize)> = OnceLock::new();

fn find_game_image() -> Option<(usize, usize)> {
    use windows::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT};
    let (rva, sig) = game::anchor();
    let mut at = 0x1_0000usize;
    let mut buf = vec![0u8; sig.len()];
    while at < 0x7FFF_FFFF_0000 {
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        // SAFETY : VirtualQuery ne fait que décrire l'espace d'adresses du processus.
        if unsafe { VirtualQuery(Some(at as *const c_void), &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let (base, size) = (mbi.BaseAddress as usize, mbi.RegionSize);
        let alloc = mbi.AllocationBase as usize;
        if mbi.State == MEM_COMMIT && alloc == base && mem_read(base + rva, &mut buf) && buf == sig {
            return Some((base, 0x0B06_C0DC));
        }
        at = base.checked_add(size.max(0x1000))?;
    }
    None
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
    commands::watch(dir);
    game::install_when_ready();
    log("leonida-menu: charge (mode cache, ordres du lanceur)");
    0
}

/// Le moteur 1.2.4 se contente de charger la DLL (sans appeler `victory_mod_init`) : au chargement,
/// un fil attend un instant, et si la table n'est pas venue, démarre tout seul (pas de FPS : aucune image signalée).
#[no_mangle]
pub extern "system" fn DllMain(_module: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == 1 {
        let _ = std::thread::Builder::new().name("leonida-menu-autonome".into()).spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(3));
            if API.get().is_some() {
                return;
            }
            let dir = own_dir();
            commands::watch(dir);
            game::install_when_ready();
            loop {
                SHARED.lock().unwrap().scan.freeze_tick();
                std::thread::sleep(std::time::Duration::from_millis(16));
            }
        });
    }
    1
}

fn own_dir() -> Option<PathBuf> {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
    unsafe {
        let mut h = HMODULE::default();
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, windows::core::PCWSTR(own_dir as *const u16), &mut h).ok()?;
        let mut b = [0u16; 520];
        let n = GetModuleFileNameW(Some(h), &mut b) as usize;
        PathBuf::from(String::from_utf16_lossy(&b[..n])).parent().map(|p| p.to_path_buf())
    }
}
