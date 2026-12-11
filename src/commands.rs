//! Mode caché : rien ne s'affiche dans le jeu (l'overlay faisait bugger certains joueurs au démarrage).
//! Le lanceur écrit ses ordres dans `mods\leonida-commands.txt` (une ligne par ordre) ; on répond
//! dans `mods\leonida-status.txt` : ligne 1 = `pret=1` ou `pret=0`, ligne 2 = dernier message,
//! ligne 3 = `argent=1` quand le bouton Argent du lanceur peut servir.
use crate::game::{self, Action, CARS, HOOKED};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

pub fn parse(line: &str) -> Option<Action> {
    let mut w = line.split_whitespace();
    match (w.next()?, w.next()) {
        ("car", Some(n)) => n.parse::<u8>().ok().filter(|i| (*i as usize) < CARS.len()).map(Action::SpawnCar),
        ("heal", None) => Some(Action::Heal),
        ("armour", None) => Some(Action::Armour),
        ("inv", None) => Some(Action::Inventory),
        ("repair", None) => Some(Action::RepairCar),
        ("wanted+", None) => Some(Action::WantedUp),
        ("wanted-", None) => Some(Action::WantedDown),
        ("weather", None) => Some(Action::NextWeather),
        ("note", Some(n)) => n.parse::<u8>().ok().filter(|i| (*i as usize) < crate::teleport::SLOTS).map(Action::SavePlace),
        ("go", Some(n)) => n.parse::<u8>().ok().filter(|i| (*i as usize) < crate::teleport::SLOTS).map(Action::GoPlace),
        ("money", Some(n)) => n.parse::<i64>().ok().filter(|v| (1..=10_000_000).contains(v) || (-20_000..=-1).contains(v)).map(Action::AddMoney),
        _ => None,
    }
}

static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Écrit un fichier à côté de leonida-status.txt (dossier mods).
/// Lit un fichier à côté de leonida-status.txt (dossier mods).
pub fn read_beside(name: &str) -> Option<String> {
    DIR.get().and_then(|d| std::fs::read_to_string(d.join(name)).ok())
}

pub fn write_beside(name: &str, text: &str) -> bool {
    DIR.get().is_some_and(|d| std::fs::write(d.join(name), text).is_ok())
}

pub fn watch(dir: Option<PathBuf>) {
    let Some(dir) = dir else { return };
    let _ = DIR.set(dir.clone());
    let (cmd, out) = (dir.join("leonida-commands.txt"), dir.join("leonida-status.txt"));
    let _ = std::fs::write(&cmd, ""); // jamais rejouer un ordre d'une session précédente
    let _ = std::thread::Builder::new().name("leonida-commandes".into()).spawn(move || {
        let mut last = String::new();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let Ok(text) = std::fs::read_to_string(&cmd) {
                if !text.trim().is_empty() && std::fs::write(&cmd, "").is_ok() {
                    for a in text.lines().filter_map(parse) {
                        game::ask(a);
                    }
                }
            }
            let hooked = HOOKED.load(Ordering::Relaxed);
            let now = format!("pret={}\n{}\nargent={}\n{}\n", hooked as u8, game::status(), (hooked && crate::money::available()) as u8, game::balances());
            if now != last && std::fs::write(&out, &now).is_ok() {
                last = now;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordres() {
        assert_eq!(parse("car 3"), Some(Action::SpawnCar(3)));
        assert_eq!(parse("car 8"), None);
        assert_eq!(parse("heal"), Some(Action::Heal));
        assert_eq!(parse("armour"), Some(Action::Armour));
        assert_eq!(parse("inv"), Some(Action::Inventory));
        assert_eq!(parse("wanted-"), Some(Action::WantedDown));
        assert_eq!(parse("money 5"), Some(Action::AddMoney(5)));
        assert_eq!(parse("money 0"), None);
        assert_eq!(parse("money -5000"), Some(Action::AddMoney(-5000)));
        assert_eq!(parse("money 99999999"), None);
        assert_eq!(parse(""), None);
    }
}
