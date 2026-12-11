//! L'argent du personnage. Le jeu n'a pas de triche d'argent : son argent liquide est un objet d'inventaire
//! (définition `currency_cash`) rangé dans la poche du personnage (20 000 $ au plus) ; le reste va dans le coffre
//! de la maison. On passe par la fonction du jeu qui applique un « enregistrement » d'inventaire, celle qu'utilise
//! le ramassage de l'argent de la boîte aux lettres : le changement est annoncé au jeu comme un vrai gain.
//! Disposition de l'inventaire et de l'enregistrement (0xE0 octets) relevée par le trainer GPL d'edupode
//! (github.com/edupode/Xbox-game-trainer) ; ce code-ci est écrit de zéro.
use crate::{image, mem_read};

struct Site {
    rva: usize,
    bytes: &'static [u8],
}

/// (identifiant d'entité) -> inventaire.
const INVENTORY_GET: Site = Site { rva: 0x050A_B0D0, bytes: &[0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x09, 0x48, 0x8B] };
/// (carte des objets, inventaire, &clé u32, enregistrement) -> accepté.
const APPLY_RECORD: Site = Site { rva: 0x00CE_E0B0, bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x48, 0x48, 0x8D, 0xB1, 0x90, 0x00, 0x00, 0x00] };

const CASH: u32 = 0x7C40_7083;
const POCKET: u32 = 0xED7F_9A66;
/// Réserve de la maison (même emplacement de plafond que la poche, relevé avec elle).
const STASH: u32 = 0xF03A_F3B9;
pub const POCKET_MAX: i64 = 20_000;
const ENTITY_ID: usize = 0x9C;

fn matches(s: &Site) -> bool {
    let mut b = vec![0u8; s.bytes.len()];
    mem_read(image().0 + s.rva, &mut b) && b == s.bytes
}

/// Soldes lus par le jeu lui-même (sans argument) : poche, banque (BuckMe + épargne), coffre. Adresses relevées par
/// KillianG / Kerosene (MIT) et GhostX.
const GET_CASH: Site = Site { rva: 0x00B7_C9E0, bytes: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x4D] };
const GET_BANK: Site = Site { rva: 0x00B7_C910, bytes: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x1D] };
const GET_STASH: Site = Site { rva: 0x00B7_C990, bytes: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x9D] };

/// « comptes=poche;banque;coffre » pour le lanceur, ou vide si le jeu n'est pas prêt. Sur le fil du jeu, joueur chargé.
pub fn balances() -> String {
    let get = |s: &Site| {
        // SAFETY : prologue vérifié juste avant ; fonction sans argument du jeu.
        matches(s).then(|| unsafe { std::mem::transmute::<usize, extern "C" fn() -> i64>(image().0 + s.rva) }())
    };
    match (get(&GET_CASH), get(&GET_BANK), get(&GET_STASH)) {
        (Some(c), Some(b), Some(s)) => format!("comptes={c};{b};{s}"),
        _ => String::new(),
    }
}

/// Noms connus des objets d'inventaire (joaat du nom), pour lire l'état du compte.
const NAMES: [(u32, &str); 6] = [
    (CASH, "currency_cash"),
    (0x33D9_3B8C, "bank_checking"),
    (0x3CC1_25DE, "bank_savings"),
    (0xB26A_D4A1, "bank_frozen"),
    (POCKET, "poche"),
    (0x2CD6_158B, "account_frozen"),
];

/// Tout l'inventaire du joueur, une ligne par objet : définition, nom connu, quantité, définition du contenant.
/// Les objets de l'inventaire du joueur, ou None si le jeu n'est pas prêt.
fn player_nodes(ped: usize) -> Option<Vec<usize>> {
    player_inv(ped).map(|(_, _, n)| n)
}

