//! Accounts window: offline and Microsoft accounts.

use crate::state::{self, SharedHandle};
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, text, AppSpec, Cx, El, Tx, Waker};

pub struct AccountsWin {
    pub shared: SharedHandle,
    pub last_revision: u64,
}

impl AccountsWin {
    pub fn new(shared: SharedHandle) -> AccountsWin {
        AccountsWin { shared, last_revision: 0 }
    }

    fn setup(s: &mut AccountsWin, waker: Waker) {
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut AccountsWin, _clock: f64, _tx: &mut Tx) -> bool {
        let revision = state::lock(&s.shared).revision;
        let changed = revision != s.last_revision;
        s.last_revision = revision;
        changed
    }
}

pub fn open(shared: &SharedHandle) {
    let shared2 = shared.clone();
    let spec = AppSpec {
        setup: Some(AccountsWin::setup),
        poll: Some(AccountsWin::poll),
        ..AppSpec::new("Accounts", (560.0, 420.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || AccountsWin::new(shared2));
    rune::open_window(rune::WindowSpec::from_app("accounts", app));
}

pub fn view(s: &AccountsWin, cx: &mut Cx<AccountsWin>) -> El {
    let p = {
        let paths = state::lock(&s.shared).paths.clone();
        ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
    };
    let _ = s;
    col()
        .key("accounts-window")
        .w_full()
        .h_full()
        .fill(p.window)
        .center()
        .child(text("Accounts (being ported)").font(type_::BODY).color(p.muted_text))
}
