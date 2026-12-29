use super::{Art, Canvas, Clip, Library, Rc, paint};
use rera21_match::battle::BattleSession;

#[derive(Default)]
pub(super) struct Missiles(Vec<Sheet>);

struct Sheet {
    image: String,
    team: Option<usize>,
    body: Option<Rc<Clip>>,
    smoke: Option<Rc<Clip>>,
}

impl Art {
    pub(crate) fn paint_nuclear(
        &mut self,
        canvas: &mut Canvas,
        lib: &Library,
        cam: (i32, i32),
        session: &BattleSession,
    ) {
        for missile in session.nuclear_samples() {
            let team = missile.owner_palette.then(|| {
                self.owner_for_slot(missile.side, missile.house)
                    .paint(self)
                    .0
            });
            let image = missile.image;
            let index = self
                .effects
                .nuclear
                .0
                .iter()
                .position(|s| s.image == image && s.team == team)
                .unwrap_or_else(|| {
                    let body = match team {
                        Some(team) => self.house_palettes.get(team).and_then(|palette| {
                            Clip::load(
                                lib,
                                &self.art_ini,
                                &self.theater,
                                image,
                                palette.clone(),
                                None,
                            )
                            .map(Rc::new)
                        }),
                        None => self.clip(lib, image),
                    };
                    let smoke = self
                        .art_ini
                        .get(image, "Trailer")
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                        .and_then(|name| self.clip(lib, &name));
                    let sheets = &mut self.effects.nuclear.0;
                    sheets.push(Sheet {
                        image: image.to_owned(),
                        team,
                        body,
                        smoke,
                    });
                    sheets.len() - 1
                });
            let sheet = &self.effects.nuclear.0[index];
            let [x, y, z] = missile.position;
            let point = |lift: i32| {
                let (wx, wy) = crate::motion::project_leptons(
                    f64::from(x * 256),
                    f64::from(y * 256),
                    f64::from(lift),
                );
                (556 + wx - cam.0, 480 + wy - cam.1)
            };
            if let Some(smoke) = sheet.smoke.as_ref() {
                for &(elapsed, lift) in missile.trail {
                    if let Some(frame) = smoke.index(elapsed, false) {
                        let (sx, sy) = point(lift);
                        paint(
                            canvas,
                            &mut self.effects.drawn,
                            smoke,
                            missile.firer,
                            frame,
                            sx,
                            sy,
                        );
                    }
                }
            }
            if let Some(body) = sheet.body.as_ref() {
                let (sx, sy) = point(z);
                paint(
                    canvas,
                    &mut self.effects.drawn,
                    body,
                    missile.firer,
                    0,
                    sx,
                    sy,
                );
            }
        }
    }
}
