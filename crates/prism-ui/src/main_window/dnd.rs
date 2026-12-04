//! In-window instance drag bookkeeping and persistence.
//!
//! Rune routes file drops natively, but in-app drags are gestures owned by
//! the pressed tile. The tile records the window-space point at `Down`, uses
//! `Drag::dx/dy` thereafter, and hit-tests against window-space tile/group
//! rectangles captured by the previous committed layout.

use crate::state;
use crate::state::SharedHandle;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct TileDrag {
    pub id: String,
    pub start: (f32, f32),
}

pub type LayoutRects = HashMap<String, [f32; 4]>;

pub fn point(drag: &TileDrag, d: &rune::Drag) -> (f32, f32) {
    (drag.start.0 + d.dx, drag.start.1 + d.dy)
}

fn contains(rect: [f32; 4], point: (f32, f32)) -> bool {
    point.0 >= rect[0]
        && point.1 >= rect[1]
        && point.0 <= rect[0] + rect[2]
        && point.1 <= rect[1] + rect[3]
}

pub fn group_at(rects: &LayoutRects, point: (f32, f32)) -> Option<String> {
    let mut hits: Vec<(&String, &[f32; 4])> = rects
        .iter()
        .filter_map(|(key, rect)| key.strip_prefix("group-").map(|_| (key, rect)))
        .filter(|(_, rect)| contains(**rect, point))
        .collect();
    // Smallest area wins if nested/overlapping keys ever appear.
    hits.sort_by(|a, b| (a.1[2] * a.1[3]).total_cmp(&(b.1[2] * b.1[3])));
    hits.first()
        .and_then(|(key, _)| key.strip_prefix("group-").map(str::to_owned))
}

pub fn tile_at(rects: &LayoutRects, point: (f32, f32)) -> Option<String> {
    let mut hits: Vec<(&String, &[f32; 4])> = rects
        .iter()
        .filter_map(|(key, rect)| key.strip_prefix("tile-").map(|_| (key, rect)))
        .filter(|(_, rect)| contains(**rect, point))
        .collect();
    hits.sort_by(|a, b| (a.1[2] * a.1[3]).total_cmp(&(b.1[2] * b.1[3])));
    hits.first()
        .and_then(|(key, _)| key.strip_prefix("tile-").map(str::to_owned))
}

/// Move `id` into `target_group` (empty means ungrouped), inserting it before
/// `before_id` when that instance is present there. Returns a user-facing error.
pub fn move_instance(
    handle: &SharedHandle,
    id: &str,
    target_group: Option<&str>,
    before_id: Option<&str>,
) -> Result<(), String> {
    let mut shared = state::lock(handle);
    let mut groups = shared.instances.groups.clone();
    for group in groups.groups.values_mut() {
        group.instances.retain(|entry| entry != id);
    }
    groups.groups.retain(|_, group| !group.instances.is_empty());
    if let Some(group_name) = target_group.filter(|name| !name.is_empty()) {
        let list = groups.groups.entry(group_name.to_string()).or_default();
        let position = before_id
            .and_then(|before| list.instances.iter().position(|entry| entry == before))
            .unwrap_or(list.instances.len());
        list.instances.insert(position, id.to_string());
    }
    groups
        .save(&shared.paths.instances_dir())
        .map_err(|error| format!("Could not save instance groups: {error}"))?;
    shared.reload_instances();
    shared.selected = Some(id.to_string());
    shared.touch();
    shared.wake_all();
    Ok(())
}

pub fn is_modpack(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()),
        Some(ext) if ext == "zip" || ext == "mrpack"
    )
}

pub fn first_modpack(files: &[PathBuf]) -> Option<PathBuf> {
    files.iter().find(|path| is_modpack(path)).cloned()
}

#[cfg(test)]
mod tests {
    use super::{group_at, tile_at, LayoutRects};

    #[test]
    fn hit_tests_use_window_rects() {
        let mut rects = LayoutRects::new();
        rects.insert("group-a".into(), [0.0, 10.0, 100.0, 20.0]);
        rects.insert("tile-one".into(), [5.0, 40.0, 100.0, 70.0]);
        assert_eq!(group_at(&rects, (50.0, 15.0)).as_deref(), Some("a"));
        assert_eq!(tile_at(&rects, (50.0, 50.0)).as_deref(), Some("one"));
        assert_eq!(tile_at(&rects, (50.0, 15.0)), None);
    }
}
