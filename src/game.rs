//! Actions de jeu : on demande au jeu lui-même (ses propres fonctions de triche internes) plutôt que
//! d'écrire des nombres au hasard. Écrit de zéro. Méthode : le jeu lit sa manette plusieurs fois par
//! seconde dans une fonction à lui ; on remplace ses 7 premiers octets par un saut vers un petit relais
//! qui appelle notre code puis exécute ces 7 octets. Nos appels se font donc sur le fil du jeu.
//! Les adresses et signatures ont été relevées dans l'exécutable du joueur (game_scarlett_master.exe) ;
//! chaque fonction est comparée à sa signature avant tout appel : une autre version du jeu désactive
//! l'action concernée au lieu de planter.
use crate::{image, mem_read};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use windows::Win32::System::Memory::*;

struct Site {
    name: &'static str,
    rva: usize,
    bytes: &'static [u8],
}

const PAD: Site = Site { name: "PAD", rva: 0x1BAE8B0, bytes: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x8B, 0x35, 0x93, 0x56, 0xE0, 0x08, 0xB1, 0x01, 0x83] };
const HEALTH: Site = Site { name: "HEALTH", rva: 0x30119E0, bytes: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x35, 0x4A, 0x54, 0xB4, 0x07, 0x48, 0x85] };
const WANTED_UP: Site = Site { name: "WANTED_UP", rva: 0x2367300, bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x58] };
const WANTED_DOWN: Site = Site { name: "WANTED_DOWN", rva: 0x2367CB0, bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x58] };
const WEATHER: Site = Site { name: "WEATHER", rva: 0x23720A0, bytes: &[0x56, 0x57, 0x53, 0xC5, 0xFA, 0x10, 0x05, 0xED, 0x40, 0x7D, 0x08, 0xC5, 0xFA, 0x10, 0x0D, 0x29] };
const SPAWN: Site = Site { name: "SPAWN", rva: 0x3011D30, bytes: &[0x56, 0x48, 0x81, 0xEC, 0xE0, 0x07, 0x00, 0x00, 0xC5, 0xF8, 0x29, 0xB4, 0x24, 0xD0, 0x07, 0x00] };
const FIX: Site = Site { name: "FIX", rva: 0x1D1B1C0, bytes: &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0x8B, 0x89, 0x9C, 0x00, 0x00, 0x00, 0xE8, 0x6D] };
/// `mov rax,[rip+X]` : X = le joueur local.
const FIND_PED: Site = Site { name: "FIND_PED", rva: 0x4B0330, bytes: &[0x84, 0xC9, 0x75, 0x08, 0x48, 0x8B, 0x05, 0xFD, 0x6A, 0x6A, 0x0A, 0xC3] };
/// `mov rdi,[rip+X]` : X = le véhicule du joueur.
const VEH_READ: Site = Site { name: "VEH_READ", rva: 0x3011A91, bytes: &[0x48, 0x8B, 0x3D, 0x30, 0x46, 0xB6, 0x07] };

/// Modèles de véhicules que les triches du jeu font apparaître (hachages), dans l'ordre.
/// (hash du modèle, &id, 0) -> archétype ; `bool HasModelLoaded(id)` ; la native REQUEST_MODEL (modèle, 0).
/// La triche « véhicule » du jeu plante (image+0x2215c35, écriture en 0) si le modèle n'est pas déjà en mémoire :
/// on le demande d'abord, et on la lance une fois le modèle chargé (relevé par le trainer d'edupode).
const ARCHETYPE: Site = Site { name: "ARCHETYPE", rva: 0xBF810, bytes: &[0x56, 0x57, 0x55, 0x53, 0x48, 0x85, 0xC9, 0x74, 0x4B, 0x44, 0x8B, 0x15, 0xB4, 0x64, 0x61, 0x07] };
const MODEL_LOADED: Site = Site { name: "MODEL_LOADED", rva: 0x4F16110, bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x89, 0xCD, 0x81, 0xE5, 0xFF, 0xFF, 0x3F, 0x00] };
const REQUEST_MODEL: Site = Site { name: "REQUEST_MODEL", rva: 0x4461060, bytes: &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78, 0x28, 0x48, 0x8D, 0x3D] };
const NO_MODEL: u32 = 0x3F_FFFF;
/// Le véhicule en cours de chargement : (modèle, id, depuis).
static LOADING: Mutex<Option<(u64, u32, std::time::Instant)>> = Mutex::new(None);

