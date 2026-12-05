//! What to show again when the launcher starts Verso after a passcode
//! unlock (`EXIT_PASSCODE`): the open book, over Library or Home. A marker
//! in the device's temporary folder, which a restart clears; the launcher
//! also removes a stale one when it launches (`REOPEN` in
//! dist/kindle/verso/verso.sh).
use std::path::Path;

use crate::screens::RelayoutState;

pub const MARKER: &str = "verso-reopen";

/// Notes the screens in `state` for the next start.
pub fn save(dir: &Path, state: &RelayoutState) -> std::io::Result<()> {
    let mut text = String::new();
    if let Some(id) = &state.open_book {
        text.push_str(&format!("book\t{id}\n"));
    }
    if state.library_open {
        text.push_str("library\n");
    }
    std::fs::write(dir.join(MARKER), text)
}

/// The screens noted by [`save`], once: the marker is removed.
pub fn take(dir: &Path) -> Option<RelayoutState> {
    let path = dir.join(MARKER);
    let text = std::fs::read_to_string(&path).ok()?;
    if let Err(e) = std::fs::remove_file(&path) {
        log::warn!("couldn't remove {}: {e}", path.display());
    }
    let mut state = RelayoutState::default();
    for line in text.lines() {
        match line.split_once('\t') {
            Some(("book", id)) if !id.is_empty() => state.open_book = Some(id.to_owned()),
            None if line == "library" => state.library_open = true,
            _ => {}
        }
    }
    Some(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_book_and_library_come_back_once() {
        let dir = tempfile::tempdir().unwrap();
        let state = RelayoutState { open_book: Some("abc123".into()), library_open: true, ..Default::default() };
        save(dir.path(), &state).unwrap();
        assert_eq!(take(dir.path()), Some(state));
        assert_eq!(take(dir.path()), None, "a second start opens Home");
        save(dir.path(), &RelayoutState::default()).unwrap();
        assert_eq!(take(dir.path()), Some(RelayoutState::default()));
    }
}
