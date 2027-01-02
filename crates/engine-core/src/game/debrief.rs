//! The way out of a mission. A win runs through its films and its score to the
//! next scenario, the credits or the menu. A loss offers the mission again.
use super::{BattleResponse, BattleSession, Canvas, Game, LoadingScreen, Startup};
use crate::menu::{
    MovieClip,
    campaign_catalog::{self, Closing},
    debrief::{Replay, Score, Tally},
    gallery::{Gallery, Slot},
    results::Stage,
};
use std::collections::VecDeque;
use web_time::{Duration, Instant};

/// The announcer may finish, but not for ever. The battlefield goes dark first.
const LAST_LOOK: Duration = Duration::from_secs(2);
const LAST_WORDS: Duration = Duration::from_secs(7);
/// The mixer needs a moment to take up a new line.
const MIXER_TURN: Duration = Duration::from_millis(250);

#[derive(Debug, PartialEq, Eq)]
enum Act {
    Film(String),
    Score,
    Replay,
    Credits,
    /// Move on to a scenario, with the global variables it starts from.
    Mission(String, u64),
    Load,
    Leave,
}

enum Page {
    Film(Box<MovieClip>),
    Score(Box<Score>),
    Replay(Box<Replay>),
    Credits(Box<Gallery>),
}

pub(super) struct Debrief {
    closing: Closing,
    acts: VecDeque<Act>,
    page: Option<Page>,
    origin: Instant,
    movie_zh: bool,
}

/// Acts of a won mission, up to the point where another one begins.
fn victory(
    closing: &Closing,
    next: impl FnOnce() -> Option<String>,
    last_film: Option<String>,
    globals: u64,
) -> VecDeque<Act> {
    let film = |name: &Option<String>| name.clone().map(Act::Film);
    let mut acts: VecDeque<Act> = [
        film(&closing.won),
        (!closing.skip_score).then_some(Act::Score),
        film(&closing.scored),
        film(&closing.departing),
    ]
    .into_iter()
    .flatten()
    .collect();
    if closing.once {
        acts.push_back(Act::Leave);
    } else if closing.finale {
        acts.extend(last_film.map(Act::Film));
        acts.extend([Act::Credits, Act::Leave]);
    } else {
        acts.push_back(next().map_or(Act::Leave, |map| Act::Mission(map, globals)));
    }
    acts
}

impl Game {
    pub(super) fn resume_score_after_hide(&mut self, hidden_at: Instant, now: Instant) {
        if let Some(results) = &mut self.results {
            results.rail.resume_after_hide(hidden_at, now);
        }
        if let Some(Page::Score(score)) = self.debrief.as_mut().and_then(|d| d.page.as_mut()) {
            score.rail.resume_after_hide(hidden_at, now);
        }
    }

    pub(super) fn score_transitioning(&self) -> bool {
        self.results
            .as_ref()
            .is_some_and(|results| results.rail.transitioning())
            || matches!(self.debrief.as_ref().and_then(|d| d.page.as_ref()), Some(Page::Score(score)) if score.rail.transitioning())
    }

    /// A result is known and the controls no longer answer, though the battle
    /// may still be playing out its last moments.
    pub(super) fn closing(&self) -> bool {
        self.settled_skirmish()
            || self.session.as_deref().and_then(announced).is_some()
            || self.mission_over()
    }

    pub(super) fn mission_over(&self) -> bool {
        self.cfg.campaign
            && matches!(
                self.state,
                Some(BattleResponse::State {
                    winner: Some(_),
                    ..
                })
            )
    }

    /// How long the stopped battle has waited for the announcer. `None` once
    /// there is nothing left to wait for.
    fn last_words(&self, now: Instant) -> Option<Duration> {
        let since =
            |at: Option<Instant>| at.map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        let waited = since(self.over_at);
        (since(self.declared_at) < MIXER_TURN || self.audio.speaking() && waited < LAST_WORDS)
            .then_some(waited)
    }

    /// While speech drains, keep the battlefield visible at first, then
    /// paint a blank frame. The mixer never controls the simulation clock.
    pub(super) fn wait_for_announcer(&self, c: &mut Canvas) -> Option<bool> {
        let waited = self.last_words(self.hud.ui_now())?;
        if waited < LAST_LOOK {
            return Some(false);
        }
        c.clear([0, 0, 0, 255]);
        Some(true)
    }

    /// The verdict to show over the battlefield. A battle that stops on the
    /// step that decides it never comes to show one.
    pub(super) fn verdict(&self) -> Option<u8> {
        if self.over_at.is_some() && self.over_at == self.declared_at {
            return None;
        }
        if !self.cfg.campaign
            && let Some(BattleResponse::State {
                winner: Some(result),
                ..
            }) = &self.state
        {
            return Some(*result);
        }
        self.session.as_deref().and_then(announced)
    }

