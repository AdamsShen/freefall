//! End to end on a real Windows desktop (the windows-latest runner): the real
//! backends against the Win32 fixture app and the real brain with a scripted
//! fake model. Private mode, background mode: the client reads the fixture's
//! UI Automation tree, the scripted planner types into the Name field and
//! presses the button by element number, and the fixture reports the press.
//! Also: a full-screen frame, and the hooks seeing Esc twice.
//!
//! These inject input and capture the screen, so they only run when
//! FREEFALL_WINDOWS_E2E=1 (CI sets it); elsewhere they return at once. With
//! it set, the Private-mode test needs FREEFALL_PYTHON pointing at a Python
//! with the brain installed, and fails without it rather than skipping.
#![cfg(windows)]

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use freefall_client_core::backend::{Accessibility, AxAction, Capture, Frame};
use freefall_client_core::host::{Host, HostEvent, HostOptions};
use freefall_client_core::privacy::{self, AxNode, CapturePlan, CaptureScope, TargetBinding, WindowInfo};
use freefall_client_core::protocol::{AxElement, BrainEvent, DisplayInfo, Mode};
use freefall_client_core::safety::{Decision, InputArbiter};
use freefall_client_core::transport::WsTransport;
use freefall_client_core::{Client, ClientConfig};
use freefall_windows::{CLIENT_NAME, win};

const SECRET: &str = "fixture-secret-7f3a";

fn enabled() -> bool {
    if std::env::var("FREEFALL_WINDOWS_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set FREEFALL_WINDOWS_E2E=1 on a Windows desktop you can give to the test");
        return false;
    }
    true
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn lines(child: &mut Child) -> Receiver<String> {
    let (tx, rx) = channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

/// The real brain with the scripted fake model, reading its replies from `script`.
/// Only called once `enabled()`: with FREEFALL_WINDOWS_E2E=1 a missing
/// FREEFALL_PYTHON fails the test, so a CI step without it cannot pass by
/// skipping.
fn brain(script: &PathBuf) -> (Proc, String) {
    let python = std::env::var("FREEFALL_PYTHON")
        .expect("FREEFALL_WINDOWS_E2E=1 needs FREEFALL_PYTHON: a Python with the brain installed");
    let root = repo();
    let data = root.join(".scratch").join("fake-brain-windows");
    std::fs::create_dir_all(&data).unwrap();
    let mut child = Command::new(python)
        .arg(root.join("clients").join("scripts").join("fake_brain.py"))
        .args(["--provider", "fake:scripted", "--data-dir"])
        .arg(&data)
        .current_dir(&root)
        .env("FREEFALL_FAKE_SCRIPT_FILE", script)
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("OPENROUTER_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start the fake brain");
    let rx = lines(&mut child);
    let line = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("fake brain printed no port");
    let port = line
        .trim()
        .strip_prefix("PORT ")
        .unwrap_or_else(|| panic!("fake brain said {line:?}"))
        .to_string();
    (Proc(child), format!("ws://127.0.0.1:{port}/v1/session"))
}

struct Fixture {
    _proc: Proc,
    pid: u32,
    out: Receiver<String>,
}

fn fixture() -> Fixture {
    let mut child = Command::new(env!("CARGO_BIN_EXE_freefall-fixture"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the fixture");
    let out = lines(&mut child);
    let ready = out.recv_timeout(Duration::from_secs(10)).expect("fixture not ready");
    let pid = ready
        .strip_prefix("ready pid=")
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("{ready:?}"));
    Fixture {
        _proc: Proc(child),
        pid,
        out,
    }
}

/// Records every tree the real backend returns.
struct RecordingAx {
    inner: Box<dyn Accessibility>,
    trees: Rc<RefCell<Vec<Vec<AxNode>>>>,
    reads: Rc<RefCell<Vec<TargetBinding>>>,
}

impl Accessibility for RecordingAx {
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.reads.borrow_mut().push(target);
        let t = self.inner.tree(target, region, frame)?;
        self.trees.borrow_mut().push(t.clone());
        Ok(t)
    }
    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        self.inner.act(target, element, action)
    }
}

/// Owner, width and height of one captured frame.
type FrameRecord = (Option<TargetBinding>, u32, u32);

/// Records the owner and size of every frame.
struct RecordingCapture {
    inner: Box<dyn Capture>,
    frames: Rc<RefCell<Vec<FrameRecord>>>,
}