/// (table, inventaire, objets) du joueur.
fn player_inv(ped: usize) -> Option<(usize, usize, Vec<usize>)> {
    let id = u32_at(ped + ENTITY_ID)?;
    if !matches(&INVENTORY_GET) {
        return None;
    }
    // SAFETY : signature vérifiée ci-dessus.
    let get = unsafe { std::mem::transmute::<usize, extern "C" fn(u32) -> usize>(image().0 + INVENTORY_GET.rva) };
    let inv = get(id);
    let map = (inv != 0).then(|| ptr_at(inv + 0x10)).flatten()?;
    Some((map, inv, nodes(map)))
}

/// Comptes gardés d'une partie à l'autre : (contenant, plafond d'origine que le jeu impose au chargement).
const KEPT: [(u32, i64); 4] = [(POCKET, POCKET_MAX), (0x2645_7C8E, 15_000), (0xCFEF_DCF1, 5_000), (STASH, 20_000)];
const KEPT_FILE: &str = "leonida-argent.txt";

/// « contenant=montant » par ligne -> montant pour ce contenant.
fn kept_amount(text: &str, box_def: u32) -> Option<i64> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (u32::from_str_radix(k.trim(), 16).ok()? == box_def).then(|| v.trim().parse().ok()).flatten()
    })
}

/// Le jeu ramène chaque compte à son plafond d'origine au chargement, avant que le mod le relève : juste après la
/// levée, remet le montant noté pendant la partie précédente aux comptes retrouvés pile au plafond. Ensuite note
/// les montants (appelé toutes les 2 s). Renvoie ce qui a été rendu, en $.
pub fn keep_balances(ped: usize, just_lifted: bool) -> i64 {
    let Some((map, inv, all)) = player_inv(ped) else { return 0 };
    let saved = if just_lifted { crate::commands::read_beside(KEPT_FILE).unwrap_or_default() } else { String::new() };
    let mut given = 0;
    let mut now = String::new();
    for (box_def, stock) in KEPT {
        let Some(item) = all.iter().copied().find(|&n| def_of(n) == Some(CASH) && ptr_at(n + 0x30).and_then(def_of) == Some(box_def)) else { continue };
        let mut have = amount_of(item);
        if let Some(want) = kept_amount(&saved, box_def).filter(|&w| have == stock && w > have && w <= BUCKME_MAX.max(10_000_000)) {
            if set_amount(map, inv, item, want) {
                given += want - have;
                have = want;
            }
        }
        now += &format!("{box_def:08X}={have}\n");
    }
    if !now.is_empty() && !just_lifted || given > 0 {
        let _ = crate::commands::write_beside(KEPT_FILE, &now);
    }
    given
}

static LIFTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const SLOT_POCKET: u32 = 0xF824_8DC6;
const LIFTED_MAX: i64 = 0x7FFF_FFFF;
/// Boîte BuckMe du palier 1 (15 000 $) : son emplacement dans la même table. Relevé par save-garage (faits seulement).
const SLOT_BUCKME_1: u32 = 0x0068_54CF;
/// Palier le plus haut du jeu ; au-delà de i32::MAX BuckMe affiche un objectif négatif et se bloque (menyoo-dx12).
const BUCKME_MAX: i64 = 1_500_000;
/// Boîtes des comptes BuckMe : courant palier 1, puis compte famille (relevé dans l'inventaire du joueur).
const BANK_BOXES: [u32; 2] = [0x2645_7C8E, 0xCFEF_DCF1];
static TABLE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Plafond actuel de la poche (relevé une fois les plafonds levés).
pub fn pocket_max() -> i64 {
    if LIFTED.load(std::sync::atomic::Ordering::Relaxed) { 10_000_000 } else { POCKET_MAX }
}