/// Le contexte d'appel d'une native du jeu (ce que sa machine virtuelle passe).
#[repr(C)]
struct CallContext {
    args: *mut u64,
    results: *mut u64,
    arg_cells: u32,
    result_cells: u32,
    rest: [u64; 16],
}

/// Clé de modèle = 64 bits bas de MurmurHash3_x64_128 (graine 0) du nom en minuscules (vérifié contre les clés
/// publiées par CTA/Kerosene). Ordre : Tempesta, Itali RSX, Emerus, Furia, Banshee, Coquette, '90 Elegy, Dominator.
pub const CARS: [u64; 8] = [
    0xC5DF_EB18_0225_A12A, 0xFC18_EF4C_CE88_602D, 0x9132_B1FA_6B15_6C7C, 0x53A3_F4AE_497E_0C3B,
    0x4892_BE1F_9E76_DE37, 0xEAAF_21F3_8026_627D, 0xD3A1_9CEC_E719_C563, 0x01A1_AE9A_B238_0F78,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Heal,
    RepairCar,
    WantedUp,
    WantedDown,
    NextWeather,
    SpawnCar(u8),
    Armour,
    Inventory,
    AddMoney(i64),
    SavePlace(u8),
    GoPlace(u8),
}

/// La fonction de manette du jeu (rva, signature) : sert à retrouver l'image du jeu dans la mémoire de LARP.
pub fn anchor() -> (usize, &'static [u8]) {
    (PAD.rva, PAD.bytes)
}

pub static QUEUE: Mutex<Vec<Action>> = Mutex::new(Vec::new());
pub static STATUS: Mutex<String> = Mutex::new(String::new());
pub static HOOKED: AtomicBool = AtomicBool::new(false);
static PED_GLOBAL: AtomicU64 = AtomicU64::new(0);
static VEH_GLOBAL: AtomicU64 = AtomicU64::new(0);

pub fn ask(a: Action) {
    if let Ok(mut q) = QUEUE.lock() {
        if q.len() < 8 {
            q.push(a);
        }
    }
    note(if HOOKED.load(Ordering::Relaxed) { "Demandé au jeu…" } else { "Pas encore prêt : charge une partie." });
}

fn note(s: &str) {
    if let Ok(mut st) = STATUS.lock() {
        *st = s.to_string();
    }
}