    pub(super) fn draw_debrief(&mut self, c: &mut Canvas) -> bool {
        if !self.mission_over() {
            return false;
        }
        let now = self.hud.ui_now();
        if self.debrief.is_none() {
            if let Some(painted) = self.wait_for_announcer(c) {
                return painted;
            }
            self.open_debrief(now);
        }
        let hover = self.hover.unwrap_or((-1, -1));
        while let Some(debrief) = &mut self.debrief {
            let Some(page) = &mut debrief.page else {
                match debrief.acts.pop_front() {
                    Some(act) => self.perform(act, now),
                    None => self.finish_debrief(),
                }
                continue;
            };
            let ms = now.saturating_duration_since(debrief.origin).as_millis();
            let showing = match page {
                Page::Score(score) => {
                    let stage = score.draw(c, hover, now);
                    Self::score_cue(&self.audio, stage);
                    if stage == Stage::Opened {
                        self.audio.general("scoreanimsound");
                    }
                    stage != Stage::Gone
                }
                Page::Replay(replay) => {
                    replay.draw(c, hover, now);
                    true
                }
                Page::Film(clip) => {
                    c.clear([0, 0, 0, 255]);
                    clip.draw(c, ms, debrief.movie_zh)
                }
                Page::Credits(roll) => {
                    c.clear([0, 0, 0, 255]);
                    roll.draw(c, ms, debrief.movie_zh)
                }
            };
            if showing {
                return true;
            }
            debrief.page = None;
        }
        // The menu or the loading screen paints the next frame.
        c.clear([0, 0, 0, 255]);
        true
    }

    fn open_debrief(&mut self, now: Instant) {
        self.press_origin = None;
        self.pending_order_tick = None;
        self.pointer_icon = Default::default();
        self.body_hit = None;
        self.key_pan = (0, 0);
        self.audio.hush();
        let won = matches!(
            self.state,
            Some(BattleResponse::State {
                winner: Some(0),
                ..
            })
        );
        let closing = Closing::load(&self.lib, &self.cfg.map);
        let acts = if won {
            let globals = self
                .session
                .as_deref()
                .map_or(0, BattleSession::mission_globals);
            let (profile, side, map) = (&self.cfg.profile, self.cfg.faction, &self.cfg.map);
            victory(
                &closing,
                || closing.next_mission(&self.lib, profile, side, map, globals),
                campaign_catalog::final_film(&self.lib, profile, side),
                globals,
            )
        } else {
            closing
                .lost
                .clone()
                .map(Act::Film)
                .into_iter()
                .chain([Act::Replay])
                .collect()
        };
        self.debrief = Some(Debrief {
            closing,
            acts,
            page: None,
            origin: now,
            movie_zh: self
                .cfg
                .lobby_launch
                .ui
                .chinese_or(crate::menu::movie_chinese_ui(|key| {
                    self.hud.panel_text(key, "")
                })),
        });
    }

    fn perform(&mut self, act: Act, now: Instant) {
        let page = match act {
            Act::Film(name) => {
                // Opening a film also starts its sound, so end all other
                // sound before that.
                self.audio.hush();
                campaign_catalog::play(&self.lib, &name).map(|clip| Page::Film(Box::new(clip)))
            }
            Act::Score => {
                let tally = Tally {
                    seconds: self.sync_match_time(),
                    destroyed: self
                        .session
                        .as_deref()
                        .map_or(0, BattleSession::mission_kills),
                };
                self.audio.screen("score");
                self.debrief.as_ref().map(|d| {
                    Page::Score(Box::new(Score::new(
                        &self.lib, &self.cfg, &d.closing, &tally,
                    )))
                })
            }
            Act::Replay => {
                self.audio.hush();
                Some(Page::Replay(Box::new(Replay::new(&self.lib, &self.cfg))))
            }
            Act::Credits => {
                let mut roll = Box::new(Gallery::new(&self.lib, &self.cfg.profile));
                let ms = self
                    .debrief
                    .as_ref()
                    .map_or(0, |d| now.saturating_duration_since(d.origin).as_millis());
                roll.play(&self.lib, Slot::Credits, ms).then(|| {
                    self.audio.screen("credits");
                    Page::Credits(roll)
                })
            }
            Act::Mission(map, globals) => {
                let film = campaign_catalog::opening_film(&self.lib, &map);
                self.cfg.map = map;
                self.cfg.mission_globals = globals;
                if let Some(debrief) = &mut self.debrief {
                    debrief.acts = film.map(Act::Film).into_iter().chain([Act::Load]).collect();
                }
                None
            }
            Act::Load => {
                self.clear_battle();
                self.audio.screen("loading");
                let screen = LoadingScreen::from_save(&self.lib, &self.cfg);
                self.startup = Some(Startup::begin(screen, true));
                return;
            }
            Act::Leave => return self.finish_debrief(),
        };
        if let Some(debrief) = &mut self.debrief {
            debrief.page = page;
        }
    }