/// Lève les plafonds de 20 000 $ (poche, réserve) dans la table des emplacements de la définition du liquide :
/// entrées de 16 octets {i64 max, u32 emplacement}. Méthode : « worldsmith by worldsmithh » (WorldSmithTrainerVI).
/// La table est retrouvée depuis la définition (pas d'adresse fixe) : celle qui contient l'emplacement poche à 20 000.
pub fn lift_caps(ped: usize) -> Option<usize> {
    if LIFTED.load(std::sync::atomic::Ordering::Relaxed) {
        return Some(0);
    }
    let nodes = player_nodes(ped)?;
    let def = nodes.iter().copied().find(|&n| def_of(n) == Some(CASH)).and_then(|n| ptr_at(n + 0x38))?;
    for off in (0..0x400).step_by(8) {
        let Some(table) = ptr_at(def + off) else { continue };
        let mut b = [0u8; 64 * 16];
        if !mem_read(table, &mut b) {
            continue;
        }
        let entry = |e: &[u8]| (i64::from_le_bytes(e[..8].try_into().unwrap()), u32::from_le_bytes(e[8..12].try_into().unwrap()));
        if !b.chunks_exact(16).any(|e| entry(e) == (POCKET_MAX, SLOT_POCKET)) {
            continue;
        }
        let mut n = 0;
        for (i, e) in b.chunks_exact(16).enumerate() {
            let new = match entry(e) {
                (POCKET_MAX, _) => LIFTED_MAX,
                (15_000, SLOT_BUCKME_1) => BUCKME_MAX,
                // Deux boîtes à 5 000 $ (dont le compte famille sous le compte courant), lequel est lequel : pas encore relevé.
                (5_000, 0x5A70_9045 | 0x937A_1270) => BUCKME_MAX,
                _ => continue,
            };
            // SAFETY : entrée lue juste avant dans une table du tas du jeu (données inscriptibles).
            unsafe { ((table + i * 16) as *mut i64).write_unaligned(new) };
            n += 1;
        }
        TABLE.store(table, std::sync::atomic::Ordering::Relaxed);
        LIFTED.store(true, std::sync::atomic::Ordering::Relaxed);
        return Some(n);
    }
    None
}

pub fn inventory(ped: usize) -> String {
    let Some(all) = player_nodes(ped) else { return "inventaire introuvable\n".into() };
    let mut out = String::new();
    let table = TABLE.load(std::sync::atomic::Ordering::Relaxed);
    let mut b = [0u8; 64 * 16];
    if table != 0 && mem_read(table, &mut b) {
        out += "table des plafonds du liquide (max emplacement)\n";
        for e in b.chunks_exact(16) {
            let (max, slot) = (i64::from_le_bytes(e[..8].try_into().unwrap()), u32::from_le_bytes(e[8..12].try_into().unwrap()));
            if slot == 0 && max == 0 {
                break;
            }
            out += &format!("{max} {slot:08X}\n");
        }
    }
    out += "definition nom quantite contenant\n";
    for n in all {
        let d = def_of(n).unwrap_or(0);
        let name = NAMES.iter().find(|(h, _)| *h == d).map_or("-", |(_, s)| s);
        let parent = ptr_at(n + 0x30).and_then(def_of).unwrap_or(0);
        out += &format!("{d:08X} {name} {} {parent:08X}\n", amount_of(n));
    }
    out
}

/// Les deux fonctions du jeu sont là (même version que celle étudiée).
pub fn available() -> bool {
    matches(&INVENTORY_GET) && matches(&APPLY_RECORD)
}

fn u64_at(at: usize) -> Option<u64> {
    let mut b = [0u8; 8];
    mem_read(at, &mut b).then(|| u64::from_le_bytes(b))
}
fn u32_at(at: usize) -> Option<u32> {
    let mut b = [0u8; 4];
    mem_read(at, &mut b).then(|| u32::from_le_bytes(b))
}
fn ptr_at(at: usize) -> Option<usize> {
    u64_at(at).map(|p| p as usize).filter(|&p| (0x1_0000..0x7FFF_FFFF_0000).contains(&p) && p & 7 == 0)
}