pub fn status() -> String {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn matches(s: &Site) -> bool {
    let mut b = vec![0u8; s.bytes.len()];
    mem_read(image().0 + s.rva, &mut b) && b == s.bytes
}

fn rd_u64(at: usize) -> u64 {
    let mut b = [0u8; 8];
    if mem_read(at, &mut b) { u64::from_le_bytes(b) } else { 0 }
}

/// Adresse de la variable globale lue par `mov reg,[rip+disp32]` dont le disp32 est à `at` octets du site.
fn rip_global(s: &Site, disp_at: usize, next: usize) -> Option<u64> {
    let mut d = [0u8; 4];
    if !mem_read(image().0 + s.rva + disp_at, &mut d) {
        return None;
    }
    Some((image().0 + s.rva + next).wrapping_add(i32::from_le_bytes(d) as i64 as usize) as u64)
}

macro_rules! game {
    ($site:expr, fn($($a:ty),*) $(-> $r:ty)?) => {
        // SAFETY : la signature du site a été vérifiée à l'installation.
        unsafe { std::mem::transmute::<usize, extern "C" fn($($a),*) $(-> $r)?>(image().0 + $site.rva) }
    };
}

/// Relais : sauve les registres volatils, appelle `hook`, les restaure, rejoue les 7 octets pris au jeu,
/// puis saute à la suite. `ret` = adresse de la suite (début + 7).
pub fn trampoline(hook: usize, stolen: [u8; 7], ret: usize) -> Vec<u8> {
    let mut c: Vec<u8> = vec![0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53]; // push rcx,rdx,r8-r11
    c.extend([0x48, 0x81, 0xEC, 0x88, 0, 0, 0]); // sub rsp,0x88 (ombre + 6 xmm, pile alignée sur 16)
    for (i, modrm) in [0x44u8, 0x4C, 0x54, 0x5C, 0x64, 0x6C].iter().enumerate() {
        c.extend([0x0F, 0x11, *modrm, 0x24, 0x20 + 0x10 * i as u8]); // movups [rsp+..],xmmN
    }
    c.extend([0x48, 0xB8]); // mov rax, hook
    c.extend(hook.to_le_bytes());
    c.extend([0xFF, 0xD0]); // call rax
    for (i, modrm) in [0x44u8, 0x4C, 0x54, 0x5C, 0x64, 0x6C].iter().enumerate() {
        c.extend([0x0F, 0x10, *modrm, 0x24, 0x20 + 0x10 * i as u8]); // movups xmmN,[rsp+..]
    }
    c.extend([0x48, 0x81, 0xC4, 0x88, 0, 0, 0]); // add rsp,0x88
    c.extend([0x41, 0x5B, 0x41, 0x5A, 0x41, 0x59, 0x41, 0x58, 0x5A, 0x59]); // pop r11..rcx
    c.extend(stolen);
    c.extend([0xFF, 0x25, 0, 0, 0, 0]); // jmp [rip+0]
    c.extend(ret.to_le_bytes());
    c
}

/// Pose le saut sur `site` (aligné sur 16 : l'écriture de 8 octets est atomique pour les autres fils).
///
/// # Safety
/// `site` doit être le début d'une fonction dont les 7 premiers octets sont indépendants de la position.
pub unsafe fn detour(site: usize, hook: extern "C" fn()) -> Result<(), &'static str> {
    if site % 16 != 0 {
        return Err("fonction non alignée");
    }
    let mut orig = [0u8; 8];
    std::ptr::copy_nonoverlapping(site as *const u8, orig.as_mut_ptr(), 8);
    // relais à moins de 2 Go du site, pour un saut relatif de 5 octets
    let mut tramp = 0usize;
    let mut probe = (site & !0xFFFF).saturating_sub(0x10000);
    for _ in 0..20000 {
        let p = VirtualAlloc(Some(probe as *const c_void), 4096, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
        if !p.is_null() {
            tramp = p as usize;
            break;
        }
        probe = probe.saturating_sub(0x10000);
    }
    if tramp == 0 || (site as i64 - tramp as i64).unsigned_abs() > 0x7000_0000 {
        return Err("pas de mémoire proche pour le relais");
    }
    let code = trampoline(hook as usize, orig[..7].try_into().unwrap(), site + 7);
    std::ptr::copy_nonoverlapping(code.as_ptr(), tramp as *mut u8, code.len());
    let rel = (tramp as i64 - (site as i64 + 5)) as i32;
    let mut patch = [0xE9, 0, 0, 0, 0, 0x90, 0x90, orig[7]];
    patch[1..5].copy_from_slice(&rel.to_le_bytes());
    let mut old = PAGE_PROTECTION_FLAGS(0);
    VirtualProtect(site as *const c_void, 8, PAGE_EXECUTE_READWRITE, &mut old).map_err(|_| "VirtualProtect")?;
    (*(site as *const AtomicU64)).store(u64::from_le_bytes(patch), Ordering::SeqCst);
    let _ = VirtualProtect(site as *const c_void, 8, old, &mut old);
    Ok(())
}

/// `vaddss xmm1, xmm1, [+2,0 m]` dans SPAWN : le jeu lève le véhicule de 2 m, il tombait du ciel. Relevé par GhostX.
/// Remplit l'armure du personnage (ped). Relevé par GhostX.
const ARMOUR: Site = Site { name: "ARMOUR", rva: 0x0C6_5570, bytes: &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x41] };

