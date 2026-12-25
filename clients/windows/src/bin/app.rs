//! Freefall for Windows: a tray app over the same client the command line uses.
//!
//! Dry-run, Background and Guide. Drive stays closed until the user turns on
//! Allow Drive. The first frame waits until the user accepts the services
//! named by the brain.

#![allow(unsafe_op_in_unsafe_fn)]
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(not(windows))]
fn main() {
    eprintln!("freefall-app runs on Windows only");
}

#[cfg(windows)]
fn main() {
    if let Err(error) = win::run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod win {
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::thread;
    use std::time::{Duration, Instant};

    use freefall_client_core::host::{Host, HostEvent, HostOptions};
    use freefall_client_core::protocol::Mode;
    use freefall_windows::win;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateFontW, CreateSolidBrush, DeleteObject, FillRect, SelectObject, SetBkMode, SetTextColor,
        DRAW_TEXT_FORMAT, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBRUSH, HFONT, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Controls::DRAWITEMSTRUCT;
    use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
    use windows::Win32::UI::WindowsAndMessaging::*;

    const WM_TRAY: u32 = WM_APP + 1;
    const ID_ASK: i32 = 101;
    const ID_MODE: i32 = 102;
    const ID_APP: i32 = 103;
    const ID_GO: i32 = 104;
    const ID_STOP: i32 = 105;
    const ID_LOG: i32 = 106;
    const ID_KEY: i32 = 107;
    const ID_SAVE: i32 = 108;
    const ID_PROVIDER: i32 = 109;
    const ID_HIDE: i32 = 110;
    const ID_STATUS: i32 = 111;
    const ID_CONFIRM: i32 = 112;
    const ID_CANCEL: i32 = 113;
    const ID_NOW: i32 = 114;
    const ID_WARN: i32 = 115;
    const ID_DRIVE: i32 = 116;
    const ID_SPEAK: i32 = 117;
    const ID_TALK: i32 = 118;
    const ID_DIAG: i32 = 119;
    const ID_HOTKEY: i32 = 120;
    const ID_SAVE_HOTKEY: i32 = 121;
    const ID_NOTE: i32 = 122;
    const ID_PRACTICE: i32 = 123;
    const ID_LIVE: i32 = 124;
    const ID_SETTINGS: i32 = 125;
    const ID_HINT: i32 = 126;
    const ID_MODE_NOTE: i32 = 127;
    const ID_MODE_DRY: i32 = 131;
    const ID_MODE_BG: i32 = 132;
    const ID_MODE_GUIDE: i32 = 133;
    const ID_MODE_DRIVE: i32 = 134;
    const ID_APP_LABEL: i32 = 135;
    const ID_STEPS: i32 = 136;
    const ID_EMPTY: i32 = 137;
    const ID_MENU_GO: usize = 301;
    const ID_MENU_STOP: usize = 302;
    const ID_MENU_SETTINGS: usize = 303;
    const ID_MENU_ABOUT: usize = 304;
    const ID_TRAY_OPEN: usize = 201;
    const ID_TRAY_QUIT: usize = 202;
    const ID_TRAY_SETTINGS: usize = 203;
    const TIMER: usize = 1;

    // Mac Theme.swift, stored as COLORREF (0x00BBGGRR).
    const INK: COLORREF = COLORREF(0x001C1715);
    const INK2: COLORREF = COLORREF(0x006C605A);
    const SURFACE: COLORREF = COLORREF(0x00FFFFFF);
    const SUNKEN: COLORREF = COLORREF(0x00F5F3F2);
    const CANOPY: COLORREF = COLORREF(0x003362FF);
    const WHITE: COLORREF = COLORREF(0x00FFFFFF);

    enum Command {
        Submit {
            text: String,
            mode: Mode,
            private: Option<String>,
            provider: String,
            hide_password_managers: bool,
            allow_drive: bool,
        },
        Talk,
        Live,
        LiveStop,
        Stop,
        Confirm { id: String, approved: bool },
        Quit,
    }

    enum Note {
        Line(String),
        Confirm { id: String, summary: String, seconds: f64 },
        Warn(String),
        Status(String),
    }

    pub fn run() -> Result<(), String> {
        win::init()?;
        win::overlay::start()?;
        let (commands, command_rx) = mpsc::channel();
        let (events, event_rx) = mpsc::channel();
        thread::spawn(move || worker(command_rx, events));
        unsafe { ui(commands, event_rx) }
    }

    fn worker(commands: Receiver<Command>, events: Sender<Note>) {
        if let Err(error) = win::init() {
            let _ = events.send(Note::Line(format!("error: {error}")));
            return;
        }
        let monitor = match win::monitor::Monitor::start() {
            Ok(monitor) => monitor,
            Err(error) => {
                let _ = events.send(Note::Line(format!("error: {error}")));
                return;
            }
        };
        let mut brain: Option<Brain> = None;
        let mut host: Option<Host<freefall_client_core::transport::WsTransport>> = None;
        let mut consented = false;
        let mut provider_running = String::new();
        let mut task_started = Instant::now();
        let _ = events.send(Note::Status("Ready".into()));
        loop {
            match commands.recv_timeout(Duration::from_millis(40)) {
                Ok(Command::Quit) => break,
                Ok(Command::Stop) => {
                    win::voice::stop_speaking();
                    if let Some(host) = host.as_mut() {
                        match host.stop() {
                            Ok(lines) => report(&events, lines),
                            Err(error) => {
                                win::overlay::set_state("error");
                                let _ = events.send(Note::Line(format!("error: {error}")));
                            }
                        }
                    }
                    let _ = events.send(Note::Status("Stopped".into()));
                }
                Ok(Command::Confirm { id, approved }) => {
                    if let Some(host) = host.as_mut()
                        && let Err(error) = host.reply_confirm(&id, approved)
                    {
                        let _ = events.send(Note::Line(format!("error: {error}")));
                    }
                }
                Ok(Command::Submit {
                    text,
                    mode,
                    private,
                    provider,
                    hide_password_managers,
                    allow_drive,
                }) => {
                    if brain.is_none() || provider_running != provider {
                        host = None;
                        match Brain::start(&provider) {
                            Ok(started) => {
                                let _ = events.send(Note::Line(format!("brain: {}", started.url)));
                                brain = Some(started);
                                provider_running = provider.clone();
                                consented = false;
                            }
                            Err(error) => {
                                let _ = events.send(Note::Line(format!("error: {error}")));
                                continue;
                            }
                        }
                    }
                    let Some(started) = brain.as_ref() else { continue };
                    if win::probe::foreground_is_elevated() {
                        let _ = events.send(Note::Warn(
                            "An administrator window is in front. Esc and clicks may not reach Freefall.".into(),
                        ));
                    }
                    if let Err(error) = submit(
                        &mut host,
                        &started.url,
                        Some(started.token.clone()),
                        mode,
                        private,
                        &text,
                        hide_password_managers,
                        allow_drive,
                        &mut consented,
                        &monitor,
                        &events,
                    ) {
                        let _ = events.send(Note::Line(format!("error: {error}")));
                                win::overlay::set_state("error");
                        let _ = events.send(Note::Status("Ready".into()));
                    } else {
                        let _ = events.send(Note::Status("Working".into()));
                        task_started = Instant::now();
                    }
                }
                Ok(Command::Talk) => {
                    if !talk_keys_down() {
                        let _ = events.send(Note::Line("hold the talk shortcut to open the microphone".into()));
                        continue;
                    }
                    let _ = events.send(Note::Status("Listening".into()));
                    win::overlay::set_state("listening");
                    let recorded = win::voice::record_while(15000, || !talk_keys_down());
                    match recorded.and_then(|pcm| win::voice::recognize(&pcm)) {
                        Ok(text) => {
                            let _ = events.send(Note::Line(format!("heard: {text}")));
                            if brain.is_none() {
                                match Brain::start("fake:demo") {
                                    Ok(started) => {
                                        brain = Some(started);
                                        provider_running = "fake:demo".into();
                                    }
                                    Err(error) => {
                                        let _ = events.send(Note::Line(format!("error: {error}")));
                                    }
                                }
                            }
                            if let Some(started) = brain.as_ref() {
                                let token = started.token.clone();
                                if let Err(error) = submit(
                                    &mut host,
                                    &started.url,
                                    Some(token),
                                    Mode::DryRun,
                                    None,
                                    &text,
                                    true,
                                    false,
                                    &mut consented,
                                    &monitor,
                                    &events,
                                ) {
                                    let _ = events.send(Note::Line(format!("error: {error}")));
                                }
                            }
                        }
                        Err(error) => {
                            let _ = events.send(Note::Line(format!("error: {error}")));
                        }
                    }
                    win::overlay::set_state("idle");
                }
                Ok(Command::Live) => {
                    if let Err(error) = run_live(&mut brain, &mut host, &mut provider_running, &mut consented, &monitor, &events, &commands) {
                        let _ = events.send(Note::Line(format!("error: {error}")));
                    }
                }
                Ok(Command::LiveStop) => {
                    win::voice::stop_speaking();
                    if let Some(host) = host.as_mut() {
                        let _ = host.live_stop();
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            let mut drop_host = false;
            if let Some(session) = host.as_mut() {
                match session.poll(Duration::from_millis(20)) {
                    Ok(lines) => {
                        for event in &lines {
                            if let HostEvent::Task { state, .. } = event
                                && matches!(state.as_str(), "done" | "stopped")
                            {
                                let _ = remember_task(state, task_started.elapsed().as_secs_f64());
                            }
                        }
                        report(&events, lines);
                    }
                    Err(error) => {
                        win::overlay::set_state("error");
                        let _ = events.send(Note::Line(format!("error: {error}")));
                        drop_host = true;
                    }
                }
            }
            if drop_host {
                host = None;
            }
        }
    }

    struct Brain {
        child: std::process::Child,
        url: String,
        token: String,
    }

    impl Brain {
        fn start(provider: &str) -> Result<Self, String> {
            let port = free_port()?;
            let python = std::env::var("FREEFALL_PYTHON").unwrap_or_else(|_| {
                let local = std::path::Path::new(".venv/Scripts/python.exe");
                if local.exists() {
                    local.display().to_string()
                } else {
                    "python".into()
                }
            });
            let mut command = std::process::Command::new(python);
            let token = freefall_client_core::owner::random_hex()?;
            command.args([
                "-m",
                "freefall.cli",
                "serve",
                "--port",
                &port.to_string(),
                "--provider",
                provider,
                "--only-named-hosted",
            ]);
            command.env(freefall_client_core::owner::TOKEN_ENV, &token);
            if let Some(env) = key_env(provider)
                && let Some(secret) = credentials::load("Freefall/api-key")
            {
                command.env(env, secret);
            }
            let mut child = command.spawn().map_err(|e| format!("cannot start the brain: {e}"))?;
            let addr = format!("127.0.0.1:{port}");
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                if freefall_windows::brain::listening(addr.parse().unwrap()) {
                    return Ok(Self {
                        child,
                        url: format!("ws://127.0.0.1:{port}/v1/session"),
                        token,
                    });
                }
                if child.try_wait().ok().flatten().is_some() {
                    return Err("the brain exited before it listened".into());
                }
                thread::sleep(Duration::from_millis(200));
            }
            let _ = child.kill();
            Err("the brain did not start listening".into())
        }
    }

    impl Drop for Brain {
        fn drop(&mut self) {
            let _ = self.child.kill();
        }
    }

    fn free_port() -> Result<u16, String> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        listener.local_addr().map(|addr| addr.port()).map_err(|e| e.to_string())
    }

    fn key_env(provider: &str) -> Option<&'static str> {
        match provider.split(':').next().unwrap_or(provider) {
            "openai" => Some("OPENAI_API_KEY"),
            "anthropic" => Some("ANTHROPIC_API_KEY"),
            "gemini" => Some("GEMINI_API_KEY"),
            "openrouter" => Some("OPENROUTER_API_KEY"),
            _ => None,
        }
    }

    fn submit(
        host: &mut Option<Host<freefall_client_core::transport::WsTransport>>,
        brain_url: &str,
        owner_token: Option<String>,
        mode: Mode,
        private: Option<String>,
        text: &str,
        hide_password_managers: bool,
        allow_drive: bool,
        consented: &mut bool,
        monitor: &win::monitor::Monitor,
        events: &Sender<Note>,
    ) -> Result<(), String> {
        if mode == Mode::Drive && !allow_drive {
            return Err("Drive stays closed until Allow Drive is on".into());
        }
        let target = match &private {
            Some(name) => Some(win::find_target(name)?),
            None => None,
        };
        let backends = if let Some(target) = target {
            win::backends(Some(target), mode == Mode::Background)?
        } else {
            win::backends(None, false)?
        };
        let displays = backends.capture.displays();
        let display = win::probe::display_under_pointer(&displays);
        let mut options = HostOptions::new(freefall_windows::CLIENT_NAME, brain_url);
        options.mode = mode;
        options.private = private;
        options.target = target;
        options.ask_confirm = true;
        options.hide_password_managers = hide_password_managers;
        options.display = Some(display);
        options.owner_token = owner_token;
        options.allow_drive = allow_drive;
        options.draw = true;
        options.live = false;
        let monitor_rx = monitor as *const win::monitor::Monitor;
        let (mut opened, lines) = Host::connect(options, backends, Box::new(move || unsafe { (*monitor_rx).drain() }))?;
        let disclosure = lines.iter().find_map(|event| match event {
            HostEvent::Connected { disclosure, .. } => Some(disclosure.clone()),
            _ => None,
        });
        report(events, lines);
        if !*consented {
            let line = disclosure.unwrap_or_else(|| "Freefall will send the screen to the brain.".into());
            let answer = unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(wide(&format!("{line}\n\nSend the screen and start?")).as_ptr()),
                    w!("Freefall"),
                    MB_YESNO | MB_ICONQUESTION,
                )
            };
            if answer != IDYES {
                return Err("no screen sent: you did not accept".into());
            }
            *consented = true;
        }
        let lines = opened.submit(text)?;
        report(events, lines);
        *host = Some(opened);
        Ok(())
    }

    fn run_live(
        brain: &mut Option<Brain>,
        host: &mut Option<Host<freefall_client_core::transport::WsTransport>>,
        provider_running: &mut String,
        consented: &mut bool,
        monitor: &win::monitor::Monitor,
        events: &Sender<Note>,
        commands: &Receiver<Command>,
    ) -> Result<(), String> {
        let provider = "fake:demo";
        if brain.is_none() || provider_running != provider {
            *host = None;
            let started = Brain::start(provider)?;
            let _ = events.send(Note::Line(format!("brain: {}", started.url)));
            *brain = Some(started);
            *provider_running = provider.into();
            *consented = false;
        }
        let started = brain.as_ref().ok_or("brain missing")?;
        let backends = win::backends(None, false)?;
        let displays = backends.capture.displays();
        let display = win::probe::display_under_pointer(&displays);
        let mut options = HostOptions::new(freefall_windows::CLIENT_NAME, &started.url);
        options.mode = Mode::DryRun;
        options.ask_confirm = true;
        options.display = Some(display);
        options.owner_token = Some(started.token.clone());
        options.draw = true;
        options.live = true;
        let monitor_rx = monitor as *const win::monitor::Monitor;
        let (mut opened, lines) = Host::connect(options, backends, Box::new(move || unsafe { (*monitor_rx).drain() }))?;
        report(events, lines);
        if !*consented {
            let answer = unsafe {
                MessageBoxW(
                    None,
                    w!("Live sends the screen and microphone to the brain. Start?"),
                    w!("Freefall"),
                    MB_YESNO | MB_ICONQUESTION,
                )
            };
            if answer != IDYES {
                return Err("no screen sent: you did not accept".into());
            }
            *consented = true;
        }
        opened.live_start_with(true, Some("fake:live"))?;
        let _ = events.send(Note::Line("live on".into()));
        let _ = events.send(Note::Status("Live".into()));
        loop {
            match commands.try_recv() {
                Ok(Command::LiveStop) | Ok(Command::Stop) | Ok(Command::Quit) => break,
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
            static mut SENT_FILE: bool = false;
            let pcm = if let Ok(path) = std::env::var("FREEFALL_LIVE_PCM") {
                if unsafe { SENT_FILE } {
                    if std::env::var_os("FREEFALL_LIVE_BARGE").is_some()
                        && std::env::temp_dir().join("freefall-voice.txt").exists()
                    {
                        let mut loud_pcm = Vec::with_capacity(9600);
                        for _ in 0..4800 {
                            loud_pcm.extend_from_slice(&8000i16.to_le_bytes());
                        }
                        loud_pcm
                    } else {
                        vec![0u8; 9600]
                    }
                } else {
                    unsafe { SENT_FILE = true };
                    let mut bytes = std::fs::read(path).unwrap_or_default();
                    bytes.extend(std::iter::repeat(0).take(24_000));
                    bytes
                }
            } else {
                win::voice::record_ms(200).unwrap_or_default()
            };
            if loud(&pcm) {
                win::voice::stop_speaking();
            }
            if !pcm.is_empty() {
                opened.send_audio(&pcm)?;
            }
            let lines = opened.poll(Duration::from_millis(20))?;
            report(events, lines);
        }
        win::voice::stop_speaking();
        let _ = opened.live_stop();
        *host = Some(opened);
        let _ = events.send(Note::Line("live off".into()));
        Ok(())
    }

    fn loud(pcm: &[u8]) -> bool {
        if pcm.len() < 4 {
            return false;
        }
        let mut sum = 0f64;
        let mut count = 0f64;
        for sample in pcm.chunks_exact(2) {
            let value = i16::from_le_bytes([sample[0], sample[1]]) as f64 / 32768.0;
            sum += value * value;
            count += 1.0;
        }
        (sum / count).sqrt() > 0.02
    }

    fn report(events: &Sender<Note>, lines: Vec<HostEvent>) {
        for event in lines {
            let note = match event {
                HostEvent::Connected { session, brain, disclosure } => {
                    Note::Line(format!("session {session} with {brain}\n{disclosure}"))
                }
                HostEvent::Label(label) => {
                    let state = match label.as_str() {
                        "Listening" if win::overlay::state() == "done" => "done",
                        "Listening" => "idle",
                        "Thinking" => "thinking",
                        "Working" => "working",
                        "Paused" | "Waiting for you" => "paused",
                        "Done" => "done",
                        _ => "idle",
                    };
                    win::overlay::set_state(state);
                    Note::Line(format!("label: {label}"))
                }
                HostEvent::Say(text) => Note::Line(format!("say: {text}")),
                HostEvent::Task { state, title } => {
                    let _ = events.send(Note::Status(format!("{state}: {title}")));
                    if state == "done" {
                        win::overlay::set_state("done");
                    } else if state == "stopped" {
                        win::overlay::set_state("paused");
                    }
                    Note::Line(format!("task {state}: {title}"))
                }
                HostEvent::Confirm { id, summary, countdown_s } => Note::Confirm {
                    id,
                    summary,
                    seconds: countdown_s,
                },
                HostEvent::Point { shape, .. } => Note::Line(format!("point: {shape}")),
                HostEvent::Show(line) => {
                    let hide = win::probe::password_field_rects().unwrap_or_default();
                    win::overlay::show_line(&line, &hide);
                    Note::Line(format!("show: {line}"))
                }
                HostEvent::Voice(pcm) => {
                    let _ = win::voice::play_pcm(&pcm);
                    Note::Line("voice".into())
                }
                HostEvent::Error { code, message } => {
                    win::overlay::set_state("error");
                    Note::Line(format!("error {code}: {message}"))
                }
                HostEvent::Command { id, ok, error } => Note::Line(format!("{id} ok={ok} {}", error.unwrap_or_default())),
                HostEvent::Stopped => {
                    let _ = events.send(Note::Status("Stopped".into()));
                    win::overlay::set_state("paused");
                    Note::Line("stopped".into())
                }
                HostEvent::Log(line) => Note::Line(format!("log: {line}")),
            };
            let _ = events.send(note);
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn remember_task(state: &str, seconds: f64) -> Result<(), String> {
        let dir = std::env::var("USERPROFILE").map_err(|_| "no profile".to_string())?;
        let path = std::path::Path::new(&dir).join(".freefall").join("windows-history.jsonl");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let line = format!("{{\"state\":\"{state}\",\"seconds\":{seconds:.1}}}\n");
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| e.to_string())?;
        file.write_all(line.as_bytes()).map_err(|e| e.to_string())
    }

    fn write_diagnostic() -> Result<std::path::PathBuf, String> {
        let dir = std::env::var("USERPROFILE").map_err(|_| "no profile".to_string())?;
        let path = std::path::Path::new(&dir).join(".freefall").join("windows-diagnostic.txt");
        let text = format!(
            "Freefall Windows app\n{}\nDrive stays off until Allow Drive.\n",
            win::voice::local_note()
        );
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        Ok(path)
    }

    unsafe fn ui(commands: Sender<Command>, events: Receiver<Note>) -> Result<(), String> {
        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = w!("FreefallApp");
        let brush = CreateSolidBrush(SURFACE);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: brush,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!("Freefall"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            480,
            780,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        STATE.with(|state| {
            *state.borrow_mut() = Some(UiState {
                hwnd,
                commands,
                events,
                confirm: None,
                settings_open: false,
                font: font(-14, 400),
                title: font(-20, 600),
                caption: font(-12, 400),
                surface: CreateSolidBrush(SURFACE),
                sunken: CreateSolidBrush(SUNKEN),
            });
        });
        apply_font(hwnd);
        STATE.with(|state| {
            if let Some(state) = state.borrow().as_ref() {
                BRUSHES.with(|brushes| brushes.set((state.surface.0 as isize, state.sunken.0 as isize)));
            }
        });
        add_tray(hwnd);
        add_menu(hwnd);
        SetTimer(Some(hwnd), TIMER, 50, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).into() {
            if message.message == WM_KEYDOWN && message.wParam.0 == 0x0D {
                let focus = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus();
                if focus == GetDlgItem(Some(hwnd), ID_ASK).unwrap_or_default() {
                    send_submit(hwnd);
                    continue;
                }
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        Ok(())
    }

    unsafe fn font(height: i32, weight: i32) -> HFONT {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            windows::Win32::Graphics::Gdi::FONT_CHARSET(1),
            windows::Win32::Graphics::Gdi::FONT_OUTPUT_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_CLIP_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_QUALITY(5),
            0,
            w!("Segoe UI Variable Text"),
        )
    }

    struct Pending {
        id: String,
        until: Instant,
    }

    struct UiState {
        hwnd: HWND,
        commands: Sender<Command>,
        events: Receiver<Note>,
        confirm: Option<Pending>,
        font: HFONT,
        title: HFONT,
        caption: HFONT,
        settings_open: bool,
        surface: HBRUSH,
        sunken: HBRUSH,
    }

    thread_local! {
        static STATE: std::cell::RefCell<Option<UiState>> = const { std::cell::RefCell::new(None) };
        static BRUSHES: std::cell::Cell<(isize, isize)> = const { std::cell::Cell::new((0, 0)) };
        static MODE: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    }

    unsafe fn apply_font(hwnd: HWND) {
        STATE.with(|state| {
            let state = state.borrow();
            let Some(state) = state.as_ref() else { return };
            for id in [
                ID_ASK, ID_MODE, ID_APP, ID_GO, ID_STOP, ID_LOG, ID_KEY, ID_SAVE, ID_PROVIDER, ID_HIDE, ID_STATUS, ID_CONFIRM,
                ID_CANCEL, ID_NOW, ID_WARN, ID_DRIVE, ID_SPEAK, ID_TALK, ID_DIAG, ID_HOTKEY, ID_SAVE_HOTKEY, ID_NOTE, ID_PRACTICE,
                ID_LIVE, ID_SETTINGS, ID_MODE_DRY, ID_MODE_BG, ID_MODE_GUIDE, ID_MODE_DRIVE, ID_APP_LABEL,
            ] {
                let control = GetDlgItem(Some(hwnd), id).unwrap_or_default();
                SendMessageW(control, WM_SETFONT, Some(WPARAM(state.font.0 as usize)), Some(LPARAM(1)));
            }
            for id in [ID_HINT, ID_MODE_NOTE, ID_STATUS] {
                let control = GetDlgItem(Some(hwnd), id).unwrap_or_default();
                SendMessageW(control, WM_SETFONT, Some(WPARAM(state.caption.0 as usize)), Some(LPARAM(1)));
            }
        });
    }

    unsafe fn drain_events() {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let Some(state) = state.as_mut() else { return };
            while let Ok(note) = state.events.try_recv() {
                match note {
                    Note::Line(line) if line.starts_with("say: ") => {
                        append_log(state.hwnd, &line);
                        let speak = GetDlgItem(Some(state.hwnd), ID_SPEAK).unwrap_or_default();
                        if SendMessageW(speak, BM_GETCHECK, None, None).0 == 1 {
                            let _ = win::voice::speak(line.trim_start_matches("say: "));
                        }
                    }
                    Note::Line(line) => append_log(state.hwnd, &line),
                    Note::Status(text) => set_text(state.hwnd, ID_STATUS, &text),
                    Note::Warn(text) => {
                        set_text(state.hwnd, ID_WARN, &text);
                        let _ = ShowWindow(GetDlgItem(Some(state.hwnd), ID_WARN).unwrap_or_default(), SW_SHOW);
                    }
                    Note::Confirm { id, summary, seconds } => {
                        set_text(state.hwnd, ID_CONFIRM, &format!("{summary}  ({seconds:.0}s)"));
                        show_confirm(state.hwnd, true);
                        state.confirm = Some(Pending {
                            id,
                            until: Instant::now() + Duration::from_secs_f64(seconds.max(1.0)),
                        });
                    }
                }
            }
            if let Some(pending) = &state.confirm {
                let left = pending.until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    let id = pending.id.clone();
                    state.confirm = None;
                    let _ = state.commands.send(Command::Confirm { id, approved: false });
                    show_confirm(state.hwnd, false);
                    append_log(state.hwnd, "confirm timed out: not executed");
                } else {
                    let current = text_of(state.hwnd, ID_CONFIRM);
                    let summary = current.split("  (").next().unwrap_or(&current).to_string();
                    set_text(
                        state.hwnd,
                        ID_CONFIRM,
                        &format!("{summary}  ({:.0}s)", left.as_secs_f64().ceil()),
                    );
                }
            }
        });
    }

    unsafe fn show_confirm(hwnd: HWND, show: bool) {
        let flag = if show { SW_SHOW } else { SW_HIDE };
        for id in [ID_CONFIRM, ID_CANCEL, ID_NOW] {
            let _ = ShowWindow(GetDlgItem(Some(hwnd), id).unwrap_or_default(), flag);
        }
    }

    unsafe fn append_log(hwnd: HWND, line: &str) {
        let log = GetDlgItem(Some(hwnd), ID_LOG).unwrap_or_default();
        for part in line.lines() {
            let text = wide(part);
            SendMessageW(log, LB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize)));
        }
        let count = SendMessageW(log, LB_GETCOUNT, None, None).0;
        if count > 0 {
            SendMessageW(log, LB_SETTOPINDEX, Some(WPARAM((count - 1) as usize)), None);
            let _ = ShowWindow(GetDlgItem(Some(hwnd), ID_EMPTY).unwrap_or_default(), SW_HIDE);
        }
    }

    unsafe fn set_text(hwnd: HWND, id: i32, text: &str) {
        let control = GetDlgItem(Some(hwnd), id).unwrap_or_default();
        let wide = wide(text);
        let _ = SetWindowTextW(control, PCWSTR(wide.as_ptr()));
    }

    unsafe fn add_tray(hwnd: HWND) {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        let tip = wide("Freefall");
        for (slot, ch) in data.szTip.iter_mut().zip(tip.iter()) {
            *slot = *ch;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_CREATE => {
                create_controls(hwnd);
                LRESULT(0)
            }
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            WM_DRAWITEM => {
                let item = &*(lparam.0 as *const DRAWITEMSTRUCT);
                draw_button(hwnd, item);
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
                let id = GetDlgCtrlID(HWND(lparam.0 as *mut _));
                let sunken = matches!(id, ID_ASK | ID_APP | ID_KEY | ID_HOTKEY | ID_LOG | ID_MODE | ID_PROVIDER);
                SetBkMode(hdc, if sunken { windows::Win32::Graphics::Gdi::OPAQUE } else { TRANSPARENT });
                SetTextColor(hdc, if matches!(id, ID_HINT | ID_MODE_NOTE | ID_STATUS | ID_NOTE | ID_APP_LABEL) { INK2 } else { INK });
                windows::Win32::Graphics::Gdi::SetBkColor(hdc, if sunken { SUNKEN } else { SURFACE });
                let (surface, sunken_brush) = BRUSHES.with(|brushes| brushes.get());
                LRESULT(if sunken { sunken_brush } else { surface })
            }
            WM_TIMER => {
                drain_events();
                poll_talk();
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xffff) as i32;
                if id == ID_GO {
                    send_submit(hwnd);
                } else if id == ID_STOP {
                    STATE.with(|state| {
                        if let Some(state) = state.borrow().as_ref() {
                            let _ = state.commands.send(Command::Stop);
                        }
                    });
                    win::overlay::clear();
                } else if id == ID_TALK {
                    STATE.with(|state| {
                        if let Some(state) = state.borrow().as_ref() {
                            let _ = state.commands.send(Command::Talk);
                        }
                    });
                } else if id == ID_LIVE {
                    STATE.with(|state| {
                        if let Some(state) = state.borrow().as_ref() {
                            let command = if text_of(hwnd, ID_LIVE) == "Stop Live" {
                                Command::LiveStop
                            } else {
                                Command::Live
                            };
                            let _ = state.commands.send(command);
                        }
                    });
                } else if id == ID_PRACTICE {
                    let practice = wide("scroll down");
                    let _ = SetWindowTextW(GetDlgItem(Some(hwnd), ID_ASK).unwrap_or_default(), PCWSTR(practice.as_ptr()));
                    SendMessageW(GetDlgItem(Some(hwnd), ID_MODE).unwrap_or_default(), CB_SETCURSEL, Some(WPARAM(0)), None);
                    MODE.with(|mode| mode.set(0));
                    refresh_mode(hwnd);
                    send_submit(hwnd);
                } else if id == ID_SETTINGS {
                    toggle_settings(hwnd);
                } else if id as usize == ID_MENU_GO {
                    send_submit(hwnd);
                } else if id as usize == ID_MENU_STOP {
                    STATE.with(|state| {
                        if let Some(state) = state.borrow().as_ref() {
                            let _ = state.commands.send(Command::Stop);
                        }
                    });
                    win::overlay::clear();
                } else if id as usize == ID_MENU_SETTINGS || id as usize == ID_TRAY_SETTINGS {
                    let open = STATE.with(|state| state.borrow().as_ref().map(|state| state.settings_open).unwrap_or(false));
                    if !open {
                        toggle_settings(hwnd);
                    }
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                } else if id as usize == ID_MENU_ABOUT {
                    let text = wide("Freefall plans a task and shows each step. Esc twice stops.");
                    let caption = wide("Freefall");
                    let _ = MessageBoxW(Some(hwnd), PCWSTR(text.as_ptr()), PCWSTR(caption.as_ptr()), MB_OK);
                } else if id == ID_ASK {
                    let code = ((wparam.0 >> 16) & 0xffff) as u32;
                    if code == 0x0100 && text_of(hwnd, ID_ASK) == "Ask Freefall to do something" {
                        set_text(hwnd, ID_ASK, "");
                    } else if code == 0x0200 && text_of(hwnd, ID_ASK).trim().is_empty() {
                        set_text(hwnd, ID_ASK, "Ask Freefall to do something");
                    }
                } else if matches!(id, ID_MODE_DRY | ID_MODE_BG | ID_MODE_GUIDE | ID_MODE_DRIVE) {
                    let index = match id {
                        ID_MODE_BG => 1,
                        ID_MODE_GUIDE => 2,
                        ID_MODE_DRIVE => 3,
                        _ => 0,
                    };
                    MODE.with(|mode| mode.set(index));
                    SendMessageW(GetDlgItem(Some(hwnd), ID_MODE).unwrap_or_default(), CB_SETCURSEL, Some(WPARAM(index as usize)), None);
                    refresh_mode(hwnd);
                } else if id == ID_DRIVE {
                    refresh_mode(hwnd);
                } else if id == ID_SAVE_HOTKEY {
                    match save_hotkey(&text_of(hwnd, ID_HOTKEY)) {
                        Ok(()) => append_log(hwnd, "shortcut saved"),
                        Err(error) => append_log(hwnd, &error),
                    }
                } else if id == ID_DIAG {
                    match write_diagnostic() {
                        Ok(path) => append_log(hwnd, &format!("diagnostic: {}", path.display())),
                        Err(error) => append_log(hwnd, &error),
                    }
                } else if id == ID_SAVE {
                    save_key(hwnd);
                } else if id == ID_CANCEL || id == ID_NOW {
                    answer_confirm(id == ID_NOW);
                } else if id as usize == ID_TRAY_OPEN {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                } else if id as usize == ID_TRAY_QUIT {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_TRAY => {
                let mouse = lparam.0 as u32;
                if mouse == WM_LBUTTONUP {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                } else if mouse == WM_RBUTTONUP {
                    tray_menu(hwnd);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_DESTROY => {
                let data = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: 1,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                STATE.with(|state| {
                    if let Some(state) = state.borrow().as_ref() {
                        let _ = state.commands.send(Command::Quit);
                        let _ = DeleteObject(state.font.into());
                        let _ = DeleteObject(state.title.into());
                        let _ = DeleteObject(state.caption.into());
                        let _ = DeleteObject(state.surface.into());
                        let _ = DeleteObject(state.sunken.into());
                    }
                });
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe fn paint(hwnd: HWND) {
        let mut paint = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
        let hdc = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut paint);
        let mut rect = RECT::default();
        let _ = GetClientRect(hwnd, &mut rect);
        let surface = CreateSolidBrush(SURFACE);
        let _ = FillRect(hdc, &rect, surface);
        let _ = DeleteObject(surface.into());
        let settings = STATE.with(|state| state.borrow().as_ref().map(|state| state.settings_open).unwrap_or(false));
        if !settings {
            let track = RECT { left: 12, top: 108, right: rect.right - 12, bottom: 140 };
            let sunken = CreateSolidBrush(SUNKEN);
            let _ = FillRect(hdc, &track, sunken);
            let _ = DeleteObject(sunken.into());
        }
        let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &paint);
    }

    unsafe fn add_menu(hwnd: HWND) {
        let menu = CreateMenu().unwrap_or_default();
        let task = CreatePopupMenu().unwrap_or_default();
        let view = CreatePopupMenu().unwrap_or_default();
        let help = CreatePopupMenu().unwrap_or_default();
        let _ = AppendMenuW(task, MF_STRING, ID_MENU_GO, w!("&Go\tEnter"));
        let _ = AppendMenuW(task, MF_STRING, ID_MENU_STOP, w!("&Stop"));
        let _ = AppendMenuW(view, MF_STRING, ID_MENU_SETTINGS, w!("&Settings"));
        let _ = AppendMenuW(help, MF_STRING, ID_MENU_ABOUT, w!("&About Freefall"));
        let _ = AppendMenuW(menu, MF_POPUP, task.0 as usize, w!("&Task"));
        let _ = AppendMenuW(menu, MF_POPUP, view.0 as usize, w!("&View"));
        let _ = AppendMenuW(menu, MF_POPUP, help.0 as usize, w!("&Help"));
        let _ = SetMenu(hwnd, Some(menu));
    }

    unsafe fn tray_menu(hwnd: HWND) {
        let menu = CreatePopupMenu().unwrap_or_default();
        let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_OPEN, w!("Open Freefall"));
        let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_SETTINGS, w!("Settings"));
        let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_QUIT, w!("Quit"));
        let mut point = windows::Win32::Foundation::POINT::default();
        let _ = GetCursorPos(&mut point);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, Some(0), hwnd, None);
        let _ = DestroyMenu(menu);
    }

    unsafe fn answer_confirm(approved: bool) {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let Some(state) = state.as_mut() else { return };
            if let Some(pending) = state.confirm.take() {
                let _ = state.commands.send(Command::Confirm {
                    id: pending.id,
                    approved,
                });
            }
            show_confirm(state.hwnd, false);
        });
    }

    unsafe fn create_controls(hwnd: HWND) {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let child = |class, text: PCWSTR, style, x, y, w, h, id| {
            let _ = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                text,
                WS_CHILD | WS_VISIBLE | style,
                x,
                y,
                w,
                h,
                Some(hwnd),
                Some(HMENU(id as isize as *mut _)),
                Some(instance.into()),
                None,
            );
        };
        let owner = WINDOW_STYLE(BS_OWNERDRAW as u32);
        child(w!("STATIC"), w!("Ready"), WINDOW_STYLE::default(), 12, 12, 200, 16, ID_STATUS);
        child(
            w!("EDIT"),
            w!("Ask Freefall to do something"),
            WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            12,
            36,
            440,
            32,
            ID_ASK,
        );
        let cue = wide("Ask Freefall to do something");
        SendMessageW(
            GetDlgItem(Some(hwnd), ID_ASK).unwrap_or_default(),
            0x1501,
            Some(WPARAM(1)),
            Some(LPARAM(cue.as_ptr() as isize)),
        );
        child(w!("STATIC"), w!("Hold the talk shortcut to speak. Esc twice stops."), WINDOW_STYLE::default(), 12, 76, 440, 16, ID_HINT);
        child(
            w!("COMBOBOX"),
            w!(""),
            WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_VSCROLL,
            0,
            0,
            1,
            160,
            ID_MODE,
        );
        let _ = ShowWindow(GetDlgItem(Some(hwnd), ID_MODE).unwrap_or_default(), SW_HIDE);
        child(w!("BUTTON"), w!("Dry-run"), owner, 16, 108, 104, 32, ID_MODE_DRY);
        child(w!("BUTTON"), w!("Background"), owner, 124, 108, 112, 32, ID_MODE_BG);
        child(w!("BUTTON"), w!("Guide"), owner, 240, 108, 96, 32, ID_MODE_GUIDE);
        child(w!("BUTTON"), w!("Drive"), owner, 340, 108, 96, 32, ID_MODE_DRIVE);
        child(w!("STATIC"), w!("Shows what it would do. Nothing is clicked."), WINDOW_STYLE::default(), 12, 148, 440, 16, ID_MODE_NOTE);
        child(w!("STATIC"), w!("App"), WINDOW_STYLE::default(), 12, 176, 36, 20, ID_APP_LABEL);
        child(w!("EDIT"), w!(""), WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 52, 172, 180, 32, ID_APP);
        child(w!("BUTTON"), w!("Go"), owner, 248, 172, 96, 32, ID_GO);
        child(w!("BUTTON"), w!("Stop"), owner, 352, 172, 100, 32, ID_STOP);
        child(w!("STATIC"), w!(""), WINDOW_STYLE::default(), 12, 212, 440, 16, ID_WARN);
        child(w!("STATIC"), w!("Steps"), WINDOW_STYLE::default(), 12, 236, 80, 16, ID_STEPS);
        child(w!("LISTBOX"), w!(""), WS_VSCROLL | WS_BORDER, 12, 256, 440, 240, ID_LOG);
        child(w!("STATIC"), w!("Steps appear here."), WINDOW_STYLE::default(), 24, 268, 200, 16, ID_EMPTY);
        child(w!("STATIC"), w!(""), WINDOW_STYLE::default(), 12, 512, 220, 28, ID_CONFIRM);
        child(w!("BUTTON"), w!("Cancel"), owner, 248, 512, 96, 32, ID_CANCEL);
        child(w!("BUTTON"), w!("Do it"), owner, 352, 512, 100, 32, ID_NOW);
        child(
            w!("COMBOBOX"),
            w!(""),
            WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_VSCROLL,
            12,
            48,
            160,
            160,
            ID_PROVIDER,
        );
        child(
            w!("EDIT"),
            w!(""),
            WINDOW_STYLE(ES_PASSWORD as u32),
            180,
            48,
            168,
            28,
            ID_KEY,
        );
        child(w!("BUTTON"), w!("Save key"), owner, 356, 48, 96, 32, ID_SAVE);
        child(
            w!("BUTTON"),
            w!("Hide password managers"),
            WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            12,
            100,
            220,
            24,
            ID_HIDE,
        );
        child(w!("BUTTON"), w!("Allow Drive"), WINDOW_STYLE(BS_AUTOCHECKBOX as u32), 12, 132, 160, 24, ID_DRIVE);
        child(w!("BUTTON"), w!("Speak replies"), WINDOW_STYLE(BS_AUTOCHECKBOX as u32), 12, 164, 160, 24, ID_SPEAK);
        child(w!("BUTTON"), w!("Diagnostic"), owner, 12, 196, 120, 32, ID_DIAG);
        child(w!("EDIT"), w!("ctrl+shift+space"), WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 12, 244, 220, 32, ID_HOTKEY);
        child(w!("BUTTON"), w!("Save shortcut"), owner, 240, 244, 140, 32, ID_SAVE_HOTKEY);
        child(
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE::default(),
            12,
            288,
            440,
            80,
            ID_NOTE,
        );
        child(w!("BUTTON"), w!("Hold to talk"), owner, 12, 640, 120, 32, ID_TALK);
        child(w!("BUTTON"), w!("Live"), owner, 140, 640, 80, 32, ID_LIVE);
        child(w!("BUTTON"), w!("Practice"), owner, 228, 640, 104, 32, ID_PRACTICE);
        child(w!("BUTTON"), w!("Settings"), owner, 340, 640, 112, 32, ID_SETTINGS);
        let mode = GetDlgItem(Some(hwnd), ID_MODE).unwrap_or_default();
        for label in ["Dry-run", "Background", "Guide", "Drive"] {
            let text = wide(label);
            SendMessageW(mode, CB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize)));
        }
        SendMessageW(mode, CB_SETCURSEL, Some(WPARAM(0)), None);
        let provider = GetDlgItem(Some(hwnd), ID_PROVIDER).unwrap_or_default();
        for label in ["fake:demo", "fake:scripted", "openai", "anthropic", "gemini", "openrouter", "ollama"] {
            let text = wide(label);
            SendMessageW(provider, CB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize)));
        }
        SendMessageW(provider, CB_SETCURSEL, Some(WPARAM(0)), None);
        let hide = GetDlgItem(Some(hwnd), ID_HIDE).unwrap_or_default();
        SendMessageW(hide, BM_SETCHECK, Some(WPARAM(1)), None);
        let _ = ShowWindow(GetDlgItem(Some(hwnd), ID_WARN).unwrap_or_default(), SW_HIDE);
        show_confirm(hwnd, false);
        let app = GetDlgItem(Some(hwnd), ID_APP).unwrap_or_default();
        let hint = wide("notepad");
        let _ = SetWindowTextW(app, PCWSTR(hint.as_ptr()));
        let note = wide(&win::voice::local_note());
        let _ = SetWindowTextW(GetDlgItem(Some(hwnd), ID_NOTE).unwrap_or_default(), PCWSTR(note.as_ptr()));
        let saved = load_hotkey();
        let saved_w = wide(&saved);
        let _ = SetWindowTextW(GetDlgItem(Some(hwnd), ID_HOTKEY).unwrap_or_default(), PCWSTR(saved_w.as_ptr()));
        refresh_mode(hwnd);
        show_settings(hwnd, false);
    }

    unsafe fn toggle_settings(hwnd: HWND) {
        let open = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let Some(state) = state.as_mut() else { return false };
            state.settings_open = !state.settings_open;
            state.settings_open
        });
        show_settings(hwnd, open);
    }

    unsafe fn show_settings(hwnd: HWND, open: bool) {
        let settings = if open { SW_SHOW } else { SW_HIDE };
        let main = if open { SW_HIDE } else { SW_SHOW };
        for id in [ID_ASK, ID_HINT, ID_STATUS, ID_MODE_DRY, ID_MODE_BG, ID_MODE_GUIDE, ID_MODE_DRIVE, ID_MODE_NOTE, ID_APP, ID_APP_LABEL, ID_GO, ID_STOP, ID_LOG, ID_STEPS] {
            let _ = ShowWindow(GetDlgItem(Some(hwnd), id).unwrap_or_default(), main);
        }
        let empty = if open { SW_HIDE } else { SW_SHOW };
        let _ = ShowWindow(GetDlgItem(Some(hwnd), ID_EMPTY).unwrap_or_default(), empty);
        let flag = settings;
        for id in [ID_PROVIDER, ID_KEY, ID_SAVE, ID_HIDE, ID_DRIVE, ID_SPEAK, ID_DIAG, ID_HOTKEY, ID_SAVE_HOTKEY, ID_NOTE] {
            let _ = ShowWindow(GetDlgItem(Some(hwnd), id).unwrap_or_default(), flag);
        }
        for (id, x, w) in [(ID_TALK, 12, 120), (ID_LIVE, 140, 80), (ID_PRACTICE, 228, 104), (ID_SETTINGS, 340, 112)] {
            let _ = MoveWindow(GetDlgItem(Some(hwnd), id).unwrap_or_default(), x, 640, w, 32, true);
        }
        let label = if open { "Back" } else { "Settings" };
        set_text(hwnd, ID_SETTINGS, label);
        let _ = SetWindowPos(hwnd, None, 0, 0, 480, 780, SWP_NOMOVE | SWP_NOZORDER);
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
    }

    unsafe fn refresh_mode(hwnd: HWND) {
        let index = MODE.with(|mode| mode.get());
        let note = match index {
            1 => "Acts in the named app. Your pointer stays put.",
            2 => "Points only. Nothing is clicked or typed.",
            3 => "Uses your real mouse and keyboard. Move to take over.",
            _ => "Shows what it would do. Nothing is clicked.",
        };
        set_text(hwnd, ID_MODE_NOTE, note);
        let allow = SendMessageW(GetDlgItem(Some(hwnd), ID_DRIVE).unwrap_or_default(), BM_GETCHECK, None, None).0 == 1;
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
            GetDlgItem(Some(hwnd), ID_MODE_DRIVE).unwrap_or_default(),
            allow,
        );
        if !allow && index == 3 {
            SendMessageW(GetDlgItem(Some(hwnd), ID_MODE).unwrap_or_default(), CB_SETCURSEL, Some(WPARAM(0)), None);
            MODE.with(|mode| mode.set(0));
            set_text(hwnd, ID_MODE_NOTE, "Shows what it would do. Nothing is clicked.");
        }
        for id in [ID_MODE_DRY, ID_MODE_BG, ID_MODE_GUIDE, ID_MODE_DRIVE] {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(
                Some(GetDlgItem(Some(hwnd), id).unwrap_or_default()),
                None,
                true,
            );
        }
    }

    unsafe fn draw_button(_hwnd: HWND, item: &DRAWITEMSTRUCT) {
        let id = item.CtlID as i32;
        let mode = MODE.with(|mode| mode.get());
        let selected = (id == ID_MODE_DRY && mode == 0)
            || (id == ID_MODE_BG && mode == 1)
            || (id == ID_MODE_GUIDE && mode == 2)
            || (id == ID_MODE_DRIVE && mode == 3);
        let primary = matches!(id, ID_GO | ID_NOW);
        let fill = if primary {
            CANOPY
        } else if selected {
            SURFACE
        } else {
            SUNKEN
        };
        let brush = CreateSolidBrush(fill);
        let _ = FillRect(item.hDC, &item.rcItem, brush);
        let _ = DeleteObject(brush.into());
        let mut label = [0u16; 64];
        let len = GetWindowTextW(item.hwndItem, &mut label);
        SetBkMode(item.hDC, TRANSPARENT);
        let enabled = windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(item.hwndItem).as_bool();
        SetTextColor(item.hDC, if primary { WHITE } else if enabled { INK } else { INK2 });
        STATE.with(|state| {
            if let Some(state) = state.borrow().as_ref() {
                let _ = SelectObject(item.hDC, state.font.into());
            }
        });
        let mut rect = item.rcItem;
        let format = DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0);
        let _ = windows::Win32::Graphics::Gdi::DrawTextW(item.hDC, &mut label[..len as usize], &mut rect, format);
    }

    unsafe fn text_of(hwnd: HWND, id: i32) -> String {
        let control = GetDlgItem(Some(hwnd), id).unwrap_or_default();
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(control, &mut buf);
        String::from_utf16_lossy(&buf[..len as usize])
    }

    unsafe fn send_submit(hwnd: HWND) {
        send_submit_real(hwnd);
    }

    fn talk_keys_down() -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let spec = load_hotkey();
        let parts: Vec<&str> = spec.split('+').map(str::trim).filter(|part| !part.is_empty()).collect();
        if parts.is_empty() {
            return false;
        }
        parts.iter().all(|part| {
            let vk = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => 0x11,
                "shift" => 0x10,
                "alt" => 0x12,
                "space" => 0x20,
                other if other.len() == 1 => other.as_bytes()[0].to_ascii_uppercase() as i32,
                _ => return false,
            };
            unsafe { GetAsyncKeyState(vk) < 0 }
        })
    }

    fn hotkey_path() -> std::path::PathBuf {
        let root = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
        std::path::Path::new(&root).join(".freefall").join("windows-hotkey.txt")
    }

    fn load_hotkey() -> String {
        std::fs::read_to_string(hotkey_path())
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "ctrl+shift+space".into())
    }

    fn save_hotkey(spec: &str) -> Result<(), String> {
        let spec = spec.trim().to_ascii_lowercase();
        if spec.is_empty() || spec.contains("esc") || spec == "escape" {
            return Err("Esc twice stays the stop shortcut".into());
        }
        let path = hotkey_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, spec).map_err(|e| e.to_string())
    }

    unsafe fn poll_talk() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
        static mut ESC_DOWN: bool = false;
        static mut TALK_DOWN: bool = false;
        let esc = GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0;
        if esc && !ESC_DOWN {
            win::overlay::clear();
            win::voice::stop_speaking();
        }
        ESC_DOWN = esc;
        let down = talk_keys_down();
        if down && !TALK_DOWN {
            STATE.with(|state| {
                if let Some(state) = state.borrow().as_ref() {
                    let _ = state.commands.send(Command::Talk);
                }
            });
        }
        TALK_DOWN = down;
    }

    unsafe fn send_submit_real(hwnd: HWND) {
        let mut text = text_of(hwnd, ID_ASK);
        if text == "Ask Freefall to do something" {
            text.clear();
        }
        let index = MODE.with(|mode| mode.get());
        let mode = match index {
            1 => Mode::Background,
            2 => Mode::Guide,
            3 => Mode::Drive,
            _ => Mode::DryRun,
        };
        let app = text_of(hwnd, ID_APP);
        let private = if mode == Mode::Background {
            if app.trim().is_empty() {
                append_log(hwnd, "Background needs an app name");
                return;
            }
            Some(app.trim().to_string())
        } else {
            None
        };
        let provider_hwnd = GetDlgItem(Some(hwnd), ID_PROVIDER).unwrap_or_default();
        let provider_index = SendMessageW(provider_hwnd, CB_GETCURSEL, None, None).0.max(0) as usize;
        let provider = ["fake:demo", "fake:scripted", "openai", "anthropic", "gemini", "openrouter", "ollama"]
            .get(provider_index)
            .copied()
            .unwrap_or("fake:demo")
            .to_string();
        let hide = GetDlgItem(Some(hwnd), ID_HIDE).unwrap_or_default();
        let hide_password_managers = SendMessageW(hide, BM_GETCHECK, None, None).0 == 1;
        let drive = GetDlgItem(Some(hwnd), ID_DRIVE).unwrap_or_default();
        let allow_drive = SendMessageW(drive, BM_GETCHECK, None, None).0 == 1;
        STATE.with(|state| {
            if let Some(state) = state.borrow().as_ref() {
                let _ = state.commands.send(Command::Submit {
                    text,
                    mode,
                    private,
                    provider,
                    hide_password_managers,
                    allow_drive,
                });
            }
        });
    }

    unsafe fn save_key(hwnd: HWND) {
        let key = text_of(hwnd, ID_KEY);
        if key.is_empty() {
            append_log(hwnd, "key is empty");
            return;
        }
        match credentials::save("Freefall/api-key", &key) {
            Ok(()) => {
                append_log(hwnd, "key saved in Credential Manager");
                let blank = wide("");
                let control = GetDlgItem(Some(hwnd), ID_KEY).unwrap_or_default();
                let _ = SetWindowTextW(control, PCWSTR(blank.as_ptr()));
            }
            Err(error) => append_log(hwnd, &error),
        }
    }

    mod credentials {
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::Security::Credentials::{
            CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
        };

        pub fn save(target: &str, secret: &str) -> Result<(), String> {
            let mut target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
            let mut blob = secret.as_bytes().to_vec();
            let cred = CREDENTIALW {
                Flags: CRED_FLAGS(0),
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target.as_mut_ptr()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            unsafe { CredWriteW(&cred, 0) }.map_err(|e| format!("credential: {e}"))
        }

        pub fn load(target: &str) -> Option<String> {
            let target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
            let mut cred = std::ptr::null_mut();
            unsafe { CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0), &mut cred) }.ok()?;
            if cred.is_null() {
                return None;
            }
            let secret = unsafe {
                let blob = std::slice::from_raw_parts((*cred).CredentialBlob, (*cred).CredentialBlobSize as usize);
                String::from_utf8_lossy(blob).into_owned()
            };
            unsafe { CredFree(cred as *const core::ffi::c_void) };
            if secret.is_empty() { None } else { Some(secret) }
        }
    }
}
