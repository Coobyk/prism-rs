//! Instance window page: resource_packs — STUB, being ported.
//!
//! Contract (do not change these signatures; the instance window pre-wires them):
//!   - `State`: page-local view and background-task state, owned by InstanceWin
//!   - `view`: render the page content area
//!   - `poll`: drain background task slots; called at frame starts, cheap when idle

use crate::instance_window::InstanceWin;
use crate::ui::Palette;
use rune::tok::type_;
use rune::{col, text, El};

#[derive(Default)]
pub struct State {}

pub fn poll(_s: &mut InstanceWin) {}

pub fn view(_s: &InstanceWin, p: &Palette) -> El {
    col()
        .key("resource-packs-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .center()
        .child(text("This page is being ported").font(type_::BODY).color(p.muted_text))
}
