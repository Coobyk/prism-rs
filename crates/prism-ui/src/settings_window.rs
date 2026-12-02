//! Global settings window (memory, Java, window size, ...).

use crate::state::{self, SharedHandle};
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, text, AppSpec, Cx, El, Tx, Waker};

pub struct SettingsWin {
    pub shared: SharedHandle,
    pub last_revision: u64,
}

impl SettingsWin {
    pub fn new(shared: SharedHandle) -> SettingsWin {
        SettingsWin { shared, last_revision: 0 }
    }

    fn setup(s: &mut SettingsWin, waker: Waker) {
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut SettingsWin, _clock: f64, _tx: &mut Tx) -> bool {
        let revision = state::lock(&s.shared).revision;
        let changed = revision != s.last_revision;
        s.last_revision = revision;
        changed
    }
}

pub fn open(shared: &SharedHandle) {
    let shared2 = shared.clone();
    let spec = AppSpec {
        setup: Some(SettingsWin::setup),
        poll: Some(SettingsWin::poll),
        ..AppSpec::new("Settings", (640.0, 480.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || SettingsWin::new(shared2));
    rune::open_window(rune::WindowSpec::from_app("settings", app));
}

pub fn view(s: &SettingsWin, cx: &mut Cx<SettingsWin>) -> El {
    let p = {
        let paths = state::lock(&s.shared).paths.clone();
        ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
    };
    let _ = s;
    col()
        .key("settings-window")
        .w_full()
        .h_full()
        .fill(p.window)
        .center()
        .child(text("Settings (being ported)").font(type_::BODY).color(p.muted_text))
}