/// Les nœuds (objets et contenants) de la carte d'inventaire : groupes de 400 octets, 16 cases chacun.
fn nodes(map: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let (Some(n), Some(groups)) = (u32_at(map + 0x60), ptr_at(map + 0x68)) else { return out };
    if !(1..=4096).contains(&n) {
        return out;
    }
    let mut g = [0u8; 400];
    for gi in 0..n as usize {
        if !mem_read(groups + gi * 400, &mut g) {
            continue;
        }
        for j in 0..16 {
            if g[j] < 0x80 {
                let at = 16 + j * 24 + 16;
                let node = u64::from_le_bytes(g[at..at + 8].try_into().unwrap()) as usize;
                if (0x1_0000..0x7FFF_FFFF_0000).contains(&node) && node & 7 == 0 {
                    out.push(node);
                }
            }
        }
    }
    out
}

fn def_of(node: usize) -> Option<u32> {
    ptr_at(node + 0x38).and_then(|d| u32_at(d + 0x08))
}
fn id_of(node: usize) -> Option<u64> {
    u64_at(node + 0x28)
}
fn amount_of(node: usize) -> i64 {
    u64_at(node + 0x18).unwrap_or(0) as i64
}

/// Un enregistrement de 0xE0 octets : la moitié « après » à 0, la moitié « avant » à 0x68.
struct Record([u8; 0xE0]);
impl Record {
    fn put(&mut self, at: usize, b: &[u8]) {
        self.0[at..at + b.len()].copy_from_slice(b);
    }
}

fn apply(map: usize, inv: usize, r: &mut Record) -> bool {
    let key = 0u32;
    // SAFETY : signature vérifiée par `available()` juste avant ; appelé sur le fil du jeu.
    let f = unsafe { std::mem::transmute::<usize, extern "C" fn(usize, usize, *const u32, *mut u8) -> bool>(image().0 + APPLY_RECORD.rva) };
    f(map, inv, &key, r.0.as_mut_ptr())
}

/// Change la quantité d'un objet déjà présent.
fn set_amount(map: usize, inv: usize, item: usize, new: i64) -> bool {
    let (Some(container), Some(def)) = (ptr_at(item + 0x30), ptr_at(item + 0x38)) else { return false };
    let (Some(id0), Some(id1), Some(c0), Some(c1)) = (u64_at(item + 0x20), u64_at(item + 0x28), u64_at(container + 0x20), u64_at(container + 0x28)) else { return false };
    let (Some(hash), Some(slot)) = (u32_at(def + 0x08), u32_at(item + 0x40)) else { return false };
    let old = amount_of(item) as u64;
    let mut r = Record([0; 0xE0]);
    for (half, qty) in [(0usize, new as u64), (0x68, old)] {
        r.put(half, &id0.to_le_bytes());
        r.put(half + 0x08, &id1.to_le_bytes());
        r.put(half + 0x10, &c0.to_le_bytes());
        r.put(half + 0x18, &c1.to_le_bytes());
        r.put(half + 0x20, &qty.to_le_bytes());
        r.put(half + 0x28, &0x3A_FFF4_417Fu64.to_le_bytes());
        r.put(half + 0x30, &0xDFAD_CFB3_FFFF_FFFFu64.to_le_bytes());
        r.put(half + 0x38, &hash.to_le_bytes());
        r.put(half + 0x3C, &slot.to_le_bytes());
        r.put(half + 0x40, &0x0200_0001_0000_0000u64.to_le_bytes());
        r.put(half + 0x60, &(def as u64).to_le_bytes());
    }
    r.put(0xD0, &0x9_0000_0001u64.to_le_bytes());
    apply(map, inv, &mut r)
}

/// Ce qu'on peut ajouter à la poche (plafond du jeu : 20 000 $).
/// Variation possible de la poche : ajout borné au plafond, retrait qui y laisse au moins 1 $ (la pile doit rester).
pub fn room(amount: i64, in_pocket: i64) -> i64 {
    if amount < 0 {
        return amount.max(1 - in_pocket).min(0);
    }
    amount.clamp(0, (pocket_max() - in_pocket).max(0))
}

