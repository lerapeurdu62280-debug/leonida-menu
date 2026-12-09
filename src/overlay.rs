//! Fenêtre d'overlay : transparente, au-dessus du jeu, insensible à la souris, calée sur la fenêtre du jeu.
use crate::metrics::Sampler;
use crate::game::{self, Action};
use crate::scan::{self, Filter, Kind};
use crate::settings::*;
use crate::ui::{self, Line, Painter, View};
use crate::SHARED;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{w, Result, BOOL};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn spawn(mods_dir: Option<PathBuf>) {
    std::thread::Builder::new()
        .name("leonida-menu-overlay".into())
        .spawn(move || {
            if let Err(e) = run(mods_dir) {
                crate::log(&format!("leonida-menu: overlay arrêté : {e}"));
            }
        })
        .ok();
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, wp, lp)
}

struct Found {
    pid: u32,
    own: HWND,
    best: Option<(HWND, i64)>,
}

unsafe extern "system" fn enum_cb(h: HWND, lp: LPARAM) -> BOOL {
    let f = &mut *(lp.0 as *mut Found);
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid == f.pid && h != f.own && IsWindowVisible(h).as_bool() && GetWindow(h, GW_OWNER).is_err() {
        let mut r = RECT::default();
        if GetClientRect(h, &mut r).is_ok() {
            let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
            if area > 200 * 200 && f.best.map_or(true, |(_, a)| area > a) {
                f.best = Some((h, area));
            }
        }
    }
    TRUE
}

/// La plus grande fenêtre visible du processus (celle du jeu).
fn find_game(own: HWND) -> Option<HWND> {
    let mut f = Found { pid: unsafe { GetCurrentProcessId() }, own, best: None };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut f as *mut _ as isize));
    }
    f.best.map(|b| b.0)
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000 != 0 }
}

struct Keys(Vec<(VIRTUAL_KEY, bool)>);
impl Keys {
    /// Vrai une seule fois par appui.
    fn hit(&mut self, vk: VIRTUAL_KEY, active: bool) -> bool {
        let now = down(vk);
        let e = self.0.iter_mut().find(|(k, _)| *k == vk).unwrap();
        let fire = active && now && !e.1;
        e.1 = now;
        fire
    }
}

struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    size: (i32, i32),
}

