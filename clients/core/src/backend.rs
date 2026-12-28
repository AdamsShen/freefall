//! The OS seams. Each client implements these for its platform; `fakes`
//! implements them for tests on any OS.

use crate::plan::PlannedEvent;
use crate::privacy::{AxNode, CapturePlan, FrontmostApp, ProcessProbe, TargetBinding, WindowInfo};
use crate::protocol::{AxElement, AxFocus, DisplayInfo, Mode};

/// One encoded frame.
#[derive(Debug, Clone)]
pub struct Frame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The process the pixels came from: Some(binding) for a Private-mode
    /// frame built only from that process's windows, None for full screen.
    pub owner: Option<TargetBinding>,
}

/// What an `open` opened, in the words the brain understands
/// (`docs/PROTOCOL.md`): a URL, a mail draft, an app or a folder. A backend
/// that cannot tell leaves the kind empty and the brain uses the name it
/// asked for instead.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    /// How the client opened it (`shell`, `workspace`, ...).
    pub via: &'static str,
    /// `app`, `folder`, `url`, `draft` or empty when the client cannot tell.
    pub kind: Option<&'static str>,
    /// The display name of the app that came up (Drive mode).
    pub app_name: Option<String>,
}

pub trait Capture {
    /// Re-read the display layout before bounds are used for a frame
    /// (#748). Default: no-op for backends that already read live
    /// coordinates (X11) or cannot change (portal snapshots). The session
    /// calls this at the top of every capture cycle.
    fn refresh(&mut self) {}
    /// Drop cached frames after overlays or other compositor content changed.
    /// The next grab must come from a new native capture frame.
    fn invalidate(&mut self) {}
    fn displays(&self) -> Vec<DisplayInfo>;
    /// `[x, y, w, h]` of a display in global points.
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]>;
    /// Top-level windows with their owning process (for Private mode).
    fn windows(&self) -> Vec<WindowInfo>;
    /// On-screen windows of password managers (`privacy::is_password_manager`),
    /// `[x, y, w, h]` in global points: `grab` blacks them out when the plan
    /// lists them. Default: none, for a backend that cannot list windows
    /// (the Wayland portal hands over finished frames).
    fn password_manager_windows(&self) -> Vec<[f64; 4]> {
        Vec::new()
    }
    /// On-screen password fields, `[x, y, w, h]` in global points.
    /// `Err` means the check failed: the session holds the frame and sends nothing.
    /// Default: none, for a backend that cannot see password fields.
    fn password_field_rects(&self) -> Result<Vec<[f64; 4]>, String> {
        Ok(Vec::new())
    }
    /// Capture what `plan` allows: its region, masked to `plan.keep` when set,
    /// with `plan.hide` blacked out (`privacy::black_out`) before encoding.
    /// Windows: Windows.Graphics.Capture (per window in Private mode).
    /// Linux: X11 per-window capture, or the ScreenCast portal on Wayland.
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum AxAction {
    Press,
    Focus,
    Insert(String),
}

pub trait Accessibility {
    /// The bound target's accessibility tree, rects in pixels of the frame
    /// that shows `region` at `frame` size. Reads only that process.
    /// Windows: UI Automation. Linux: AT-SPI.
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String>;
    /// Act on an element without the pointer (invoke, focus, set value).
    /// Returns the `observed.via` value: ax-press, ax-focus, ax-insert, ax-value.
    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String>;
    /// Whether the keyboard focus sits in a password field of the app in
    /// front. Drive mode has no bound target, so it asks the frontmost window
    /// instead (like the Mac client's `focusIsSecure`). `None` means the
    /// platform cannot answer, and the caller counts that as a password
    /// field.
    fn focused_secure(&mut self) -> Option<bool> {
        None
    }
}

pub trait Input {
    /// `input_backend` in session.create.
    fn name(&self) -> &'static str;
    /// Post events. Background mode delivers to `target` only (no pointer
    /// takeover); drive mode posts system input. Returns `observed.via`.
    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String>;
    /// Open an app, folder or link by name without synthesizing input events.
    /// Dry-run and guide are refused by the session before this is called.
    fn open(&mut self, _name: &str, _mode: Mode) -> Result<&'static str, String> {
        Err("bad_command: this client cannot open apps or folders yet".into())
    }
    /// `open`, with what it opened: the kind the brain understands and, in
    /// Drive, the name of the app that came up. A backend that cannot tell
    /// leaves the kind empty; the brain then uses the name it asked for.
    fn open_detailed(&mut self, name: &str, mode: Mode) -> Result<Opened, String> {
        let via = self.open(name, mode)?;
        Ok(Opened { via, ..Opened::default() })
    }
    /// Write the brain-cropped PNG to the native image clipboard. No capture.
    fn copy_picture(&mut self, _png: &[u8]) -> Result<&'static str, String> {
        Err("copy_failed".into())
    }
    /// Keys and buttons the agent holds down now (`plan::Held::names`). A
    /// backend that posts system input tracks them, leaves them out of its
    /// "user holds a modifier" check, and lets go of them in `release_all`.
    fn held(&self) -> Vec<String> {
        Vec::new()
    }
    /// Let go of everything the agent holds; returns what was released. The
    /// session calls it on Esc twice, user takeover, a failed post, `release
    /// all` and exit. A backend whose post fails part way through also
    /// releases before returning the error.
    fn release_all(&mut self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Let go as a stop does (Esc twice, takeover, a failed post, exit): a
    /// held mouse button first goes back to where it went down
    /// (`Held::let_go_events`), so the control it was dragged onto does not
    /// fire. Backends that hold a button override it.
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        self.release_all()
    }
}

/// What the client reports about the machine it is driving (`client.state`).
pub trait SystemState {
    /// The app in front, with the name the brain may be told. None when the
    /// platform cannot say, or when nothing is in front.
    ///
/// A backend that names another app in Private mode is not breaking the
/// privacy rule by itself: the session decides what may leave the client
    /// (`privacy::frontmost_for_wire`), so a backend may answer honestly.
    fn frontmost(&mut self) -> Option<FrontmostApp> {
        None
    }
    /// Where the pointer is, in global points. None when the platform cannot
    /// say.
    fn pointer(&mut self) -> Option<(f64, f64)> {
        None
    }
    /// The element with keyboard focus in the app in front: what Space or
    /// Return would press. None when nothing is focused, or when the
    /// platform cannot say.
    ///
    /// The Mac client reports this in `client.state` (`ax_focus`), and the
    /// brain's safety gate needs it: without it a line that types a space
    /// or a line break lands on something nobody can name, so the gate
    /// asks every time. Only the role and the name are reported, never a
    /// field's value.
    fn focus(&mut self) -> Option<AxFocus> {
        None
    }
}

/// Every OS seam a client needs, boxed so the session is OS-neutral.
pub struct Backends {
    pub capture: Box<dyn Capture>,
    pub ax: Box<dyn Accessibility>,
    pub input: Box<dyn Input>,
    pub probe: Box<dyn ProcessProbe>,
    /// What the client reports about the machine (`client.state`). A backend
    /// that cannot say leaves it out: the session then reports an empty
    /// state, as before.
    pub state: Option<Box<dyn SystemState>>,
}
