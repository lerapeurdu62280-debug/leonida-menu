//! Démo sans le jeu : fausse fenêtre « jeu » + fausse table du moteur, pour voir l'overlay.
//! cargo run --release --example demo -- <onglet 0-4 | hud> [secondes]
use leonida_menu::{victory_mod_init, ModApi, OtherModLine};
use std::ffi::{c_char, c_void};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static mut MEM: [u8; 4096] = [0; 4096];
static mut FRAME: Option<extern "C" fn(*mut c_void)> = None;

extern "C" fn rd(at: usize, out: *mut u8, len: usize) -> bool {
    let base = std::ptr::addr_of!(MEM) as usize;
    if at < base || at + len > base + 4096 { return false }
    unsafe { std::ptr::copy_nonoverlapping(at as *const u8, out, len) };
    true
}
extern "C" fn wr(at: usize, d: *const u8, len: usize) -> bool {
    let base = std::ptr::addr_of!(MEM) as usize;
    if at < base || at + len > base + 4096 { return false }
    unsafe { std::ptr::copy_nonoverlapping(d, at as *mut u8, len) };
    true
}
extern "C" fn lg(l: *const c_char) { println!("[mod] {}", unsafe { std::ffi::CStr::from_ptr(l) }.to_string_lossy()) }
extern "C" fn sw(_: *const c_char, _: extern "C" fn(bool, *mut c_void), _: *mut c_void) {}
extern "C" fn ac(_: *const c_char, _: extern "C" fn(*mut c_void), _: *mut c_void) {}
extern "C" fn of(f: extern "C" fn(*mut c_void), _: *mut c_void) { unsafe { FRAME = Some(f) } }
extern "C" fn po(b: bool) { println!("[mod] page_open({b})") }
extern "C" fn oml(i: usize, o: *mut OtherModLine) -> bool {
    let names = ["INVINCIBLE", "MUNITIONS INFINIES", "ENDURANCE INFINIE", "SPAWN CAR"];
    if i >= names.len() { return false }
    unsafe {
        let l = &mut *o;
        l.label = [0; 96];
        l.label[..names[i].len()].copy_from_slice(names[i].as_bytes());
        l.switch = i < 3;
        l.on = i == 1;
    }
    true
}
extern "C" fn omr(_: usize) {}

unsafe extern "system" fn wp(h: HWND, m: u32, a: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, a, l) }
}

fn key(vk: VIRTUAL_KEY) {
    unsafe {
        let ext = if vk == VK_NEXT { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
        keybd_event(vk.0 as u8, 0, ext, 0);
        std::thread::sleep(Duration::from_millis(60));
        keybd_event(vk.0 as u8, 0, KEYEVENTF_KEYUP | ext, 0);
        std::thread::sleep(Duration::from_millis(120));
    }
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or("hud".into());
    let secs: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(20);
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let class = w!("FakeGame");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wp), hInstance: hinst.into(), lpszClassName: class, hbrBackground: CreateSolidBrush(COLORREF(0x00604020)), ..Default::default() });
        let (w_, h_) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("LarpCity demo"), WS_POPUP | WS_VISIBLE, 0, 0, w_, h_, None, None, Some(hinst.into()), None).unwrap();
        let _ = SetForegroundWindow(hwnd);
        let mut mods = b"C:\\tmp_leonida_demo\0".to_vec();
        let _ = std::fs::create_dir_all("C:\\tmp_leonida_demo");
        let api = Box::leak(Box::new(ModApi {
            version: 2, image_base: std::ptr::addr_of!(MEM) as usize, image_size: 4096, read: rd, write: wr, log: lg,
            add_switch: sw, add_action: ac, on_frame: of, mods_dir: mods.as_mut_ptr() as *const c_char,
            show_page: std::ptr::null(), page_open: po, settings_open: std::ptr::null(), close_settings: std::ptr::null(),
            other_mod_line: oml, other_mod_run: omr,
        }));
        std::mem::forget(mods);
        victory_mod_init(api);
        let start = Instant::now();
        let mut opened = false;
        let mut n = 0u64;
        while start.elapsed() < Duration::from_secs(secs) {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&msg); }
            if let Some(f) = FRAME { f(std::ptr::null_mut()) }
            n += 1;
            // fps simulés : ~58 avec quelques accrocs
            std::thread::sleep(Duration::from_millis(if n % 97 == 0 { 40 } else if n % 31 == 0 { 24 } else { 16 }));
            if !opened && start.elapsed() > Duration::from_secs(3) {
                opened = true;
                if let Ok(t) = arg.parse::<usize>() {
                    key(VK_INSERT);
                    for _ in 0..t { key(VK_NEXT) }
                }
            }
        }
    }
}
