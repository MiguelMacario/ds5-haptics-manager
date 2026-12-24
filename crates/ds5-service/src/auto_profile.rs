//! Applies a game's profile when Steam opens it, and undoes it when it
//! closes. Only decides: `Service` looks for the game and acts.
//!
//! Whoever chose a profile by hand, or with `ds5-profile`, is left alone.

/// A game that runs now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    pub appid: String,
    /// As Steam writes it, which is also the name of its profile.
    pub name: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Act {
    Nothing,
    Apply(String),
    Undo,
}

/// Looks without the game before it counts as closed: between a launcher
/// and the game itself there may be a moment with neither.
const GONE_AFTER: u8 = 2;

#[derive(Default)]
pub struct Watch {
    game: Option<Game>,
    missed: u8,
    /// The profile applied here, to be undone here.
    ours: Option<String>,
    /// The open game had no profile: one made now is for now.
    without: bool,
}

impl Watch {
    /// The game that is open, launchers and pauses aside.
    pub fn game(&self) -> Option<&Game> {
        self.game.as_ref()
    }

    /// `active`: the profile in use. `saved`: whether a game has one.
    pub fn look(&mut self, running: Option<Game>, active: Option<&str>, saved: impl Fn(&str) -> bool) -> Act {
        match running {
            Some(game) if self.game.as_ref() == Some(&game) => {
                self.missed = 0;
                if !saved(&game.name) {
                    self.without = true;
                } else if std::mem::take(&mut self.without) && active.is_none() {
                    self.ours = Some(game.name.clone());
                    return Act::Apply(game.name);
                }
                Act::Nothing
            }
            Some(game) => {
                let name = game.name.clone();
                self.game = Some(game);
                self.missed = 0;
                self.without = !saved(&name);
                let ours = self.ours.take().is_some_and(|o| active == Some(o.as_str()));
                if active.is_some() && !ours {
                    Act::Nothing
                } else if saved(&name) {
                    self.ours = Some(name.clone());
                    Act::Apply(name)
                } else if ours {
                    Act::Undo
                } else {
                    Act::Nothing
                }
            }
            None if self.game.is_none() => Act::Nothing,
            None => {
                self.missed += 1;
                if self.missed < GONE_AFTER {
                    return Act::Nothing;
                }
                self.game = None;
                self.missed = 0;
                let ours = self.ours.take().is_some_and(|o| active == Some(o.as_str()));
                if ours { Act::Undo } else { Act::Nothing }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str) -> Option<Game> {
        Some(Game { appid: name.len().to_string(), name: name.into() })
    }

    #[test]
    fn a_profile_lives_as_long_as_its_game() {
        let mut w = Watch::default();
        let saved = |n: &str| n == "Hades";
        assert_eq!(w.look(None, None, saved), Act::Nothing);
        assert_eq!(w.look(game("Hades"), None, saved), Act::Apply("Hades".into()));
        assert_eq!(w.look(game("Hades"), Some("Hades"), saved), Act::Nothing, "once");
        // From the launcher to the game.
        assert_eq!(w.look(None, Some("Hades"), saved), Act::Nothing);
        assert_eq!(w.look(game("Hades"), Some("Hades"), saved), Act::Nothing);
        assert_eq!(w.look(None, Some("Hades"), saved), Act::Nothing);
        assert_eq!(w.look(None, Some("Hades"), saved), Act::Undo);
        assert!(w.game().is_none());
        assert_eq!(w.look(None, None, saved), Act::Nothing);
    }

    #[test]
    fn what_someone_chose_is_left_alone() {
        let saved = |_: &str| true;
        let mut w = Watch::default();
        assert_eq!(w.look(game("Hades"), Some("Outro"), saved), Act::Nothing, "chosen before");
        assert_eq!((w.look(None, Some("Outro"), saved), w.look(None, Some("Outro"), saved)), (Act::Nothing, Act::Nothing));
        // Applied here, then undone or changed by hand while playing.
        for active in [None, Some("Outro")] {
            let mut w = Watch::default();
            assert_eq!(w.look(game("Hades"), None, saved), Act::Apply("Hades".into()));
            assert_eq!(w.look(game("Hades"), active, saved), Act::Nothing);
            assert_eq!((w.look(None, active, saved), w.look(None, active, saved)), (Act::Nothing, Act::Nothing));
        }
    }

    #[test]
    fn a_profile_made_while_playing_is_for_now() {
        let mut w = Watch::default();
        let (yes, no) = (|_: &str| true, |_: &str| false);
        assert_eq!(w.look(game("Hades"), None, no), Act::Nothing);
        assert_eq!(w.look(game("Hades"), None, yes), Act::Apply("Hades".into()));
        assert_eq!(w.look(game("Hades"), Some("Hades"), yes), Act::Nothing);
        assert_eq!(w.look(game("Hades"), None, yes), Act::Nothing, "undone by hand");
        // Deleted, and made again.
        assert_eq!(w.look(game("Hades"), None, no), Act::Nothing);
        assert_eq!(w.look(game("Hades"), None, yes), Act::Apply("Hades".into()));
        assert_eq!((w.look(None, Some("Hades"), yes), w.look(None, Some("Hades"), yes)), (Act::Nothing, Act::Undo));
        // Made while another, chosen by hand, is in use.
        let mut w = Watch::default();
        w.look(game("Hades"), Some("Outro"), no);
        assert_eq!(w.look(game("Hades"), Some("Outro"), yes), Act::Nothing);
        assert_eq!(w.look(game("Hades"), None, yes), Act::Nothing, "to undo that one is not to ask for this");
    }

    #[test]
    fn one_game_after_another() {
        let mut w = Watch::default();
        let saved = |n: &str| n != "Sem perfil";
        assert_eq!(w.look(game("Hades"), None, saved), Act::Apply("Hades".into()));
        assert_eq!(w.look(game("Celeste"), Some("Hades"), saved), Act::Apply("Celeste".into()));
        assert_eq!(w.look(game("Sem perfil"), Some("Celeste"), saved), Act::Undo);
        assert_eq!((w.look(None, None, saved), w.look(None, None, saved)), (Act::Nothing, Act::Nothing));
    }
}