impl Capture for RecordingCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.inner.displays()
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.inner.display_bounds(display)
    }
    fn windows(&self) -> Vec<WindowInfo> {
        self.inner.windows()
    }
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        let f = self.inner.grab(display, plan)?;
        assert_eq!(&f.jpeg[..2], &[0xFF, 0xD8], "a JPEG");
        self.frames.borrow_mut().push((f.owner, f.width, f.height));
        Ok(f)
    }
}

fn values(nodes: &[AxNode], out: &mut Vec<String>) {
    for n in nodes {
        out.extend(n.value.clone());
        out.extend(n.title.clone());
        out.extend(n.label.clone());
        values(&n.children, out);
    }
}

#[test]
fn private_background_session_types_and_presses_through_ui_automation() {
    if !enabled() {
        return;
    }
    let script = repo().join(".scratch").join("windows-e2e-script.txt");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, "done \"nothing yet\"\n").unwrap();
    // Starting the brain spawns a process. After an earlier capture thread has
    // exited, that spawn crashes unless this thread has joined COM first.
    win::init().unwrap();
    let (_brain, url) = brain(&script);
    let fx = fixture();

    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("freefall-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert_eq!(target.pid, fx.pid);

    // A Background session: focus-stealing UIA actions are refused (#747);
    // typing (SetValue) and pressing (Invoke) still run.
    let mut b = win::backends(Some(target), true).unwrap();
    let trees = Rc::new(RefCell::new(Vec::new()));
    let reads = Rc::new(RefCell::new(Vec::new()));
    let frames = Rc::new(RefCell::new(Vec::new()));
    b.ax = Box::new(RecordingAx {
        inner: b.ax,
        trees: trees.clone(),
        reads: reads.clone(),
    });
    b.capture = Box::new(RecordingCapture {
        inner: b.capture,
        frames: frames.clone(),
    });

    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = Mode::Background;
    cfg.scope = CaptureScope::Private {
        display: 1,
        binding: target,
        name: "freefall-fixture".into(),
    };
    assert_eq!(cfg.platform.as_deref(), Some("windows"));
    let t = WsTransport::connect(&url, Duration::from_secs(5)).unwrap();
    let mut c = Client::new(cfg, t, b);
    c.start(Duration::from_secs(10)).unwrap();
    assert!(c.capture_once().unwrap(), "first Private-mode frame: {:?}", c.log);

    // Number the elements exactly as the client did, then script the planner.
    let (owner, w, h) = *frames.borrow().last().unwrap();
    assert_eq!(owner, Some(target), "Private-mode frames come from the target only");
    let tree = trees.borrow().last().unwrap().clone();
    let (table, _) = privacy::element_table(&tree, target, [w, h]);
    let field = table
        .iter()
        .find(|e| e.role == "field")
        .unwrap_or_else(|| panic!("no field in {table:?}"));
    let button = table
        .iter()
        .find(|e| e.title.as_deref() == Some("Press me"))
        .unwrap_or_else(|| panic!("no button in {table:?}"));
    assert_eq!(
        table.iter().filter(|e| e.role == "field").count(),
        1,
        "the password field is not listed as a plain field: {table:?}"
    );
    let pw: Vec<_> = table.iter().filter(|e| e.role == "password").collect();
    assert_eq!(pw.len(), 1, "the password field is listed by role: {table:?}");
    assert!(
        pw[0].title.is_none() && pw[0].label.is_none() && pw[0].id.is_none() && pw[0].value.is_none(),
        "the password field is listed by role and frame only: {table:?}"
    );
    std::fs::write(
        &script,
        format!(
            "type #{} \"hello from freefall\"\npress #{}\ndone \"typed and pressed\"\n",
            field.n.unwrap(),
            button.n.unwrap()
        ),
    )
    .unwrap();

    c.send_text("fill in the name and press the button").unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut last = Instant::now();
    loop {
        assert!(
            Instant::now() < deadline,
            "task did not finish: {:?} {:?}",
            c.results,
            c.log
        );
        if let Some(BrainEvent::TaskUpdated(t)) = c.pump(Duration::from_millis(100)).unwrap()
            && t.state == "done"
        {
            break;
        }
        if last.elapsed() > Duration::from_millis(200) {
            c.capture_once().unwrap();
            last = Instant::now();
        }
    }
    let via: Vec<String> = c
        .results
        .iter()
        .map(|r| r.observed.as_ref().map(|o| o["via"].to_string()).unwrap_or_default())
        .collect();
    assert!(c.results.iter().all(|r| r.ok), "{:?}", c.results);
    assert!(via.iter().any(|v| v.contains("ax-value")), "{via:?}");
    assert!(via.iter().any(|v| v.contains("ax-press")), "{via:?}");
    let pressed = fx
        .out
        .recv_timeout(Duration::from_secs(5))
        .expect("the fixture saw no press");
    assert_eq!(pressed, "pressed name=hello from freefall");

    // Privacy: the secret never left the client, nothing else was read.
    let mut seen = Vec::new();
    for t in trees.borrow().iter() {
        values(t, &mut seen);
    }
    assert!(
        !seen.iter().any(|v| v.contains(SECRET)),
        "the password field was read: {seen:?}"
    );
    assert!(reads.borrow().iter().all(|r| *r == target));
    assert!(frames.borrow().iter().all(|(o, _, _)| *o == Some(target)));
}

