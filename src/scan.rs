//! Scanner de valeurs façon « table de recherche » : trouve où le jeu stocke l'argent, la vie, les munitions,
//! puis écrit ou fige la valeur. Le jeu change d'adresses à chaque lancement : on cherche à chaque partie.
//! Ne lit que par le moteur (`mem_read` / `mem_write`) : une page illisible est simplement sautée.
//! Les recherches tournent hors verrou (fil de l'overlay) pour ne jamais ralentir le jeu.
use crate::{image, mem_read, mem_write};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Kind {
    #[default]
    Int, // entier 32 bits (argent, munitions)
    Float, // décimal 32 bits (vie, armure)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Filter {
    Exact,
    Changed,
    Unchanged,
    Up,
    Down,
}

pub const FILTERS: [(Filter, &str); 5] = [
    (Filter::Exact, "VALEUR EXACTE"),
    (Filter::Changed, "A CHANGÉ"),
    (Filter::Unchanged, "INCHANGÉE"),
    (Filter::Up, "PLUS HAUTE"),
    (Filter::Down, "PLUS BASSE"),
];

pub type Hit = (usize, [u8; 4]);

#[derive(Default)]
pub struct Scanner {
    pub kind: Kind,
    pub filter: usize,
    pub searched: bool,
    pub hits: Vec<Hit>,
    pub frozen: Vec<Hit>,
    pub input: String,
    pub msg: String,
}

const MAX_HITS: usize = 2_000_000;
const MAX_FROZEN: usize = 8;

pub fn parse(kind: Kind, s: &str) -> Option<[u8; 4]> {
    match kind {
        Kind::Int => s.trim().parse::<i32>().ok().map(|v| v.to_le_bytes()),
        Kind::Float => s.trim().replace(',', ".").parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.to_le_bytes()),
    }
}

fn as_f(kind: Kind, b: [u8; 4]) -> f64 {
    match kind {
        Kind::Int => i32::from_le_bytes(b) as f64,
        Kind::Float => f32::from_le_bytes(b) as f64,
    }
}

fn keeps(kind: Kind, f: Filter, old: [u8; 4], new: [u8; 4], want: Option<[u8; 4]>) -> bool {
    match f {
        Filter::Exact => Some(new) == want,
        Filter::Changed => new != old,
        Filter::Unchanged => new == old,
        Filter::Up => as_f(kind, new) > as_f(kind, old),
        Filter::Down => as_f(kind, new) < as_f(kind, old),
    }
}

/// Zones de mémoire inscriptibles du processus (tas, piles, données de l'exécutable) : là où vivent
/// l'argent, la vie, les munitions. Exclut les zones gardées ou « write-combined » (tampons GPU).
pub fn regions() -> Vec<(usize, usize)> {
    use std::ffi::c_void;
    use windows::Win32::System::Memory::*;
    let mut out = Vec::new();
    let mut addr = 0usize;
    unsafe {
        loop {
            let mut m = MEMORY_BASIC_INFORMATION::default();
            if VirtualQuery(Some(addr as *const c_void), &mut m, size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
                break;
            }
            let (base, len) = (m.BaseAddress as usize, m.RegionSize);
            let rw = PAGE_READWRITE.0 | PAGE_WRITECOPY.0 | PAGE_EXECUTE_READWRITE.0;
            let bad = PAGE_GUARD.0 | PAGE_NOCACHE.0 | PAGE_WRITECOMBINE.0 | PAGE_NOACCESS.0;
            if m.State == MEM_COMMIT && m.Protect.0 & rw != 0 && m.Protect.0 & bad == 0 {
                out.push((base, len));
            }
            match base.checked_add(len) {
                Some(next) if next > addr => addr = next,
                _ => break,
            }
        }
    }
    out
}

/// Première recherche : toutes les zones inscriptibles, pas de 4 octets.
pub fn first(want: [u8; 4]) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut buf = vec![0u8; 1 << 20];
    for (base, len) in regions() {
        let mut at = base;
        while at < base + len && hits.len() < MAX_HITS {
            let n = buf.len().min(base + len - at);
            if mem_read(at, &mut buf[..n]) {
                for off in (0..n.saturating_sub(3)).step_by(4) {
                    if buf[off..off + 4] == want {
                        hits.push((at + off, want));
                    }
                }
            }
            at += n;
        }
    }
    hits
}

