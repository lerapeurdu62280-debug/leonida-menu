//! L'argent du personnage. Le jeu n'a pas de triche d'argent : son argent liquide est un objet d'inventaire
//! (définition `currency_cash`) rangé dans la poche du personnage (20 000 $ au plus) ; le reste va dans le coffre
//! de la maison. On passe par la fonction du jeu qui applique un « enregistrement » d'inventaire, celle qu'utilise
//! le ramassage de l'argent de la boîte aux lettres : le changement est annoncé au jeu comme un vrai gain.
//! Disposition de l'inventaire et de l'enregistrement (0xE0 octets) relevée par le trainer GPL d'edupode
//! (github.com/edupode/Xbox-game-trainer) ; ce code-ci est écrit de zéro.
use crate::{image, mem_read};
use std::sync::atomic::{AtomicU64, Ordering};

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
const STASH: u32 = 0xF03A_F3B9;
const CASH_SLOT: u32 = 0xF824_8DC6;
pub const POCKET_MAX: i64 = 20_000;
const STASH_MAX: i64 = 50_000_000;
const ENTITY_ID: usize = 0x9C;

fn matches(s: &Site) -> bool {
    let mut b = vec![0u8; s.bytes.len()];
    mem_read(image().0 + s.rva, &mut b) && b == s.bytes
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

static NEXT_ID: AtomicU64 = AtomicU64::new(0x4C45_4F00_0000_0001); // « LEO » : nos identifiants à nous

/// Crée un objet argent dans un contenant qui n'en a pas encore.
fn create_cash(map: usize, inv: usize, all: &[usize], container: usize, amount: i64) -> bool {
    let (Some(c0), Some(c1)) = (u64_at(container + 0x20), id_of(container)) else { return false };
    let id1 = loop {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if !all.iter().any(|&n| id_of(n) == Some(id)) {
            break id;
        }
    };
    let mut r = Record([0; 0xE0]);
    r.put(0x00, &0x8000_0000_0000_0000u64.to_le_bytes());
    r.put(0x08, &id1.to_le_bytes());
    r.put(0x10, &c0.to_le_bytes());
    r.put(0x18, &c1.to_le_bytes());
    r.put(0x20, &(amount as u64).to_le_bytes());
    r.put(0x28, &0x3A_FFF4_417Fu64.to_le_bytes());
    r.put(0x30, &0xDFAD_CFB3_FFFF_FFFFu64.to_le_bytes());
    r.put(0x38, &CASH.to_le_bytes());
    r.put(0x3C, &CASH_SLOT.to_le_bytes());
    r.put(0x40, &0x0100_0001_5643_5452u64.to_le_bytes());
    r.put(0x68 + 0x28, &0x3A_FFF4_417Fu64.to_le_bytes());
    r.put(0x68 + 0x30, &0xFFFF_FFFFu64.to_le_bytes());
    r.put(0x68 + 0x38, &0xA121_2100_0000_0000u64.to_le_bytes());
    r.put(0x68 + 0x40, &0x0100_0001_A121_2100u64.to_le_bytes());
    r.put(0xD0, &0x9_0000_0001u64.to_le_bytes());
    apply(map, inv, &mut r)
}

/// Comment répartir `amount` : la poche jusqu'à 20 000 $, le reste au coffre (s'il existe).
pub fn split(amount: i64, in_pocket: i64, has_stash: bool) -> (i64, i64) {
    let p = if has_stash { amount.min((POCKET_MAX - in_pocket).max(0)) } else { amount };
    (p, amount - p)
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
    let stash = all.iter().copied().find(|&n| def_of(n) == Some(STASH));
    let cash_in = |c: usize| all.iter().copied().find(|&n| def_of(n) == Some(CASH) && ptr_at(n + 0x30).and_then(id_of) == id_of(c));
    let in_pocket = cash_in(pocket).map_or(0, amount_of);
    let (to_pocket, to_stash) = split(amount, in_pocket, stash.is_some());
    let mut ok = true;
    let mut put = |c: usize, delta: i64, max: i64| {
        if delta <= 0 {
            return;
        }
        ok &= match cash_in(c) {
            Some(item) => set_amount(map, inv, item, (amount_of(item) + delta).min(max)),
            None => create_cash(map, inv, &all, c, delta.min(max)),
        };
    };
    put(pocket, to_pocket, if stash.is_some() { POCKET_MAX } else { STASH_MAX });
    if let Some(s) = stash {
        put(s, to_stash, STASH_MAX);
    }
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
    match (ok, to_stash > 0) {
        (false, _) => "Argent : le jeu a refusé l'ajout.".into(),
        (true, true) => format!("+{} $ : {} en poche, {} au coffre. À dépenser dans la partie : le jeu ne le garde pas à la sauvegarde.", fmt(amount), fmt(to_pocket), fmt(to_stash)),
        (true, false) => format!("+{} $ en poche. À dépenser dans la partie : le jeu ne le garde pas à la sauvegarde.", fmt(amount)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repartition() {
        assert_eq!(split(10_000, 5_000, true), (10_000, 0));
        assert_eq!(split(100_000, 5_000, true), (15_000, 85_000));
        assert_eq!(split(100_000, 25_000, true), (0, 100_000));
        assert_eq!(split(100_000, 5_000, false), (100_000, 0));
    }
}