#[test]
fn a_target_on_the_second_display_can_be_captured_and_pressed() {
    if !enabled() {
        return;
    }
    let script = repo().join(".scratch").join("windows-e2e-second-display.txt");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, "done \"nothing yet\"\n").unwrap();
    win::init().unwrap();
    let (_brain, url) = brain(&script);
    let fx = fixture();

    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("freefall-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert_eq!(target.pid, fx.pid);

    let probe = win::backends(None, false).unwrap();
    let Some(bounds) = probe.capture.display_bounds(2) else {
        eprintln!("skipped: no second display");
        return;
    };
    drop(probe);

    // SAFETY: the fixture window is on this desktop; moving it does not take focus from the test.
    unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetWindowRect, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
        };
        use windows::core::w;
        let hwnd = FindWindowW(w!("FreefallFixture"), w!("Freefall Fixture")).expect("fixture window");
        let x = bounds[0] as i32 + 140;
        let y = bounds[1] as i32 + 160;
        SetWindowPos(hwnd, Some(HWND::default()), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER).unwrap();
        let mut rect = windows::Win32::Foundation::RECT::default();
        GetWindowRect(hwnd, &mut rect).unwrap();
        assert!(
            rect.left >= bounds[0] as i32 && rect.top >= bounds[1] as i32,
            "fixture stayed off the second display: {rect:?} {bounds:?}"
        );
    }
    std::thread::sleep(Duration::from_millis(300));

    let target = win::find_target("freefall-fixture").unwrap();
    let mut b = win::backends(Some(target), true).unwrap();
    let trees = Rc::new(RefCell::new(Vec::new()));
    let frames = Rc::new(RefCell::new(Vec::new()));
    b.ax = Box::new(RecordingAx {
        inner: b.ax,
        trees: trees.clone(),
        reads: Rc::new(RefCell::new(Vec::new())),
    });
    b.capture = Box::new(RecordingCapture {
        inner: b.capture,
        frames: frames.clone(),
    });

    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = Mode::Background;
    cfg.scope = CaptureScope::Private {
        display: 2,
        binding: target,
        name: "freefall-fixture".into(),
    };
    let t = WsTransport::connect(&url, Duration::from_secs(5)).unwrap();
    let mut c = Client::new(cfg, t, b);
    c.start(Duration::from_secs(10)).unwrap();
    assert!(c.capture_once().unwrap(), "second-display frame: {:?}", c.log);

    let (owner, w, h) = *frames.borrow().last().unwrap();
    assert_eq!(
        owner,
        Some(target),
        "the frame came from the window on the second display"
    );
    let tree = trees.borrow().last().unwrap().clone();
    let (table, _) = privacy::element_table(&tree, target, [w, h]);
    let field = table
        .iter()
        .find(|e| e.role == "field")
        .unwrap_or_else(|| panic!("no field in {table:?}"));
    let button = table
        .iter()
        .find(|e| e.title.as_deref() == Some("Press me"))
        .unwrap_or_else(|| panic!("no button in {table:?}"));
    std::fs::write(
        &script,
        format!(
            "type #{} \"second display\"\npress #{}\ndone \"pressed\"\n",
            field.n.unwrap(),
            button.n.unwrap()
        ),
    )
    .unwrap();

    c.send_text("fill in the name and press the button").unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut last = Instant::now();
    let pressed;
    loop {
        assert!(
            Instant::now() < deadline,
            "the second-display target was not pressed: {:?} {:?}",
            c.results,
            c.log
        );
        let _ = c.pump(Duration::from_millis(100)).unwrap();
        if let Ok(line) = fx.out.recv_timeout(Duration::from_millis(10)) {
            pressed = line;
            break;
        }
        if last.elapsed() > Duration::from_millis(500) {
            c.capture_once().unwrap();
            last = Instant::now();
        }
    }
    assert!(
        c.results
            .iter()
            .any(|r| r.ok && r.observed.as_ref().is_some_and(|o| o["via"] == "ax-press")),
        "{:?}",
        c.results
    );
    assert!(pressed.starts_with("pressed name="), "{pressed}");
    assert_eq!(pressed, "pressed name=second display");
    let (_, w, h) = *frames.borrow().last().unwrap();
    assert!(w > 0 && h > 0, "second-display frame was empty");
}

