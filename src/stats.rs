//! Mesures de fluidité : fps, 1 % bas, temps d'image, historique pour la courbe.
use std::collections::VecDeque;
use std::time::Instant;

pub const HISTORY: usize = 240;

#[derive(Default)]
pub struct Stats {
    last: Option<Instant>,
    pub ms: VecDeque<f32>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Summary {
    pub fps: f32,
    pub low1: f32,
    pub ms_avg: f32,
    pub ms_min: f32,
    pub ms_max: f32,
}

impl Stats {
    pub fn push(&mut self, now: Instant) {
        if let Some(prev) = self.last {
            let ms = now.duration_since(prev).as_secs_f32() * 1000.0;
            // une pause (chargement, alt-tab) fausserait toute la courbe
            if ms < 1000.0 {
                if self.ms.len() == HISTORY {
                    self.ms.pop_front();
                }
                self.ms.push_back(ms);
            }
        }
        self.last = Some(now);
    }

    pub fn summary(&self) -> Summary {
        if self.ms.is_empty() {
            return Summary::default();
        }
        let n = self.ms.len() as f32;
        let avg = self.ms.iter().sum::<f32>() / n;
        let mut sorted: Vec<f32> = self.ms.iter().copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));
        // 1 % bas = fps du pire centile (au moins 1 image)
        let worst = ((sorted.len() as f32 * 0.01).ceil() as usize).max(1);
        let tail = &sorted[sorted.len() - worst..];
        let low_ms = tail.iter().sum::<f32>() / tail.len() as f32;
        Summary {
            fps: 1000.0 / avg,
            low1: 1000.0 / low_ms,
            ms_avg: avg,
            ms_min: sorted[0],
            ms_max: *sorted.last().unwrap(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn feed(ms: &[u64]) -> Stats {
        let mut s = Stats::default();
        let mut t = Instant::now();
        s.push(t);
        for m in ms {
            t += Duration::from_millis(*m);
            s.push(t);
        }
        s
    }

    #[test]
    fn steady_60fps() {
        let r = feed(&[16; 100]).summary();
        assert!((r.fps - 62.5).abs() < 0.5, "{r:?}");
        assert!((r.low1 - r.fps).abs() < 0.5);
    }

    #[test]
    fn one_spike_drags_low1_not_average() {
        let mut v = vec![10u64; 99];
        v.push(100);
        let r = feed(&v).summary();
        assert!(r.low1 < 11.0, "{r:?}"); // 100 ms => 10 fps
        assert!(r.fps > 50.0);
        assert_eq!(r.ms_max, 100.0);
    }

    #[test]
    fn long_pause_is_ignored_and_history_is_capped() {
        let s = feed(&[5000]);
        assert!(s.ms.is_empty());
        assert_eq!(feed(&[10; 500]).ms.len(), HISTORY);
    }
}
