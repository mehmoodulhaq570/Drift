//! Spike B — what does a tab cost in each lifecycle state?
//!
//! Throwaway measurement harness for MVP 0. One shared WebView2 environment, 10 real sites, one
//! visible tab. Measures the whole WebView2 process group (plus the host) at each phase:
//!
//!   0. baseline: one `about:blank` tab
//!   1. 10 tabs loaded: 1 active + 9 hidden background tabs
//!   2. background tabs with `MemoryUsageTargetLevel::Low`
//!   3. background tabs suspended with `TrySuspend`
//!   4. background tabs discarded (controllers closed)
//!
//! plus restore timings (resume a sleeping tab, recreate a discarded one).
//!
//! Run: `cargo run --release --example spike_b_memory -- [settle_seconds] [skip-low]`
//! (`skip-low` skips phase 2, isolating the effect of `TrySuspend` alone).

use std::{
    cell::{Cell, RefCell},
    fmt::Write as _,
    rc::Rc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, TrySuspendCompletedHandler,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::*,
            LibraryLoader::GetModuleHandleW,
            ProcessStatus::{
                GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
            },
            Threading::{GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::*,
};

const SITES: [&str; 10] = [
    "https://en.wikipedia.org/wiki/Rust_(programming_language)",
    "https://github.com/microsoft/windows-rs",
    "https://www.youtube.com/",
    "https://www.bbc.com/news",
    "https://stackoverflow.com/questions",
    "https://www.reddit.com/r/rust/",
    "https://www.amazon.com/",
    "https://developer.mozilla.org/en-US/docs/Web/JavaScript",
    "https://www.theverge.com/",
    "https://www.figma.com/",
];
const LOAD_TIMEOUT: Duration = Duration::from_secs(45);

struct Tab {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

#[derive(Default, Clone, Copy)]
struct GroupMemory {
    processes: u32,
    renderers: u32,
    private_ws: usize,
    working_set: usize,
    commit: usize,
    host_private_ws: usize,
}

fn mb(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn main() -> Result<()> {
    let settle = Duration::from_secs(
        std::env::args()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(30),
    );
    let skip_low = std::env::args().any(|a| a == "skip-low");

    // SAFETY: once, on the main thread, before any COM or window use.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let hwnd = create_window()?;
    let env = create_environment()?;
    let mut csv = String::from(
        "phase,processes,renderers,private_ws_mb,working_set_mb,commit_mb,host_private_ws_mb\n",
    );
    let mut record = |label: &str, m: GroupMemory| {
        println!(
            "{label:<44} procs {:>2} (renderers {:>2})  private WS {:>7.1} MB  WS {:>7.1} MB  commit {:>7.1} MB  host {:>5.1} MB",
            m.processes,
            m.renderers,
            mb(m.private_ws),
            mb(m.working_set),
            mb(m.commit),
            mb(m.host_private_ws)
        );
        let _ = writeln!(
            csv,
            "{label},{},{},{:.1},{:.1},{:.1},{:.1}",
            m.processes,
            m.renderers,
            mb(m.private_ws),
            mb(m.working_set),
            mb(m.commit),
            mb(m.host_private_ws)
        );
    };

    println!("Spike B — settle time {}s per phase\n", settle.as_secs());

    // Phase 0: baseline.
    let mut tabs = vec![create_tab(&env, hwnd)?];
    navigate_and_wait(&tabs[0].webview, "about:blank");
    pump_for(settle);
    let baseline = measure(&env)?;
    record("0 baseline: 1 blank tab", baseline);

    // Phase 1: load the site set; tab 0 stays active and visible.
    println!();
    for (i, url) in SITES.iter().enumerate() {
        if i > 0 {
            tabs.push(create_tab(&env, hwnd)?);
        }
        let took = navigate_and_wait(&tabs[i].webview, url);
        match took {
            Some(d) => println!("  loaded {url:<60} {:>6} ms", d.as_millis()),
            None => println!("  TIMEOUT {url:<59} (> {}s)", LOAD_TIMEOUT.as_secs()),
        }
        if i > 0 {
            // SAFETY: UI-thread call on a live controller.
            unsafe { tabs[i].controller.SetIsVisible(false)? };
        }
    }
    println!();
    pump_for(settle);
    let loaded = measure(&env)?;
    record("1 loaded: 1 active + 9 background", loaded);

    // Phase 2: low memory target on background tabs.
    let low = if skip_low {
        println!("  (phase 2 skipped)");
        loaded
    } else {
        for tab in &tabs[1..] {
            let wv: ICoreWebView2_19 = tab.webview.cast()?;
            // SAFETY: UI-thread call on a live webview.
            unsafe { wv.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)? };
        }
        pump_for(settle);
        let low = measure(&env)?;
        record("2 background @ MemoryUsageTargetLevel::Low", low);
        low
    };

    // Phase 3: suspend background tabs.
    let done = Rc::new(Cell::new(0usize));
    let ok = Rc::new(Cell::new(0usize));
    for tab in &tabs[1..] {
        let wv: ICoreWebView2_3 = tab.webview.cast()?;
        let (done, ok) = (done.clone(), ok.clone());
        let handler = TrySuspendCompletedHandler::create(Box::new(move |result, suspended| {
            done.set(done.get() + 1);
            if result.is_ok() && suspended {
                ok.set(ok.get() + 1);
            }
            Ok(())
        }));
        // SAFETY: UI-thread call; the view is hidden as TrySuspend requires.
        unsafe { wv.TrySuspend(&handler)? };
    }
    pump_until(|| done.get() == tabs.len() - 1, Duration::from_secs(30));
    println!(
        "  TrySuspend succeeded for {}/{} tabs",
        ok.get(),
        tabs.len() - 1
    );
    pump_for(settle);
    let suspended = measure(&env)?;
    record("3 background suspended (TrySuspend)", suspended);

    // Restore timing: resume a sleeping tab and show it.
    let t = Instant::now();
    {
        let wv: ICoreWebView2_3 = tabs[1].webview.cast()?;
        // SAFETY: UI-thread calls on live objects.
        unsafe {
            wv.Resume()?;
            tabs[1].controller.SetIsVisible(true)?;
        }
    }
    let resume_ms = t.elapsed().as_secs_f64() * 1000.0;
    // SAFETY: UI-thread calls on live objects.
    unsafe {
        tabs[1].controller.SetIsVisible(false)?;
        let wv: ICoreWebView2_3 = tabs[1].webview.cast()?;
        let handler = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
        wv.TrySuspend(&handler)?;
    }

    // Phase 4: discard background tabs.
    for tab in tabs.drain(1..) {
        // SAFETY: UI-thread call; the controller is not used afterwards.
        unsafe { tab.controller.Close()? };
    }
    pump_for(settle);
    let discarded = measure(&env)?;
    record("4 background discarded (controller closed)", discarded);

    // Restore timing: recreate a discarded tab and reload it.
    let t = Instant::now();
    let restored = create_tab(&env, hwnd)?;
    let reload = navigate_and_wait(&restored.webview, SITES[1]);
    let recreate_ms = t.elapsed().as_secs_f64() * 1000.0;

    let per_bg = |m: GroupMemory| mb(m.private_ws.saturating_sub(discarded.private_ws)) / 9.0;
    println!("\nRestore timings");
    println!("  resume sleeping tab (Resume + show):      {resume_ms:>8.1} ms");
    println!(
        "  recreate discarded tab (to NavigationCompleted): {recreate_ms:>8.1} ms{}",
        if reload.is_none() { " (TIMEOUT)" } else { "" }
    );
    println!("\nApprox. private WS per background tab vs. discarded");
    println!("  background:           {:>6.1} MB", per_bg(loaded));
    println!("  background + Low:     {:>6.1} MB", per_bg(low));
    println!("  suspended:            {:>6.1} MB", per_bg(suspended));

    let _ = writeln!(csv, "resume_ms,{resume_ms:.1}");
    let _ = writeln!(csv, "recreate_ms,{recreate_ms:.1}");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let dir = std::path::Path::new("docs/benchmarks/raw");
    if std::fs::create_dir_all(dir).is_ok() {
        let path = dir.join(format!("spike-b-{stamp}.csv"));
        if std::fs::write(&path, csv).is_ok() {
            println!("\nCSV written to {}", path.display());
        }
    }

    // Clean shutdown.
    // SAFETY: UI-thread calls; objects are dropped right after.
    unsafe {
        restored.controller.Close()?;
        tabs[0].controller.Close()?;
        let _ = DestroyWindow(hwnd);
    }
    drop((restored, tabs, env));
    pump_for(Duration::from_millis(500));
    // SAFETY: balanced with CoInitializeEx above; all COM objects are released.
    unsafe { CoUninitialize() };
    Ok(())
}

fn create_window() -> Result<HWND> {
    // SAFETY: plain Win32 class registration and window creation with static strings.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("DriftSpikeB"),
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            return Err(Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("DriftSpikeB"),
            w!("Drift — Spike B (memory)"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1280,
            800,
            None,
            None,
            Some(instance),
            None,
        )?;
        Ok(hwnd)
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: default handling only.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn pump_until(mut done: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut msg = MSG::default();
    while Instant::now() < deadline {
        // SAFETY: standard message pumping on the UI thread.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    done()
}

fn pump_for(duration: Duration) {
    pump_until(|| false, duration);
}

fn create_environment() -> Result<ICoreWebView2Environment> {
    let user_data = std::env::var("LOCALAPPDATA")
        .map(|d| format!(r"{d}\Drift\Spikes\User Data B"))
        .unwrap_or_default();
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    let slot: Rc<RefCell<Option<Result<ICoreWebView2Environment>>>> = Rc::default();
    let out = slot.clone();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |r, env| {
        *out.borrow_mut() = Some(r.and_then(|()| env.ok_or_else(|| Error::from(E_POINTER))));
        Ok(())
    }));
    // SAFETY: strings outlive the call; completion arrives via the message pump below.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(user_data),
            &options,
            &handler,
        )?;
    }
    pump_until(|| slot.borrow().is_some(), Duration::from_secs(30));
    slot.take().unwrap_or_else(|| Err(Error::from(E_FAIL)))
}

fn create_tab(env: &ICoreWebView2Environment, hwnd: HWND) -> Result<Tab> {
    let slot: Rc<RefCell<Option<Result<ICoreWebView2Controller>>>> = Rc::default();
    let out = slot.clone();
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |r, c| {
        *out.borrow_mut() = Some(r.and_then(|()| c.ok_or_else(|| Error::from(E_POINTER))));
        Ok(())
    }));
    // SAFETY: UI-thread call; completion arrives via the message pump below.
    unsafe { env.CreateCoreWebView2Controller(hwnd, &handler)? };
    pump_until(|| slot.borrow().is_some(), Duration::from_secs(30));
    let controller = slot.take().unwrap_or_else(|| Err(Error::from(E_FAIL)))?;
    let mut rc = RECT::default();
    // SAFETY: UI-thread calls on a fresh controller; rc is a valid out-pointer.
    unsafe {
        GetClientRect(hwnd, &mut rc)?;
        controller.SetBounds(rc)?;
        controller.SetIsVisible(true)?;
        let webview = controller.CoreWebView2()?;
        Ok(Tab {
            controller,
            webview,
        })
    }
}