#[test]
fn full_screen_capture_sends_the_primary_display() {
    if !enabled() {
        return;
    }
    // Each step is logged first, so a crash in native code names its call.
    eprintln!("capture e2e: backends");
    win::init().unwrap();
    let mut b = win::backends(None, false).unwrap();
    let bounds = b.capture.display_bounds(1).unwrap();
    eprintln!("capture e2e: display 1 is {bounds:?}, grabbing");
    let plan = privacy::plan_capture(&CaptureScope::FullScreen { display: 1 }, bounds, &[]).unwrap();
    let f = b.capture.grab(1, &plan).unwrap();
    eprintln!("capture e2e: frame {}x{}", f.width, f.height);
    assert_eq!(&f.jpeg[..2], &[0xFF, 0xD8]);
    assert_eq!(f.owner, None);
    assert!(f.width as f64 <= bounds[2] && f.width <= 1920 && f.height > 0);
}

#[test]
fn the_hooks_see_the_users_escape_twice_and_ignore_the_agents() {
    if !enabled() {
        return;
    }
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_ESCAPE,
    };
    let monitor = win::monitor::Monitor::start().unwrap();
    let esc = |extra: usize| {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_ESCAPE,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: extra,
                },
            },
        };
        let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
        // SAFETY: two initialized keyboard records.
        unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(50));
    };
    // The agent's own Esc (tagged) twice: ignored.
    esc(freefall_windows::keys::EXTRA_INFO);
    esc(freefall_windows::keys::EXTRA_INFO);
    std::thread::sleep(Duration::from_millis(200));
    let mut a = InputArbiter::new();
    let decisions: Vec<Decision> = monitor.drain().into_iter().map(|e| a.observe(e, true)).collect();
    assert!(!decisions.is_empty(), "the hooks saw nothing");
    assert!(decisions.iter().all(|d| *d == Decision::Ignore), "{decisions:?}");
    // The same keys untagged (as if the user pressed them): Esc twice stops everything.
    esc(0);
    esc(0);
    std::thread::sleep(Duration::from_millis(200));
    let decisions: Vec<Decision> = monitor.drain().into_iter().map(|e| a.observe(e, true)).collect();
    assert!(decisions.contains(&Decision::KillAll), "{decisions:?}");
}