const SPAWN_LIFT: (usize, [u8; 8]) = (0x301_1E00, [0xC5, 0xF2, 0x58, 0x0D, 0xCC, 0x7D, 0x14, 0x03]);

/// Neutralise la levée de 2 m (une fois, seulement si les octets sont bien ceux attendus). Dit ce qu'il a trouvé.
fn drop_spawn_lift() -> String {
    static DONE: Mutex<Option<String>> = Mutex::new(None);
    let Ok(mut done) = DONE.lock() else { return String::new() };
    if let Some(r) = done.as_ref() {
        return r.clone();
    }
    let at = image().0 + SPAWN_LIFT.0;
    let mut b = [0u8; 8];
    let r = if !mem_read(at, &mut b) {
        "levée : illisible".to_string()
    } else if b == [0x90; 8] {
        "levée : déjà retirée".to_string()
    } else if b != SPAWN_LIFT.1 {
        format!("levée : octets inattendus {}", b.iter().map(|x| format!("{x:02X}")).collect::<String>())
    } else {
        let mut old = PAGE_PROTECTION_FLAGS(0);
        // SAFETY : 8 octets vérifiés ci-dessus, remplacés d'un seul coup par des NOP.
        unsafe {
            if VirtualProtect(at as *const c_void, 8, PAGE_EXECUTE_READWRITE, &mut old).is_ok() {
                (*(at as *const AtomicU64)).store(u64::from_le_bytes([0x90; 8]), Ordering::SeqCst);
                let _ = VirtualProtect(at as *const c_void, 8, old, &mut old);
                "levée : retirée".to_string()
            } else {
                "levée : protection refusée".to_string()
            }
        }
    };
    *done = Some(r.clone());
    r
}

static BALANCES: Mutex<String> = Mutex::new(String::new());

/// Les soldes, relus toutes les 2 s sur le fil du jeu quand un joueur est là.
fn refresh_balances() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.try_lock() else { return };
    if last.is_some_and(|t| t.elapsed().as_secs() < 2) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let ped = rd_u64(PED_GLOBAL.load(Ordering::Relaxed) as usize) as usize;
    if ped != 0 {
        let lifted = crate::money::lift_caps(ped);
        if let Some(n) = lifted.filter(|&n| n > 0) {
            let back = crate::money::keep_balances(ped, true);
            note(&if back > 0 {
                format!("Plafonds levés ({n}) et {back} $ rendus (retirés par le jeu au chargement).")
            } else {
                format!("Plafonds levés ({n}) : poche sans limite pendant la partie, BuckMe et compte famille jusqu'à 1 500 000 $.")
            });
        } else if lifted.is_some() {
            crate::money::keep_balances(ped, false);
        }
    }
    let now = if ped == 0 { String::new() } else { crate::money::balances() };
    if let Ok(mut b) = BALANCES.lock() {
        *b = now;
    }
}

