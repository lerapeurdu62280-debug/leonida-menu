//! Options du menu : une table (libellé, valeurs) ; chaque option garde l'index de sa valeur.
//! Sauvegarde en `leonida-menu.ini` (clé=index), relue au démarrage.

pub struct Opt {
    pub key: &'static str,
    pub label: &'static str,
    pub values: &'static [&'static str],
    pub default: u8,
}

pub const NO_YES: &[&str] = &["Non", "Oui"];

pub const OPTS: &[Opt] = &[
    Opt { key: "hud", label: "HUD en jeu", values: NO_YES, default: 1 },
    Opt { key: "compact", label: "Mode compact", values: NO_YES, default: 0 },
    Opt { key: "corner", label: "Coin", values: &["Haut droite", "Haut gauche", "Bas droite", "Bas gauche"], default: 2 },
    Opt { key: "size", label: "Taille", values: &["80 %", "90 %", "100 %", "110 %", "125 %", "150 %"], default: 2 },
    Opt { key: "opacity", label: "Opacité", values: &["50 %", "60 %", "70 %", "80 %", "90 %", "100 %"], default: 3 },
    Opt { key: "theme", label: "Thème", values: &["Coucher de soleil", "Néon", "Océan", "Menthe", "Mono"], default: 0 },
    Opt { key: "graph", label: "Courbe de fluidité", values: NO_YES, default: 1 },
    Opt { key: "cpu", label: "Processeur", values: NO_YES, default: 1 },
    Opt { key: "ram", label: "Mémoire", values: NO_YES, default: 1 },
    Opt { key: "vram", label: "VRAM du jeu", values: NO_YES, default: 1 },
    Opt { key: "clock", label: "Heure", values: NO_YES, default: 0 },
];

pub const HUD: usize = 0;
pub const COMPACT: usize = 1;
pub const CORNER: usize = 2;
pub const SIZE: usize = 3;
pub const OPACITY: usize = 4;
pub const THEME: usize = 5;
pub const GRAPH: usize = 6;
pub const CPU: usize = 7;
pub const RAM: usize = 8;
pub const VRAM: usize = 9;
pub const CLOCK: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings(pub [u8; OPTS.len()]);

impl Default for Settings {
    fn default() -> Self {
        let mut v = [0u8; OPTS.len()];
        for (i, o) in OPTS.iter().enumerate() {
            v[i] = o.default;
        }
        Settings(v)
    }
}

impl Settings {
    pub fn on(&self, i: usize) -> bool {
        self.0[i] != 0
    }

    /// Passe à la valeur suivante (`dir` = +1) ou précédente (-1), en bouclant.
    pub fn step(&mut self, i: usize, dir: i32) {
        let n = OPTS[i].values.len() as i32;
        self.0[i] = (self.0[i] as i32 + dir).rem_euclid(n) as u8;
    }

    pub fn scale(&self) -> f32 {
        [0.8, 0.9, 1.0, 1.1, 1.25, 1.5][self.0[SIZE] as usize]
    }

    pub fn alpha(&self) -> f32 {
        0.5 + 0.1 * self.0[OPACITY] as f32
    }

    pub fn to_ini(&self) -> String {
        OPTS.iter().zip(self.0).map(|(o, v)| format!("{}={}\n", o.key, v)).collect()
    }

    /// Lecture tolérante : clé inconnue ou valeur hors limites = valeur par défaut.
    pub fn from_ini(text: &str) -> Self {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let Ok(v) = v.trim().parse::<u8>() else { continue };
            if let Some(i) = OPTS.iter().position(|o| o.key == k.trim()) {
                if (v as usize) < OPTS[i].values.len() {
                    s.0[i] = v;
                }
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_wraps_both_ways() {
        let mut s = Settings::default();
        s.0[THEME] = 0;
        s.step(THEME, -1);
        assert_eq!(s.0[THEME] as usize, OPTS[THEME].values.len() - 1);
        s.step(THEME, 1);
        assert_eq!(s.0[THEME], 0);
    }

    #[test]
    fn ini_round_trip_and_bad_input() {
        let mut s = Settings::default();
        s.step(CORNER, 1);
        s.step(HUD, 1);
        assert_eq!(Settings::from_ini(&s.to_ini()), s);
        let bad = Settings::from_ini("size=99\nnope=1\ntheme=abc\ngarbage\ncorner=3");
        assert_eq!(bad.0[SIZE], OPTS[SIZE].default);
        assert_eq!(bad.0[CORNER], 3);
    }
}