/// Drive mode is not reachable from the binary yet (runner.rs refuses it);
/// this drives the real input backend directly on the runner's desktop.
#[test]
fn drive_holds_are_tracked_released_and_kept_on_the_target() {
    if !enabled() {
        return;
    }
    use freefall_client_core::plan::PlannedEvent;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    win::init().unwrap();
    let fx = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("freefall-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert_eq!(target.pid, fx.pid);
    let mut b = win::backends(Some(target), false).unwrap();
    // SAFETY: reads key state only.
    let lshift_down = || unsafe { GetAsyncKeyState(0xA0) } < 0;

    // Full screen drive: hold shift, then a second post is not blocked by
    // the agent's own shift (the modifier guard leaves it out).
    let hold = [PlannedEvent::KeyDown { key: "shift".into() }];
    assert_eq!(b.input.post(&hold, Mode::Drive, None).unwrap(), "hid-events");
    assert!(lshift_down());
    assert_eq!(b.input.held(), ["shift"]);
    assert!(
        b.input
            .post(&[PlannedEvent::Sleep { ms: 1 }], Mode::Drive, None)
            .is_ok(),
        "own hold is not the user's"
    );
    // Esc twice, takeover and exit all go through release_all.
    assert_eq!(b.input.release_all().unwrap(), ["shift"]);
    assert!(!lshift_down(), "shift is up again");
    assert!(b.input.held().is_empty());

    // Private mode drive: a point far outside the fixture's window is refused
    // before anything is sent (the fixture sits at 120,120, 440x200).
    let away = [
        PlannedEvent::MouseMove { x: 5.0, y: 5.0 },
        PlannedEvent::MouseDown {
            button: freefall_client_core::lines::Button::Left,
        },
    ];
    assert!(
        b.input
            .post(&away, Mode::Drive, Some(target))
            .unwrap_err()
            .contains("off_target_window")
    );
    assert!(b.input.held().is_empty(), "nothing went down");
}

#[test]
fn a_password_field_is_found_and_blacked_out_of_the_frame() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let fixture = fixture();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut fields = Vec::new();
    while Instant::now() < deadline {
        fields = win::probe::password_field_rects().unwrap();
        if !fields.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(!fields.is_empty(), "the fixture password field was not found");
    let mut backends = win::backends(None, false).unwrap();
    let bounds = backends.capture.display_bounds(1).unwrap();
    let plan = privacy::plan_capture(&CaptureScope::FullScreen { display: 1 }, bounds, &[]).unwrap();
    let frame = backends.capture.grab(1, &plan).unwrap();
    let path = repo().join(".scratch").join("password-frame.jpg");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &frame.jpeg).unwrap();
    let field = fields[0];
    let scale_x = frame.width as f64 / bounds[2];
    let scale_y = frame.height as f64 / bounds[3];
    let x = ((field[0] - bounds[0] + field[2] / 2.0) * scale_x) as i64;
    let y = ((field[1] - bounds[1] + field[3] / 2.0) * scale_y) as i64;
    let python = std::env::var("FREEFALL_PYTHON").unwrap_or_else(|_| "python".into());
    let script = format!(
        "from PIL import Image; im=Image.open(r'{}').convert('RGB'); p=im.getpixel(({}, {})); print(sum(p))",
        path.display(),
        x,
        y
    );
    let out = Command::new(python).args(["-c", &script]).output().unwrap();
    let sum: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(999);
    assert!(
        sum < 40,
        "password pixel was not black: {sum} at {x},{y}; stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fixture;
}

#[test]
fn the_second_display_can_be_captured_when_it_is_connected() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let mut backends = win::backends(None, false).unwrap();
    let Some(bounds) = backends.capture.display_bounds(2) else {
        eprintln!("skipped: no second display");
        return;
    };
    let plan = privacy::plan_capture(&CaptureScope::FullScreen { display: 2 }, bounds, &[]).unwrap();
    let frame = backends.capture.grab(2, &plan).unwrap();
    assert_eq!(&frame.jpeg[..2], &[0xFF, 0xD8]);
    assert!(frame.width > 0 && frame.height > 0, "{bounds:?}");
}