    fn finish_debrief(&mut self) {
        self.debrief = None;
        if self.direct {
            self.quit = true;
        }
        self.leave_battle();
    }

    fn end_page(&mut self) {
        if let Some(debrief) = &mut self.debrief {
            debrief.page = None;
        }
    }

    fn answer_replay(&mut self, again: bool) {
        // A second attempt starts with what the earlier missions left behind.
        let act = if again {
            Act::Mission(self.cfg.map.clone(), self.cfg.mission_globals)
        } else {
            Act::Leave
        };
        if let Some(debrief) = &mut self.debrief {
            debrief.acts = [act].into();
            debrief.page = None;
        }
    }

    /// Escape, Enter and Space skip what is on show. Only a page with a choice
    /// tells them apart.
    pub(super) fn debrief_key(&mut self, key: usize) -> bool {
        let Some(debrief) = &mut self.debrief else {
            return false;
        };
        let (enter, escape) = (key == 13, key == 27);
        match &mut debrief.page {
            Some(Page::Film(_)) if enter || escape || key == 32 => self.end_page(),
            Some(Page::Credits(_)) if enter || escape => self.end_page(),
            Some(Page::Score(score)) if enter || escape => {
                score.rail.proceed();
            }
            Some(Page::Replay(_)) if enter || key == usize::from(b'Y') => self.answer_replay(true),
            Some(Page::Replay(_)) if escape || key == usize::from(b'N') => {
                self.answer_replay(false)
            }
            _ => {}
        }
        true
    }

    pub(super) fn debrief_pointer(&mut self, action: &str, x: i32, y: i32) -> bool {
        let Some(debrief) = &mut self.debrief else {
            return false;
        };
        self.hover = Some((x, y));
        match &mut debrief.page {
            Some(Page::Film(_) | Page::Credits(_))
                if matches!(action, "down" | "right" | "rightdown") =>
            {
                self.end_page()
            }
            Some(Page::Score(score)) => {
                if score.rail.pointer(action, x, y) {
                    self.audio.general("guimainbuttonsound");
                }
            }
            Some(Page::Replay(replay)) => {
                if let Some(again) = replay.pointer(action, x, y) {
                    self.audio.general("guimainbuttonsound");
                    self.answer_replay(again);
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn cancel_debrief_press(&mut self) {
        match self.debrief.as_mut().and_then(|d| d.page.as_mut()) {
            Some(Page::Score(score)) => score.rail.cancel_press(),
            Some(Page::Replay(replay)) => replay.cancel_press(),
            _ => {}
        }
    }

    pub(super) fn debrief_page(&self) -> Option<&'static str> {
        Some(match self.debrief.as_ref()?.page.as_ref()? {
            Page::Film(_) => "film",
            Page::Score(_) => "score",
            Page::Replay(_) => "replay",
            Page::Credits(_) => "credits",
        })
    }
}

/// The declared result of either kind of match, `0` for the player.
pub(super) fn announced(session: &BattleSession) -> Option<u8> {
    session
        .mission_announcement()
        .or_else(|| session.skirmish_announcement())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(name: &str) -> Act {
        Act::Film(name.into())
    }

    #[test]
    fn a_win_plays_its_films_around_the_score_and_moves_on() {
        let closing = Closing {
            won: Some("w.bik".into()),
            scored: Some("s.bik".into()),
            departing: Some("d.bik".into()),
            ..Closing::default()
        };
        assert_eq!(
            victory(&closing, || Some("two.map".into()), None, 5),
            [
                film("w.bik"),
                Act::Score,
                film("s.bik"),
                film("d.bik"),
                Act::Mission("two.map".into(), 5)
            ]
        );
        // Nothing left to play and nowhere to go still ends in the menu.
        assert_eq!(
            victory(&Closing::default(), || None, None, 0),
            [Act::Score, Act::Leave]
        );
    }

    #[test]
    fn the_finale_rolls_the_credits_and_a_single_mission_returns_to_the_menu() {
        let closing = Closing {
            finale: true,
            scored: Some("a.bik".into()),
            ..Closing::default()
        };
        assert_eq!(
            victory(&closing, || unreachable!(), Some("end.bik".into()), 0),
            [
                Act::Score,
                film("a.bik"),
                film("end.bik"),
                Act::Credits,
                Act::Leave
            ]
        );
        let once = Closing {
            once: true,
            skip_score: true,
            finale: true,
            ..Closing::default()
        };
        assert_eq!(victory(&once, || unreachable!(), None, 0), [Act::Leave]);
    }
}
