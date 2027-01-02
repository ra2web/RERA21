//! An automatic attack requires a common movement region. The task force
//! is known before any of its members have been recruited.
use crate::rules::zone::{AMPHIBIOUS, FLY, capabilities, plane};
use rera21_sim::battle::Battle;

type Cell = (i32, i32);

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::mission) enum Route {
    #[default]
    Unrestricted,
    Shared(u8),
    Crossing(u8),
}

impl Route {
    pub(in crate::mission) fn compile<'a>(
        members: impl Iterator<Item = (&'a str, bool, i32)>,
    ) -> Self {
        let mut common = FLY;
        let mut transport = false;
        for (zone, naval, seats) in members {
            if naval {
                if seats == 0 {
                    return Self::Unrestricted;
                }
                transport = true;
            }
            common &= capabilities(zone);
        }
        if transport {
            Self::Crossing(common)
        } else {
            Self::Shared(common)
        }
    }

    pub(super) fn allows(
        self,
        battle: &mut Battle,
        home: Option<Cell>,
        enemy: Option<Cell>,
    ) -> bool {
        match self {
            Self::Unrestricted => true,
            Self::Shared(zone) => zone != 0 && battle.same_base_region(home, enemy, plane(zone)),
            Self::Crossing(zone) => {
                // Passengers and their transport may have no shared movement class.
                (zone == 0 || !battle.same_base_region(home, enemy, plane(zone)))
                    && battle.same_base_region(home, enemy, plane(AMPHIBIOUS))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::zone::{DESTROYER, LAND};
    use rera21_sim::map::{Grid, LandKind};

    #[test]
    fn common_zone_depends_on_the_entire_roster() {
        let foot = ("Infantry", false, 0);
        let vehicle = ("Destroyer", false, 0);
        let air = ("Fly", false, 0);
        let ship = ("Water", true, 0);
        let ferry = ("Amphibious", true, 6);
        for rows in [
            [air, foot, vehicle],
            [vehicle, air, foot],
            [foot, vehicle, air],
        ] {
            assert!(matches!(
                Route::compile(rows.into_iter()),
                Route::Shared(LAND)
            ));
        }
        for rows in [[ship, ferry], [ferry, ship]] {
            assert!(matches!(
                Route::compile(rows.into_iter()),
                Route::Unrestricted
            ));
        }
        assert!(matches!(
            Route::compile([foot, ferry].into_iter()),
            Route::Crossing(LAND)
        ));
        assert_eq!(capabilities("crusherALL"), DESTROYER);
    }

    #[test]
    fn regions_distinguish_empty_centres_transports_and_live_terrain_edits() {
        let mut battle = Battle::new(4, 1, vec![], vec![false; 4]);
        let mut grid = Grid::default();
        grid.resize(4, 1);
        for c in grid.cells_mut() {
            c.land = LandKind::Clear;
        }
        grid.cells_mut()[2].land = LandKind::Water;
        assert!(battle.bind_terrain(grid));
        let home = Some((1, 0));
        let away = Some((3, 0));
        let land = Route::Shared(LAND);
        let ferry = Route::Crossing(LAND);
        assert!(land.allows(&mut battle, None, None));
        assert!(!land.allows(&mut battle, home, None));
        assert!(!land.allows(&mut battle, home, away));
        assert!(ferry.allows(&mut battle, home, away));
        assert!(!ferry.allows(&mut battle, home, None));
        assert!(Route::Unrestricted.allows(&mut battle, home, None));
        battle.terrain_grid_mut().unwrap().cell_mut(2).unwrap().land = LandKind::Clear;
        assert!(land.allows(&mut battle, home, away));
        assert!(!ferry.allows(&mut battle, home, away));
    }
}