#[test]
fn a_password_manager_window_is_blacked_out_of_the_frame() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let dir = repo().join(".scratch");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("KeePassXC.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_freefall-fixture"), &exe).unwrap();
    let mut child = Command::new(&exe).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut rects = Vec::new();
    while Instant::now() < deadline {
        rects = win::probe::password_manager_windows();
        if !rects.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(!rects.is_empty(), "the KeePassXC window was not listed");
    let mut backends = win::backends(None, false).unwrap();
    let bounds = backends.capture.display_bounds(1).unwrap();
    let mut plan = privacy::plan_capture(&CaptureScope::FullScreen { display: 1 }, bounds, &[]).unwrap();
    plan.hide = privacy::hidden_rects(&rects, plan.region);
    plan.hide_password_managers = true;
    let frame = backends.capture.grab(1, &plan).unwrap();
    let path = dir.join("vault-frame.jpg");
    std::fs::write(&path, &frame.jpeg).unwrap();
    let rect = rects[0];
    let scale_x = frame.width as f64 / bounds[2];
    let scale_y = frame.height as f64 / bounds[3];
    let x = ((rect[0] - bounds[0] + rect[2] / 2.0) * scale_x) as i64;
    let y = ((rect[1] - bounds[1] + rect[3] / 2.0) * scale_y) as i64;
    let python = std::env::var("FREEFALL_PYTHON").unwrap_or_else(|_| "python".into());
    let script = format!(
        "from PIL import Image; im=Image.open(r'{}').convert('RGB'); p=im.getpixel(({}, {})); print(sum(p))",
        path.display(),
        x,
        y
    );
    let out = Command::new(python).args(["-c", &script]).output().unwrap();
    let sum: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(999);
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        sum < 40,
        "password manager pixel was not black: {sum} at {x},{y}; stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn the_companion_overlay_is_absent_from_a_captured_frame() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let mut app = Command::new(env!("CARGO_BIN_EXE_freefall-app"))
        .current_dir(repo())
        .env("FREEFALL_OVERLAY_DUMP", "1")
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let mut backends = win::backends(None, false).unwrap();
    let bounds = backends.capture.display_bounds(1).unwrap();
    let plan = privacy::plan_capture(&CaptureScope::FullScreen { display: 1 }, bounds, &[]).unwrap();
    let frame = backends.capture.grab(1, &plan).unwrap();
    let path = repo().join(".scratch").join("overlay-frame.jpg");
    std::fs::write(&path, &frame.jpeg).unwrap();
    let scale_x = frame.width as f64 / bounds[2];
    let scale_y = frame.height as f64 / bounds[3];
    let x = (80.0 * scale_x) as i64;
    let y = (40.0 * scale_y) as i64;
    let python = std::env::var("FREEFALL_PYTHON").unwrap_or_else(|_| "python".into());
    let script = format!(
        "from PIL import Image; frame=Image.open(r'{}').convert('RGB'); print(sum(frame.getpixel(({}, {}))))",
        path.display(),
        x,
        y
    );
    let out = Command::new(&python).args(["-c", &script]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let frame_sum: u32 = text.trim().parse().unwrap_or(999);
    let badge: u32 = std::fs::read_to_string(std::env::temp_dir().join("freefall-overlay-state.txt"))
        .ok()
        .and_then(|body| body.lines().nth(2)?.parse().ok())
        .unwrap_or(999);
    let _ = app.kill();
    let _ = app.wait();
    assert!(badge < 120, "the companion badge was not painted: {badge}");
    assert!(
        frame_sum.abs_diff(badge) > 40,
        "the captured frame still shows the companion badge: frame {frame_sum} badge {badge}"
    );
}

#[test]
fn drive_returns_control_when_the_user_moves_the_mouse() {
    if std::env::var("FREEFALL_DRIVE_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set FREEFALL_DRIVE_E2E=1 with a real model brain");
        return;
    }
    let url = std::env::var("FREEFALL_BRAIN_URL").expect("FREEFALL_BRAIN_URL");
    let token = std::env::var("FREEFALL_OWNER_TOKEN").expect("FREEFALL_OWNER_TOKEN");
    win::init().unwrap();
    let fx = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("freefall-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert_eq!(target.pid, fx.pid);
    let monitor = win::monitor::Monitor::start().unwrap();
    let nudge = || {
        use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 6,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // SAFETY: one initialized mouse record, untagged so the hook treats it as the user.
        unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::SendInput(
                &[input],
                size_of::<windows::Win32::UI::Input::KeyboardAndMouse::INPUT>() as i32,
            )
        };
    };
    unsafe {
        let mut point = windows::Win32::Foundation::POINT::default();
        windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point).unwrap();
        for _ in 0..4 {
            nudge();
            std::thread::sleep(Duration::from_millis(15));
        }
        windows::Win32::UI::WindowsAndMessaging::SetCursorPos(point.x, point.y).unwrap();
    }
    std::thread::sleep(Duration::from_millis(80));
    let seen = monitor.drain();
    assert!(
        seen.iter()
            .filter(|e| matches!(e.kind, freefall_client_core::safety::UserEventKind::MouseMove | freefall_client_core::safety::UserEventKind::MouseMoveAt { .. }))
            .count()
            >= 3,
        "the hook did not see the pointer moves: {seen:?}"
    );
    let wiggling = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_wiggle = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let wiggle_flag = wiggling.clone();
    let stop_flag = stop_wiggle.clone();
    let wiggle_thread = std::thread::spawn(move || {
        while !stop_flag.load(std::sync::atomic::Ordering::SeqCst) {
            if wiggle_flag.load(std::sync::atomic::Ordering::SeqCst) {
                nudge();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    });
    let backends = win::backends(None, false).unwrap();
    let mut options = HostOptions::new(CLIENT_NAME, &url);
    options.mode = Mode::Drive;
    options.allow_drive = true;
    options.ask_confirm = true;
    options.owner_token = Some(token);
    options.display = Some(1);
    let transport = WsTransport::connect(&url, Duration::from_secs(5)).unwrap();
    let (mut host, _) = Host::connect_with(options, transport, backends, Box::new(move || monitor.drain())).unwrap();

    // SAFETY: reading and moving the pointer on this desktop.
    let start = unsafe {
        let mut point = windows::Win32::Foundation::POINT::default();
        windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point).unwrap();
        point
    };
    host.submit("In the Freefall Fixture window, click the Name field and type hello drive takeover.")
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(45);
    let mut working = false;
    let mut wiggled = false;
    let mut took_over = false;
    let mut notes = Vec::new();
    while Instant::now() < deadline {
        for event in host.poll(Duration::from_millis(40)).unwrap() {
            if matches!(&event, HostEvent::Label(label) if label == "Working") {
                working = true;
            }
            notes.push(format!("{event:?}"));
            if let HostEvent::Confirm { id, .. } = &event {
                host.reply_confirm(id, true).unwrap();
            }
            if let HostEvent::Command {
                ok: false,
                error: Some(error),
                ..
            } = &event
                && error.contains("interrupted")
            {
                took_over = true;
            }
            if let HostEvent::Log(line) = &event
                && line.contains("takeover")
            {
                took_over = true;
            }
        }
        // Three moves inside 250 ms take over, and only while a command is in flight.
        if working && !took_over {
            wiggled = true;
            wiggling.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if took_over {
            break;
        }
    }
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(start.x, start.y);
    }
    stop_wiggle.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = wiggle_thread.join();
    assert!(wiggled, "Drive never started working: {notes:?}");
    assert!(took_over, "moving the mouse did not take Drive back: {notes:?}");
}