pub fn balances() -> String {
    BALANCES.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Tourne sur le fil du jeu, plusieurs fois par seconde. Ne bloque jamais et ne panique jamais.
extern "C" fn on_game_thread() {
    refresh_balances();
    crate::teleport::step(rd_u64(PED_GLOBAL.load(Ordering::Relaxed) as usize) as usize);
    let acts = match QUEUE.try_lock() {
        Ok(mut q) if !q.is_empty() => std::mem::take(&mut *q),
        _ => {
            spawn_when_loaded();
            return;
        }
    };
    for a in acts {
        run(a);
    }
    spawn_when_loaded();
}

fn ok(a: Action) -> bool {
    let s = match a {
        Action::Heal => &HEALTH,
        Action::RepairCar => &FIX,
        Action::WantedUp => &WANTED_UP,
        Action::WantedDown => &WANTED_DOWN,
        Action::NextWeather => &WEATHER,
        Action::SpawnCar(_) => {
            for s in [&SPAWN, &ARCHETYPE, &MODEL_LOADED, &REQUEST_MODEL] {
                if !matches(s) {
                    note(&format!("{} : absente de cette version du jeu", s.name));
                    return false;
                }
            }
            return true;
        }
        Action::AddMoney(_) | Action::Inventory | Action::SavePlace(_) | Action::GoPlace(_) => return true, // money vérifie ses propres fonctions
        Action::Armour => &ARMOUR,
    };
    if matches(s) {
        true
    } else {
        note(&format!("{} : absente de cette version du jeu", s.name));
        false
    }
}

fn run(a: Action) {
    if !ok(a) {
        return;
    }
    let ped = rd_u64(PED_GLOBAL.load(Ordering::Relaxed) as usize) as usize;
    match a {
        Action::Heal => {
            game!(HEALTH, fn())();
            note("Santé, armure et véhicule rétablis.");
        }
        Action::NextWeather => {
            game!(WEATHER, fn())();
            note("Météo suivante.");
        }
        Action::SpawnCar(i) => {
            let Some(&model) = CARS.get(i as usize) else { return };
            let mut l = LOADING.lock().unwrap_or_else(|e| e.into_inner());
            if l.is_some() {
                note("Un véhicule à la fois : le précédent charge encore.");
                return;
            }
            let mut id = NO_MODEL;
            // Comme la triche elle-même : seul l'identifiant rendu compte (la valeur de retour n'est pas fiable).
            game!(ARCHETYPE, fn(u64, *mut u32, u8) -> usize)(model, &mut id, 0);
            if id & NO_MODEL == NO_MODEL {
                note("Ce véhicule n'est pas disponible dans votre partie pour l'instant.");
                return;
            }
            if game!(MODEL_LOADED, fn(u32) -> u8)(id) == 0 {
                request_model(model);
            }
            *l = Some((model, id, std::time::Instant::now()));
            note("Véhicule en chargement…");
        }
        Action::WantedUp | Action::WantedDown | Action::AddMoney(_) if ped == 0 => note("Pas de joueur pour l'instant."),
        Action::AddMoney(n) => note(&crate::money::add(ped, n)),
        Action::SavePlace(_) | Action::GoPlace(_) if ped == 0 => note("Pas de joueur pour l'instant."),
        Action::SavePlace(n) => note(&crate::teleport::save(ped, n as usize)),
        Action::GoPlace(n) => note(&crate::teleport::go(n as usize)),
        Action::Armour if ped != 0 => {
            game!(ARMOUR, fn(usize))(ped);
            note("Armure remplie.");
        }
        Action::Inventory if ped != 0 => {
            let text = crate::money::inventory(ped);
            let ok = crate::commands::write_beside("leonida-inventaire.txt", &text);
            note(if ok { "Inventaire écrit dans mods\\leonida-inventaire.txt." } else { "Inventaire : écriture impossible." });
        }
        Action::Armour | Action::Inventory => note("Pas de joueur pour l'instant."),
        Action::WantedUp => {
            game!(WANTED_UP, fn(usize))(ped);
            note("Étoile de recherche ajoutée.");
        }
        Action::WantedDown => {
            game!(WANTED_DOWN, fn(usize))(ped);
            note("Étoile de recherche retirée.");
        }
        Action::RepairCar => {
            let veh = rd_u64(VEH_GLOBAL.load(Ordering::Relaxed) as usize) as usize;
            if veh == 0 {
                note("Aucun véhicule : monte dans une voiture.");
            } else {
                game!(FIX, fn(usize))(veh);
                note("Véhicule réparé.");
            }
        }
    }
}

/// Installe le point d'entrée dès que le jeu est en mémoire (réessaie jusqu'à 10 minutes).
pub fn install_when_ready() {
    std::thread::Builder::new()
        .name("leonida-menu-game".into())
        .spawn(|| {
            for _ in 0..120 {
                std::thread::sleep(std::time::Duration::from_secs(5));
                if image().0 == 0 || !matches(&PAD) {
                    continue;
                }
                let (Some(ped), Some(veh)) = (rip_global(&FIND_PED, 7, 11).filter(|_| matches(&FIND_PED)), rip_global(&VEH_READ, 3, 7).filter(|_| matches(&VEH_READ))) else {
                    crate::log("leonida-menu: variables du joueur introuvables, actions de jeu désactivées");
                    return;
                };
                PED_GLOBAL.store(ped, Ordering::Relaxed);
                VEH_GLOBAL.store(veh, Ordering::Relaxed);
                // SAFETY : signature vérifiée ; PAD commence par `push rsi; push rdi; push rbx; sub rsp,0x30`.
                match unsafe { detour(image().0 + PAD.rva, on_game_thread) } {
                    Ok(()) => {
                        HOOKED.store(true, Ordering::Relaxed);
                        crate::log("leonida-menu: actions de jeu prêtes");
                    }
                    Err(e) => crate::log(&format!("leonida-menu: actions de jeu désactivées ({e})")),
                }
                return;
            }
        })
        .ok();
}

fn request_model(model: u64) {
    let mut args = [model, 0];
    let mut results = [0u64; 4];
    let mut ctx = CallContext { args: args.as_mut_ptr(), results: results.as_mut_ptr(), arg_cells: 2, result_cells: 0, rest: [0; 16] };
    game!(REQUEST_MODEL, fn(*mut CallContext))(&mut ctx);
}

/// Le véhicule demandé arrive dès que son modèle est chargé (15 s au plus).
fn spawn_when_loaded() {
    let Ok(mut l) = LOADING.try_lock() else { return };
    let Some((model, id, since)) = *l else { return };
    if game!(MODEL_LOADED, fn(u32) -> u8)(id) != 0 {
        *l = None;
        let lift = drop_spawn_lift();
        game!(SPAWN, fn(u64))(model);
        note(&format!("Véhicule demandé : il arrive à côté de toi ({lift})."));
    } else if since.elapsed().as_secs() >= 15 {
        *l = None;
        note("Le jeu n'a pas chargé ce véhicule en 15 s : réessaie, ou choisis-en un autre.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static RAN: AtomicU32 = AtomicU32::new(0);
    extern "C" fn count() {
        RAN.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn detoured_function_runs_hook_then_itself_and_keeps_its_argument() {
        // prologue du jeu (7 octets) puis : add rsp,0x30; pop rbx; pop rdi; pop rsi; mov eax,ecx; add eax,1; ret
        let body: [u8; 20] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x83, 0xC4, 0x30, 0x5B, 0x5F, 0x5E, 0x89, 0xC8, 0x83, 0xC0, 0x01, 0xC3];
        let f = unsafe { VirtualAlloc(None, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(f, 0);
        unsafe { std::ptr::copy_nonoverlapping(body.as_ptr(), f as *mut u8, body.len()) };
        let call: extern "C" fn(u32) -> u32 = unsafe { std::mem::transmute(f) };
        assert_eq!(call(41), 42);
        unsafe { detour(f, count) }.expect("detour");
        assert_eq!(call(41), 42, "le premier argument survit au relais");
        assert_eq!(call(1), 2);
        assert_eq!(RAN.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn unaligned_site_is_refused() {
        assert!(unsafe { detour(0x1001, count) }.is_err());
    }

    #[test]
    fn trampoline_ends_with_a_jump_to_the_continuation() {
        let t = trampoline(0x1122_3344_5566_7788, [1, 2, 3, 4, 5, 6, 7], 0xAABB_CCDD_EEFF_0011);
        assert_eq!(&t[t.len() - 14..t.len() - 8], &[0xFF, 0x25, 0, 0, 0, 0]);
        assert_eq!(&t[t.len() - 8..], &0xAABB_CCDD_EEFF_0011usize.to_le_bytes());
    }
}
