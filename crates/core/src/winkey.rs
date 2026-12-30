//! Decides whether a Windows-key press was a lone tap or part of a shortcut.

pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
const VK_ESCAPE: u32 = 0x1B;

/// A held key auto-repeats every ~30 ms after at most 1 s. A longer gap means
/// we missed the key-up, which happens every time the session is locked.
const STALE_MS: u64 = 1500;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Action {
    Pass,
    /// Let the key-up through and open the launcher.
    LoneTap,
    /// Ctrl+Esc: swallow it and open the launcher.
    Open,
}

#[derive(Default, Debug)]
pub struct WinKey {
    held: Option<u32>,
    lone: bool,
    last_down: u64,
}

impl WinKey {
    pub const fn new() -> Self {
        Self { held: None, lone: false, last_down: 0 }
    }

    /// `other_modifier`: Ctrl, Shift or Alt is held. `ctrl_only`: only Ctrl is.
    pub fn key(&mut self, vk: u32, down: bool, now: u64, other_modifier: bool, ctrl_only: bool) -> Action {
        let is_win = vk == VK_LWIN || vk == VK_RWIN;
        if self.held.is_some() && now.saturating_sub(self.last_down) > STALE_MS && is_win && down {
            self.held = None;
        }
        match (is_win, down) {
            (true, true) => {
                match self.held {
                    None => {
                        self.held = Some(vk);
                        self.lone = !other_modifier;
                    }
                    Some(h) if h != vk => self.lone = false,
                    _ => {}
                }
                self.last_down = now;
                Action::Pass
            }
            (true, false) => {
                let tap = self.held == Some(vk) && self.lone;
                if self.held == Some(vk) {
                    self.held = None;
                }
                if tap { Action::LoneTap } else { Action::Pass }
            }
            (false, true) => {
                self.lone = false;
                if vk == VK_ESCAPE && ctrl_only && self.held.is_none() {
                    Action::Open
                } else {
                    Action::Pass
                }
            }
            (false, false) => Action::Pass,
        }
    }

    /// The key is being held right now.
    pub fn busy(&self, now: u64) -> bool {
        self.held.is_some() && now.saturating_sub(self.last_down) <= STALE_MS
    }

    /// A mouse button was used while the key was held.
    pub fn cancel(&mut self) {
        self.lone = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const E: u32 = 0x45;

    fn k(w: &mut WinKey, vk: u32, down: bool, t: u64) -> Action {
        w.key(vk, down, t, false, false)
    }

    #[test]
    fn lone_tap_even_with_auto_repeat() {
        let mut w = WinKey::new();
        for t in [0, 500, 530, 560] {
            assert_eq!(k(&mut w, VK_LWIN, true, t), Action::Pass);
        }
        assert_eq!(k(&mut w, VK_LWIN, false, 600), Action::LoneTap);
        assert_eq!(k(&mut w, VK_LWIN, false, 610), Action::Pass);
    }

    #[test]
    fn shortcut_is_untouched() {
        let mut w = WinKey::new();
        k(&mut w, VK_LWIN, true, 0);
        assert_eq!(k(&mut w, E, true, 10), Action::Pass);
        assert_eq!(k(&mut w, E, false, 20), Action::Pass);
        assert_eq!(k(&mut w, VK_LWIN, false, 30), Action::Pass);
        k(&mut w, VK_LWIN, true, 100);
        assert_eq!(k(&mut w, VK_LWIN, false, 110), Action::LoneTap);
    }

    #[test]
    fn modifier_held_first_or_during() {
        let mut w = WinKey::new();
        w.key(VK_LWIN, true, 0, true, false);
        assert_eq!(k(&mut w, VK_LWIN, false, 5), Action::Pass);
        k(&mut w, VK_LWIN, true, 10);
        k(&mut w, 0xA0, true, 15);
        assert_eq!(k(&mut w, VK_LWIN, false, 20), Action::Pass);
    }

    #[test]
    fn recovers_after_win_l_loses_the_key_up() {
        let mut w = WinKey::new();
        k(&mut w, VK_LWIN, true, 0);
        k(&mut w, 0x4C, true, 10);
        k(&mut w, VK_LWIN, true, 60_000);
        assert_eq!(k(&mut w, VK_LWIN, false, 60_050), Action::LoneTap);
    }

    #[test]
    fn both_win_keys_and_mouse_cancel() {
        let mut w = WinKey::new();
        k(&mut w, VK_LWIN, true, 0);
        k(&mut w, VK_RWIN, true, 5);
        assert_eq!(k(&mut w, VK_RWIN, false, 8), Action::Pass);
        assert_eq!(k(&mut w, VK_LWIN, false, 9), Action::Pass);
        k(&mut w, VK_LWIN, true, 20);
        w.cancel();
        assert_eq!(k(&mut w, VK_LWIN, false, 30), Action::Pass);
    }

    #[test]
    fn ctrl_esc() {
        let mut w = WinKey::new();
        assert_eq!(w.key(0x1B, true, 0, true, true), Action::Open);
        assert_eq!(w.key(0x1B, true, 0, true, false), Action::Pass);
    }
}
