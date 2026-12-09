//! Mesures système : processeur, mémoire, VRAM du processus courant (le jeu).
use windows::core::Interface;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Copy, Default, Debug)]
pub struct Metrics {
    pub cpu: f32,      // 0..1
    pub ram_used: f32, // Go
    pub ram_total: f32,
    pub vram_used: f32, // Go (ce processus)
    pub vram_budget: f32,
}

pub struct Sampler {
    prev: Option<(u64, u64, u64)>,
    adapter: Option<IDXGIAdapter3>,
    pub last: Metrics,
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// Part occupée du processeur entre deux relevés (idle compris dans kernel).
pub fn cpu_load(d_idle: u64, d_kernel: u64, d_user: u64) -> f32 {
    let total = d_kernel + d_user;
    if total == 0 {
        return 0.0;
    }
    (1.0 - d_idle as f32 / total as f32).clamp(0.0, 1.0)
}

fn pick_adapter() -> Option<IDXGIAdapter3> {
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut best: Option<(usize, IDXGIAdapter1)> = None;
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            if let Ok(d) = a.GetDesc1() {
                if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
                    && best.as_ref().map_or(true, |(m, _)| d.DedicatedVideoMemory > *m)
                {
                    best = Some((d.DedicatedVideoMemory, a));
                }
            }
        }
        best?.1.cast::<IDXGIAdapter3>().ok()
    }
}

impl Sampler {
    pub fn new() -> Self {
        Sampler { prev: None, adapter: pick_adapter(), last: Metrics::default() }
    }

    pub fn sample(&mut self) -> Metrics {
        let mut m = self.last;
        unsafe {
            let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
                let cur = (ft(i), ft(k), ft(u));
                if let Some(p) = self.prev {
                    m.cpu = cpu_load(cur.0 - p.0, cur.1 - p.1, cur.2 - p.2);
                }
                self.prev = Some(cur);
            }
            let mut ms = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut ms).is_ok() {
                m.ram_total = ms.ullTotalPhys as f32 / 1073741824.0;
                m.ram_used = (ms.ullTotalPhys - ms.ullAvailPhys) as f32 / 1073741824.0;
            }
            if let Some(a) = &self.adapter {
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                if a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info).is_ok() {
                    m.vram_used = info.CurrentUsage as f32 / 1073741824.0;
                    m.vram_budget = info.Budget as f32 / 1073741824.0;
                }
            }
        }
        self.last = m;
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_load_edges() {
        assert_eq!(cpu_load(0, 0, 0), 0.0);
        assert_eq!(cpu_load(100, 50, 50), 0.0); // idle >= total => clamp
        assert!((cpu_load(25, 50, 50) - 0.75).abs() < 1e-6);
    }
}