fn make_surface(w_: i32, h_: i32) -> Surface {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w_,
                biHeight: -h_,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        SelectObject(dc, bmp.into());
        Surface { dc, bmp, size: (w_, h_) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn scan_view() -> ui::ScanView {
    let sh = SHARED.lock().unwrap();
    let c = &sh.scan;
    ui::ScanView {
        float: c.kind == Kind::Float,
        filter: c.filter,
        searched: c.searched,
        input: c.input.clone(),
        msg: c.msg.clone(),
        total: c.hits.len(),
        hits: c.hits.iter().take(ui::SCAN_SHOWN).map(|h| (c.show(*h), c.is_frozen(h.0))).collect(),
    }
}

/// Saisie de la valeur à chercher : chiffres, point, moins, retour arrière.
fn type_value(keys: &mut Keys) {
    let mut sh = SHARED.lock().unwrap();
    let inp = &mut sh.scan.input;
    for d in 0..10u16 {
        if (keys.hit(VIRTUAL_KEY(0x30 + d), true) | keys.hit(VIRTUAL_KEY(0x60 + d), true)) && inp.len() < 12 {
            inp.push(char::from(b'0' + d as u8));
        }
    }
    if (keys.hit(VK_OEM_PERIOD, true) | keys.hit(VK_DECIMAL, true)) && inp.len() < 12 && !inp.contains('.') {
        inp.push('.');
    }
    if (keys.hit(VK_OEM_MINUS, true) | keys.hit(VK_SUBTRACT, true)) && inp.is_empty() {
        inp.push('-');
    }
    if keys.hit(VK_BACK, true) {
        inp.pop();
    }
}

/// Actions de l'onglet MODS. Les recherches longues tournent hors verrou pour ne pas figer le jeu.
fn mods_input(cursor: usize, l: bool, r: bool, e: bool) {
    let (kind, filter, want, hits) = {
        let sh = SHARED.lock().unwrap();
        (sh.scan.kind, sh.scan.filter, sh.scan.want(), sh.scan.hits.clone())
    };
    match cursor {
        0 => {
            let mut sh = SHARED.lock().unwrap();
            sh.scan.kind = if kind == Kind::Int { Kind::Float } else { Kind::Int };
            sh.scan.hits.clear();
            sh.scan.searched = false;
        }
        2 if e => {
            let Some(w) = want else {
                SHARED.lock().unwrap().scan.msg = "TAPE UNE VALEUR D'ABORD".into();
                return;
            };
            let found = scan::first(w);
            let mut sh = SHARED.lock().unwrap();
            sh.scan.msg = "RECHERCHE TERMINÉE".into();
            sh.scan.hits = found;
            sh.scan.searched = true;
        }
        3 if l || r => {
            let mut sh = SHARED.lock().unwrap();
            let n = scan::FILTERS.len();
            sh.scan.filter = (filter + if l { n - 1 } else { 1 }) % n;
        }
        3 if e => {
            let (f, _) = scan::FILTERS[filter];
            if f == Filter::Exact && want.is_none() {
                SHARED.lock().unwrap().scan.msg = "TAPE UNE VALEUR D'ABORD".into();
                return;
            }
            let kept = scan::next(kind, f, want, &hits);
            let mut sh = SHARED.lock().unwrap();
            sh.scan.msg = "AFFINÉ".into();
            sh.scan.hits = kept;
        }
        4 if e => {
            let mut sh = SHARED.lock().unwrap();
            sh.scan.hits.clear();
            sh.scan.frozen.clear();
            sh.scan.input.clear();
            sh.scan.searched = false;
            sh.scan.msg = "REMIS À ZÉRO".into();
        }
        c if c >= ui::SCAN_HEAD => {
            let mut sh = SHARED.lock().unwrap();
            if e {
                sh.scan.set(c - ui::SCAN_HEAD);
            } else if r || l {
                sh.scan.freeze(c - ui::SCAN_HEAD);
            }
        }
        _ => {}
    }
}

fn player_action(cursor: usize) {
    game::ask(match cursor {
        0 => Action::Heal,
        1 => Action::RepairCar,
        2 => Action::WantedUp,
        3 => Action::WantedDown,
        4 => Action::NextWeather,
        c => Action::SpawnCar((c - 5) as u8),
    });
}

fn clock() -> String {
    // heure UTC simple, sans dépendance : suffisante pour un repère de session
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{:02}:{:02}", (s / 3600) % 24, (s / 60) % 60)
}

fn run(mods_dir: Option<PathBuf>) -> Result<()> {
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None)?;
        let class = w!("LeonidaMenuOverlay");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() });
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class,
            w!("Leonida Menu"),
            WS_POPUP,
            0, 0, 1, 1,
            None, None, Some(hinst.into()), None,
        )?;

        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let rt = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            ..Default::default()
        })?;
        let mut painter = Painter::new(rt, dw, d2d.clone())?;
        let mut anim = ui::Anim::default();
        let (mut t_frame, mut t_render) = (Instant::now(), Instant::now());

        let ini = mods_dir.as_ref().map(|d| d.join("leonida-menu.ini"));
        let mut s = ini.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Settings::from_ini(&t)).unwrap_or_default();
        let mut keys = Keys(
            [VK_INSERT, VK_END, VK_ESCAPE, VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN, VK_PRIOR, VK_NEXT, VK_BACK, VK_OEM_PERIOD, VK_DECIMAL, VK_OEM_MINUS, VK_SUBTRACT]
                .into_iter()
                .chain((0x30u16..=0x39).chain(0x60..=0x69).map(VIRTUAL_KEY))
                .map(|k| (k, false))
                .collect(),
        );
        let mut sampler = Sampler::new();
        let (mut menu, mut tab, mut cursor) = (false, 0usize, 0usize);
        let mut game: Option<HWND> = None;
        let mut surf: Option<Surface> = None;
        let mut visible = false;
        let (mut t_find, mut t_metric, mut t_top) = (Instant::now() - Duration::from_secs(9), Instant::now(), Instant::now());
        let screen = GetDC(None);

        loop {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            // le jeu est limité par le processeur : on ne lui vole rien quand rien ne bouge
            std::thread::sleep(Duration::from_millis(if menu || !visible { 16 } else { 33 }));

            if t_find.elapsed() > Duration::from_millis(500) {
                t_find = Instant::now();
                // toujours rechercher : le moteur peut recréer ou remplacer sa fenêtre
                game = find_game(hwnd).or(game.filter(|g| IsWindow(Some(*g)).as_bool()));
            }
            let Some(g) = game else { continue };
            // au premier plan = n'importe quelle fenêtre du jeu (pas seulement la plus grande)
            let focused = {
                let mut pid = 0;
                GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
                pid == GetCurrentProcessId()
            };

            // --- entrées (seulement si le jeu a le focus) ---
            let mut changed = false;
            if keys.hit(VK_INSERT, focused) {
                menu = !menu;
            }
            if keys.hit(VK_END, focused && !menu) {
                s.step(HUD, 1);
                changed = true;
            }
            if keys.hit(VK_ESCAPE, focused && menu) {
                menu = false;
            }
            let n = ui::rows(tab, SHARED.lock().unwrap().lines.len());
            let (up, dn) = (keys.hit(VK_UP, focused && menu), keys.hit(VK_DOWN, focused && menu));
            if n > 0 {
                if up { cursor = (cursor + n - 1) % n; }
                if dn { cursor = (cursor + 1) % n; }
            }
            let (l, r, e) = (keys.hit(VK_LEFT, focused && menu), keys.hit(VK_RIGHT, focused && menu), keys.hit(VK_RETURN, focused && menu));
            if (l || r || e) && n > 0 {
                let dir = if l { -1 } else { 1 };
                if tab == 1 {
                    s.step(cursor.min(OPTS.len() - 1), dir);
                    changed = true;
                } else if tab == 2 {
                    if e || r {
                        player_action(cursor);
                    }
                } else if tab == 3 {
                    mods_input(cursor, l, r, e);
                } else if tab == 4 {
                    SHARED.lock().unwrap().run.push(cursor);
                }
            }
            if menu && focused && tab == 3 {
                type_value(&mut keys);
            }
            if keys.hit(VK_PRIOR, focused && menu) {
                tab = (tab + ui::TABS.len() - 1) % ui::TABS.len();
                cursor = 0;
            }
            if keys.hit(VK_NEXT, focused && menu) {
                tab = (tab + 1) % ui::TABS.len();
                cursor = 0;
            }
            if changed {
                if let Some(p) = &ini {
                    let _ = std::fs::write(p, s.to_ini());
                }
            }
            SHARED.lock().unwrap().hold = menu;

            // --- données du moment ---
            if t_metric.elapsed() > Duration::from_millis(500) {
                t_metric = Instant::now();
                sampler.sample();
            }
            let (sum, ms) = {
                let sh = SHARED.lock().unwrap();
                (sh.stats.summary(), sh.stats.ms.iter().copied().collect::<Vec<f32>>())
            };
            let lines: Vec<Line> = SHARED.lock().unwrap().lines.iter().map(|l| Line { label: l.label.clone(), switch: l.switch, on: l.on }).collect();
            let sc = scan_view();
            let clk = clock();
            let pstatus = game::status();
            let view = View { sc: &sc, s: &s, sum, ms: &ms, m: sampler.last, menu, tab, cursor, lines: &lines, clock: &clk, pstatus: &pstatus, game_ready: game::HOOKED.load(std::sync::atomic::Ordering::Relaxed) };
            let dt = t_frame.elapsed().as_secs_f32().min(0.1);
            t_frame = Instant::now();
            let moving = anim.step(dt, &view);

            // --- visibilité (le menu reste affiché le temps de son animation de fermeture) ---
            let showing_menu = menu || anim.open > 0.01;
            let want = focused && (showing_menu || s.on(HUD));
            if !want {
                if visible {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    visible = false;
                }
                continue;
            }
            // HUD au repos : 20 images/s suffisent ; en animation : à chaque tour (~60/s)
            if !moving && !showing_menu && visible && t_render.elapsed() < Duration::from_millis(250) {
                continue;
            }
            t_render = Instant::now();

            // --- géométrie (le panneau est entouré d'une marge pour l'ombre) ---
            let mut cr = RECT::default();
            let _ = GetClientRect(g, &mut cr);
            let mut origin = POINT::default();
            let _ = ClientToScreen(g, &mut origin);
            let (gw, gh) = ((cr.right - cr.left) as f32, (cr.bottom - cr.top) as f32);
            let base = gh / 1080.0;
            let (uw, uh, k) = if showing_menu {
                let k = base.min(gw / (ui::MENU_W + 40.0)).min(gh / (ui::MENU_H + 40.0));
                (ui::MENU_W, ui::MENU_H, k)
            } else {
                let (a, b) = ui::hud_size(&s);
                (a, b, base * s.scale())
            };
            painter.k = k;
            let sm = (ui::SM * k).round() as i32;
            let (pw, ph) = ((uw * k).ceil() as i32 + 2 * sm, (uh * k).ceil() as i32 + 2 * sm);
            let margin = (24.0 * base) as i32;
            let (x, y) = if showing_menu {
                (origin.x + (gw as i32 - pw) / 2, origin.y + (gh as i32 - ph) / 2)
            } else {
                let right = s.0[CORNER] % 2 == 0;
                let top = s.0[CORNER] < 2;
                (
                    if right { origin.x + gw as i32 - pw - margin + sm } else { origin.x + margin - sm },
                    if top { origin.y + margin - sm } else { origin.y + gh as i32 - ph - margin + sm },
                )
            };

            // --- dessin ---
            if surf.as_ref().map_or(true, |f| f.size != (pw, ph)) {
                surf = Some(make_surface(pw, ph));
            }
            let sf = surf.as_ref().unwrap();
            painter.rt.BindDC(sf.dc, &RECT { left: 0, top: 0, right: pw, bottom: ph })?;
            painter.rt.BeginDraw();
            painter.rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            ui::draw(&mut painter, &View { menu: showing_menu && (menu || anim.open > 0.01), ..view }, &anim);
            painter.rt.EndDraw(None, None)?;

            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(hwnd, Some(screen), Some(&POINT { x, y }), Some(&SIZE { cx: pw, cy: ph }), Some(sf.dc), Some(&POINT { x: 0, y: 0 }), COLORREF(0), Some(&blend), ULW_ALPHA)?;
            if !visible {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                visible = true;
            }
            if t_top.elapsed() > Duration::from_millis(500) {
                t_top = Instant::now();
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
}