/// Affine : garde les endroits dont la valeur actuelle répond au filtre (comparée à la dernière vue).
pub fn next(kind: Kind, f: Filter, want: Option<[u8; 4]>, hits: &[Hit]) -> Vec<Hit> {
    let mut kept = Vec::with_capacity(hits.len() / 4);
    let mut b = [0u8; 4];
    for (at, old) in hits {
        if mem_read(*at, &mut b) && keeps(kind, f, *old, b, want) {
            kept.push((*at, b));
        }
    }
    kept
}

impl Scanner {
    pub fn want(&self) -> Option<[u8; 4]> {
        parse(self.kind, &self.input)
    }

    /// Écrit la valeur saisie à l'endroit `i`.
    pub fn set(&mut self, i: usize) {
        let (Some((at, _)), Some(v)) = (self.hits.get(i).copied(), self.want()) else {
            self.msg = "TAPE UNE VALEUR D'ABORD".into();
            return;
        };
        self.msg = if mem_write(at, &v) { "ÉCRIT" } else { "ÉCRITURE IMPOSSIBLE" }.into();
    }

    /// Fige (ou dégèle) l'endroit `i` à la valeur saisie, sinon à sa valeur actuelle.
    pub fn freeze(&mut self, i: usize) {
        let Some((at, _)) = self.hits.get(i).copied() else { return };
        if let Some(p) = self.frozen.iter().position(|(a, _)| *a == at) {
            self.frozen.remove(p);
            self.msg = "DÉGELÉ".into();
            return;
        }
        let mut cur = [0u8; 4];
        let v = self.want().or_else(|| mem_read(at, &mut cur).then_some(cur));
        match v {
            Some(v) if self.frozen.len() < MAX_FROZEN => {
                self.frozen.push((at, v));
                self.msg = "FIGÉ".into();
            }
            _ => self.msg = "8 VALEURS FIGÉES AU MAXIMUM".into(),
        }
    }

    pub fn freeze_tick(&self) {
        for (at, v) in &self.frozen {
            mem_write(*at, v);
        }
    }

    pub fn is_frozen(&self, at: usize) -> bool {
        self.frozen.iter().any(|(a, _)| *a == at)
    }

    pub fn show(&self, h: Hit) -> String {
        let v = match self.kind {
            Kind::Float => format!("{:.2}", f32::from_le_bytes(h.1)),
            Kind::Int => format!("{}", i32::from_le_bytes(h.1)),
        };
        let (base, size) = image();
        if h.0 >= base && h.0 < base + size { format!("{v}   exe +{:X}", h.0 - base) } else { format!("{v}   0x{:X}", h.0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_cover_a_heap_value() {
        let v = vec![0x1234_5678u32; 64];
        let a = v.as_ptr() as usize;
        assert!(regions().iter().any(|(b, l)| a >= *b && a < b + l));
    }

    #[test]
    fn parse_int_and_float() {
        assert_eq!(parse(Kind::Int, " 1500 "), Some(1500i32.to_le_bytes()));
        assert_eq!(parse(Kind::Float, "98,5"), Some(98.5f32.to_le_bytes()));
        assert_eq!(parse(Kind::Int, "abc"), None);
        assert_eq!(parse(Kind::Float, "nan"), None);
    }

    #[test]
    fn filters_compare_against_last_seen() {
        let (a, b) = (100i32.to_le_bytes(), 90i32.to_le_bytes());
        assert!(keeps(Kind::Int, Filter::Down, a, b, None));
        assert!(!keeps(Kind::Int, Filter::Up, a, b, None));
        assert!(keeps(Kind::Int, Filter::Changed, a, b, None));
        assert!(keeps(Kind::Int, Filter::Unchanged, a, a, None));
        assert!(keeps(Kind::Int, Filter::Exact, a, b, Some(b)));
        let f = (1.5f32.to_le_bytes(), 2.5f32.to_le_bytes());
        assert!(keeps(Kind::Float, Filter::Up, f.0, f.1, None));
    }
}