/// Drive mode has no bound target, so the client asks the app in front
/// whether the keyboard focus sits in a password field
/// (`WinAx::focused_secure`). The fixture has both: a plain Name field and
/// a Password field. Focus on the plain one and a `type` must not be
/// treated as a password field; focus on the password one and it must be.
#[test]
fn drive_asks_the_front_app_whether_the_focus_is_a_password_field() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let fixture = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("freefall-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert_eq!(target.pid, fixture.pid);

    // Focus the fixture's Name field (the first EDIT) and read the answer.
    let deadline = Instant::now() + Duration::from_secs(10);
    let plain = loop {
        match win::input::focus_window(target) {
            Ok(h) if h.0 as isize != 0 => break h,
            Ok(_) | Err(_) if Instant::now() > deadline => panic!("no focus window"),
            _ => std::thread::sleep(Duration::from_millis(150)),
        }
    };
    assert_ne!(plain.0, std::ptr::null_mut());

    let mut backends = win::backends(None, false).unwrap();
    // The fixture's focus starts on its first EDIT (the Name field): not a
    // password field, so Drive must not ask the user for a yes.
    let answer = backends.ax.focused_secure();
    assert_eq!(
        answer,
        Some(false),
        "the Name field was read as a password field"
    );
}

/// The other direction: with the fixture's Password field focused, the same
/// question must answer "yes", so the client asks the user before typing.
#[test]
fn drive_reads_the_password_field_of_the_front_app_as_a_password_field() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let fixture = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("freefall-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert_eq!(target.pid, fixture.pid);

    // The fixture's Password field is the second EDIT child.
    let password = win::probe::password_field_rects()
        .unwrap()
        .first()
        .copied()
        .expect("the fixture password field was not found");
    assert!(password[2] > 0.0, "the password field has no width");

    // Click into the password field: the click puts the keyboard focus
    // there, the way a user would.
    let x = password[0] + password[2] / 2.0;
    let y = password[1] + password[3] / 2.0;
    // SAFETY: moving the pointer and clicking on this desktop.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x as i32, y as i32).unwrap();
        use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSE_EVENT_FLAGS, mouse_event};
        mouse_event(MOUSE_EVENT_FLAGS(0x0002), 0, 0, 0, 0); // LEFTDOWN
        mouse_event(MOUSE_EVENT_FLAGS(0x0004), 0, 0, 0, 0); // LEFTUP
    }
    std::thread::sleep(Duration::from_millis(600));

    let mut backends = win::backends(None, false).unwrap();
    assert_eq!(
        backends.ax.focused_secure(),
        Some(true),
        "the Password field was not read as a password field"
    );
}
