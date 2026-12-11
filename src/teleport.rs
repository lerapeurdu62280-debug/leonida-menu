//! Téléportation vers des lieux notés par le joueur (6 emplacements, fichier mods\leonida-lieux.txt).
//! Comme GhostX : la position du personnage (ou de son véhicule) est réécrite pendant quelques images.

use crate::{image, mem_read};
use std::sync::Mutex;

const POS: usize = 0x70; // position monde d'une entité (GhostX)
const CURRENT_VEHICLE: usize = 0x0AB7_60C8; // véhicule du joueur, 0 à pied (GhostX)
const HOLD_FRAMES: u32 = 20;
pub const SLOTS: usize = 6;
const FILE: &str = "leonida-lieux.txt";

static WARP: Mutex<Option<([f32; 3], u32)>> = Mutex::new(None);

fn read_pos(ent: usize) -> Option<[f32; 3]> {
    let mut b = [0u8; 12];
    mem_read(ent + POS, &mut b).then(|| [0, 4, 8].map(|i| f32::from_le_bytes(b[i..i + 4].try_into().unwrap())))
}

fn vehicle() -> usize {
    let mut b = [0u8; 8];
    if !mem_read(image().0 + CURRENT_VEHICLE, &mut b) {
        return 0;
    }
    let v = u64::from_le_bytes(b) as usize;
    if v > 0x10000 && read_pos(v).is_some() { v } else { 0 }
}

fn write_pos(ent: usize, to: [f32; 3]) {
    if ent != 0 && read_pos(ent).is_some() {
        // SAFETY : position lisible juste avant, dans l'entité vivante du jeu.
        unsafe { std::ptr::copy_nonoverlapping(to.as_ptr().cast::<u8>(), (ent + POS) as *mut u8, 12) };
    }
}

/// À chaque image du jeu : tient le joueur à destination le temps que le décor se charge.
pub fn step(ped: usize) {
    let Ok(mut w) = WARP.try_lock() else { return };
    let Some((to, left)) = w.as_mut() else { return };
    if ped != 0 {
        let v = vehicle();
        write_pos(if v != 0 { v } else { ped }, *to);
    }
    *left -= 1;
    if *left == 0 || ped == 0 {
        *w = None;
    }
}

/// « n=x;y;z » par ligne.
fn parse_slots(text: &str) -> [Option<[f32; 3]>; SLOTS] {
    let mut out = [None; SLOTS];
    for l in text.lines() {
        let Some((n, v)) = l.split_once('=') else { continue };
        let Ok(n) = n.trim().parse::<usize>() else { continue };
        let c: Vec<f32> = v.split(';').filter_map(|x| x.trim().parse().ok()).collect();
        if n < SLOTS && c.len() == 3 && c.iter().all(|x| x.is_finite()) {
            out[n] = Some([c[0], c[1], c[2]]);
        }
    }
    out
}

fn format_slots(s: &[Option<[f32; 3]>; SLOTS]) -> String {
    s.iter().enumerate().filter_map(|(i, p)| p.map(|p| format!("{i}={:.2};{:.2};{:.2}\n", p[0], p[1], p[2]))).collect()
}

pub fn save(ped: usize, n: usize) -> String {
    let Some(here) = read_pos(if vehicle() != 0 { vehicle() } else { ped }) else { return "Pas de position lisible.".into() };
    let mut s = parse_slots(&crate::commands::read_beside(FILE).unwrap_or_default());
    s[n] = Some(here);
    if crate::commands::write_beside(FILE, &format_slots(&s)) {
        format!("Lieu {} noté ici.", n + 1)
    } else {
        "Lieu : écriture impossible.".into()
    }
}

pub fn go(n: usize) -> String {
    match parse_slots(&crate::commands::read_beside(FILE).unwrap_or_default())[n] {
        Some(p) => {
            if let Ok(mut w) = WARP.lock() {
                *w = Some(([p[0], p[1], p[2] + 0.5], HOLD_FRAMES));
            }
            format!("Direction lieu {}.", n + 1)
        }
        None => format!("Lieu {} vide : allez-y et notez-le d'abord.", n + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lieux() {
        let mut s = parse_slots("0=1.5;-2;30\n7=1;1;1\nx\n3=4;5\n");
        assert_eq!(s[0], Some([1.5, -2.0, 30.0]));
        assert!(s[3].is_none());
        s[5] = Some([10.0, 20.0, 5.0]);
        assert_eq!(parse_slots(&format_slots(&s)), s);
    }
}