/// Navigates and pumps until `NavigationCompleted`; returns the load time or `None` on timeout.
fn navigate_and_wait(webview: &ICoreWebView2, url: &str) -> Option<Duration> {
    let done = Rc::new(Cell::new(false));
    let flag = done.clone();
    let handler = NavigationCompletedEventHandler::create(Box::new(move |_, _| {
        flag.set(true);
        Ok(())
    }));
    let mut token = 0i64;
    let start = Instant::now();
    // SAFETY: UI-thread calls on a live webview.
    unsafe {
        webview.add_NavigationCompleted(&handler, &mut token).ok()?;
        webview.Navigate(&HSTRING::from(url)).ok()?;
    }
    let finished = pump_until(|| done.get(), LOAD_TIMEOUT);
    // SAFETY: token came from the matching add_ call.
    let _ = unsafe { webview.remove_NavigationCompleted(token) };
    finished.then(|| start.elapsed())
}

fn measure(env: &ICoreWebView2Environment) -> Result<GroupMemory> {
    let env8: ICoreWebView2Environment8 = env.cast()?;
    let mut m = GroupMemory::default();
    // SAFETY: COM calls on the UI thread; process handles are closed after use.
    unsafe {
        let infos = env8.GetProcessInfos()?;
        let mut count = 0u32;
        infos.Count(&mut count)?;
        for i in 0..count {
            let info = infos.GetValueAtIndex(i)?;
            let mut pid = 0i32;
            let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
            info.ProcessId(&mut pid)?;
            info.Kind(&mut kind)?;
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid as u32)
            else {
                continue;
            };
            if let Some(c) = memory_counters(handle) {
                m.processes += 1;
                if kind == COREWEBVIEW2_PROCESS_KIND_RENDERER {
                    m.renderers += 1;
                }
                m.private_ws += c.PrivateWorkingSetSize;
                m.working_set += c.WorkingSetSize;
                m.commit += c.PrivateUsage;
            }
            let _ = CloseHandle(handle);
        }
        if let Some(c) = memory_counters(GetCurrentProcess()) {
            m.host_private_ws = c.PrivateWorkingSetSize;
        }
    }
    Ok(m)
}

fn memory_counters(process: HANDLE) -> Option<PROCESS_MEMORY_COUNTERS_EX2> {
    let mut c = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: c is a correctly sized EX2 struct whose cb field tells the API which layout to fill.
    unsafe {
        GetProcessMemoryInfo(
            process,
            &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            c.cb,
        )
        .ok()?;
    }
    Some(c)
}