/// Ajoute `amount` dollars au personnage. À appeler sur le fil du jeu. Renvoie le message pour le lanceur.
pub fn add(ped: usize, amount: i64) -> String {
    if !available() {
        return "Argent : absent de cette version du jeu.".into();
    }
    let Some(id) = u32_at(ped + ENTITY_ID) else { return "Argent : pas de joueur pour l'instant.".into() };
    // SAFETY : signature vérifiée ci-dessus.
    let get = unsafe { std::mem::transmute::<usize, extern "C" fn(u32) -> usize>(image().0 + INVENTORY_GET.rva) };
    let inv = get(id);
    let Some(map) = (inv != 0).then(|| ptr_at(inv + 0x10)).flatten() else { return "Argent : inventaire introuvable, chargez votre partie.".into() };
    let all = nodes(map);
    let root = ptr_at(inv + 0x70).unwrap_or(0);
    let under_root = |mut n: usize| {
        for _ in 0..8 {
            match ptr_at(n + 0x30) {
                Some(p) if p == root => return true,
                Some(p) => n = p,
                None => return false,
            }
        }
        false
    };
    let Some(&pocket) = all.iter().find(|&&n| def_of(n) == Some(POCKET) && under_root(n)) else {
        return "Argent : partie pas encore chargée, réessayez dans un instant.".into();
    };
    // Seule la pile de billets déjà en poche est modifiée : une pile inventée (coffre de la maison) se voit mais
    // bloque retraits et virements, car le registre du compte ne la connaît pas.
    let Some(item) = all.iter().copied().find(|&n| def_of(n) == Some(CASH) && ptr_at(n + 0x30).and_then(id_of) == id_of(pocket)) else {
        // Poche vide : le jeu a retiré la pile. On crédite une pile bancaire que le jeu a créée lui-même (compte
        // courant, sinon compte famille), jamais une pile inventée ; un retrait au distributeur recrée la poche.
        let bank = all.iter().copied().find(|&n| {
            def_of(n) == Some(CASH) && ptr_at(n + 0x30).and_then(def_of).is_some_and(|d| BANK_BOXES.contains(&d))
        });
        let Some(bank) = bank.filter(|_| amount > 0 && LIFTED.load(std::sync::atomic::Ordering::Relaxed)) else {
            return "Argent : ayez au moins 1 $ en poche (ramassez ou retirez un billet), puis réessayez.".into();
        };
        let have = amount_of(bank);
        let add = amount.min((BUCKME_MAX - have).max(0));
        return if add > 0 && set_amount(map, inv, bank, have + add) {
            format!("Poche vide : +{add} $ sur le compte en banque. Retirez-les au distributeur ou à la banque.")
        } else {
            "Argent : poche vide et compte en banque plein ; retirez un billet, puis réessayez.".into()
        };
    };
    let have = amount_of(item);
    let add = room(amount, have);
    if add == 0 {
        return if amount < 0 { "Argent : la poche est déjà au minimum.".into() } else { format!("Argent : la poche est pleine ({} $ au plus).", pocket_max()) };
    }
    let ok = set_amount(map, inv, item, have + add);
    let fmt = |v: i64| {
        let s = v.to_string();
        let mut o = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                o.push(' ');
            }
            o.push(c);
        }
        o
    };
    if ok {
        if add < 0 {
            format!("{} $ retirés de la poche : de la place pour la réserve.", fmt(add))
        } else {
            format!("+{} $ en poche. À dépenser dans la partie : le jeu ne le garde pas à la sauvegarde.", fmt(add))
        }
    } else {
        "Argent : le jeu a refusé l'ajout.".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn montants_notes() {
        let t = "ED7F9A66=35000\nCFEFDCF1=52293\n";
        assert_eq!(kept_amount(t, 0xCFEF_DCF1), Some(52293));
        assert_eq!(kept_amount(t, 0x2645_7C8E), None);
    }

    #[test]
    fn plafond_poche() {
        assert_eq!(room(10_000, 5_000), 10_000);
        assert_eq!(room(100_000, 5_000), 15_000);
        assert_eq!(room(100_000, 25_000), 0);
        assert_eq!(room(-5, 0), 0);
        assert_eq!(room(-5000, 20000), -5000);
        assert_eq!(room(-5000, 300), -299);
    }
}
