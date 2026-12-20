//! Independent session authorities can report in any order. A source can clear only its own lock.

/// A desktop shell and the login service can report the same physical lock at different times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Source {
    Session = 1,
    #[cfg(target_os = "linux")]
    Freedesktop = 2,
    #[cfg(target_os = "linux")]
    Gnome = 4,
}

/// The profile owner serializes transitions with ordinary command authorization.
#[derive(Default)]
pub struct Screens(u8);

impl Screens {
    /// True when exposing task content is forbidden by at least one source.
    pub fn hidden(&self) -> bool {
        self.0 != 0
    }

    /// Return true only on a visibility change, including the last unlock.
    pub fn update(&mut self, source: Source, locked: bool) -> bool {
        let hidden = self.hidden();
        if locked {
            self.0 |= source as u8;
        } else {
            self.0 &= !(source as u8);
        }
        self.hidden() != hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Duplicate signals should not restart a content subscription.
    #[test]
    fn duplicate_events_do_not_wake_clients() {
        let mut screens = Screens::default();
        assert!(!screens.update(Source::Session, false));
        assert!(screens.update(Source::Session, true));
        assert!(!screens.update(Source::Session, true));
        assert!(screens.hidden());
        assert!(screens.update(Source::Session, false));
        assert!(!screens.hidden());
    }

    /// A delayed unlock cannot override a lock still held by another source.
    #[cfg(target_os = "linux")]
    #[test]
    fn all_sources_must_unlock() {
        let sources = [Source::Gnome, Source::Freedesktop, Source::Session];
        for &first in &sources {
            for &last in &sources {
                let mut screens = Screens::default();
                assert!(screens.update(first, true));
                for &source in &sources {
                    assert!(!screens.update(source, true));
                }
                for &source in &sources {
                    if source != last {
                        assert!(!screens.update(source, false));
                        assert!(screens.hidden());
                    }
                }
                assert!(screens.update(last, false));
                assert!(!screens.hidden());
            }
        }
    }
}
