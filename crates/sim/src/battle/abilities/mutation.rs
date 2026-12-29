//! Mutation delayed birth, crew survivors (残员逃逸), and delayed spawn queues.
//! Baseline: `InfantryMutationSystem`, `CrewedTrait`, `AirSpawnTrait` pause/regen.

use alloc::vec::Vec;

/// Pending genetic-mutator infantry replacement after death animation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MutationJob {
    /// Absolute tick when the mutant may spawn.
    pub ready_at: u32,
    /// Mutant infantry type index (from Anim→MakeInfantry / animToInfantry).
    pub infantry_type: u16,
    pub victim: MutationVictim,
}

/// An infantryman that died of mutation. The mutant takes its place.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MutationVictim {
    pub id: u32,
    /// Animation that ends with the birth, or zero to wait for the bound duration.
    pub animation: u64,
    /// House that owns the mutant. The lethal hit decides it.
    pub owner: u8,
    pub house: Option<u32>,
    pub x: i32,
    pub y: i32,
    /// Preferred sub-cell (0..=3); match places around it.
    pub sub_cell: u8,
    pub on_bridge: bool,
}

/// Crew that leaves a sold unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurvivorPlan {
    pub x: i32,
    pub y: i32,
    pub side: u8,
    /// The owner faction selected when the building was evacuated.
    pub faction: u8,
    /// Count of ordinary crew infantry to spawn (≤5 buildings, ≤1 vehicles).
    pub crew_count: u8,
    /// When true, replace the last spawn with an engineer (construction yard).
    pub last_is_engineer: bool,
    pub from_building: bool,
    pub source: u32,
}

/// Delayed child spawn (missile / aircraft regen or launch pause).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DelayedSpawn {
    pub ready_at: u32,
    pub parent: u32,
    pub side: u8,
    pub x: i32,
    pub y: i32,
    /// Child type index.
    pub child_type: u16,
    /// 0 = regen into storage, 1 = launch pause complete, 2 = generic delay birth.
    pub kind: u8,
    pub ammo: u8,
}

/// Mutation / survivor / delayed-spawn queues + animation binding.
#[derive(Default)]
pub struct MutationQueue {
    pending: Vec<MutationJob>,
    survivors: Vec<SurvivorPlan>,
    delayed: Vec<DelayedSpawn>,
    /// MakeInfantry duration in ticks; 0 = mutation disabled.
    pub anim_duration: u32,
    /// Infantry type index produced by the mutate animation.
    pub anim_infantry: u16,
    pub ion_ticks: u32,
}

impl MutationQueue {
    /// Bind death→infantry animation (`MakeInfantry` + duration).
    pub fn bind_animation(&mut self, infantry_type: u16, duration_ticks: u32) {
        self.anim_infantry = infantry_type;
        self.anim_duration = duration_ticks;
    }

    /// Queue a mutation birth if animation is bound. Returns false when skipped.
    pub fn enqueue_mutation(&mut self, now: u32, victim: MutationVictim) -> bool {
        if self.anim_duration == 0 || self.anim_infantry == 0 {
            return false;
        }
        self.pending.push(MutationJob {
            ready_at: now.saturating_add(self.anim_duration),
            infantry_type: self.anim_infantry,
            victim,
        });
        true
    }

    /// Push a survivor ejection plan for match to spawn.
    pub fn enqueue_survivors(&mut self, plan: SurvivorPlan) {
        if plan.crew_count == 0 {
            return;
        }
        self.survivors.push(plan);
    }

    /// Schedule a delayed child spawn.
    pub fn enqueue_delayed(&mut self, job: DelayedSpawn) {
        self.delayed.push(job);
    }

    /// Drain mutation jobs due at `now` into `out` (stable pending order).
    pub fn drain_mutations(
        &mut self,
        now: u32,
        out: &mut Vec<MutationJob>,
        live: impl Fn(u64) -> bool,
    ) {
        out.clear();
        self.pending.retain(|job| {
            let animation = job.victim.animation;
            if (animation == 0 && job.ready_at > now) || (animation != 0 && live(animation)) {
                return true;
            }
            out.push(*job);
            false
        });
    }

    /// Drain all pending survivor plans.
    pub fn drain_survivors(&mut self, out: &mut Vec<SurvivorPlan>) {
        out.clear();
        out.append(&mut self.survivors);
    }

    /// Drain delayed spawns due at `now`.
    pub fn drain_delayed(&mut self, now: u32, out: &mut Vec<DelayedSpawn>) {
        out.clear();
        let mut i = 0;
        while i < self.delayed.len() {
            if self.delayed[i].ready_at <= now {
                out.push(self.delayed.swap_remove(i));
            } else {
                i += 1;
            }
        }
    }

    #[cfg(test)]
    pub fn pending_mutations(&self) -> &[MutationJob] {
        &self.pending
    }

    /// Copy jobs whose `ready_at <= now` into `out` (does not remove).
    pub fn collect_due_mutations(&self, now: u32, out: &mut Vec<MutationJob>) {
        out.clear();
        for job in &self.pending {
            if job.ready_at <= now {
                out.push(*job);
            }
        }
    }

    /// Copy delayed spawns whose `ready_at <= now` into `out` (does not remove).
    pub fn collect_due_delayed(&self, now: u32, out: &mut Vec<DelayedSpawn>) {
        out.clear();
        for job in &self.delayed {
            if job.ready_at <= now {
                out.push(*job);
            }
        }
    }
}

/// Crew survivor count from refund value and side divisor.
/// Vehicles clamp to 1; buildings clamp to 5. Fractional (0,1) → 1.
pub fn survivor_count(refund: u32, divisor: u16, is_vehicle: bool) -> u8 {
    if divisor == 0 || refund == 0 {
        return 0;
    }
    let raw = refund / u32::from(divisor);
    let count = if raw == 0 {
        // 0 < refund/divisor < 1 → 1
        if refund < u32::from(divisor) { 1u32 } else { 0 }
    } else {
        raw
    };
    let cap = if is_vehicle { 1u32 } else { 5u32 };
    count.min(cap) as u8
}

/// Side → crew divisor selector (0=GDI/allied, 1=Nod/soviet, 4=Third).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CrewTables {
    pub escape_1000: u16,
    pub allied_divisor: u16,
    pub soviet_divisor: u16,
    pub third_divisor: u16,
    pub allied_crew: u16,
    pub soviet_crew: u16,
    pub third_crew: u16,
    pub engineer: u16,
    pub technician: u16,
}

impl CrewTables {
    pub fn divisor_for_side(self, side_type: u8) -> u16 {
        match side_type {
            0 => self.allied_divisor,
            1 => self.soviet_divisor,
            4 => self.third_divisor,
            _ => 0,
        }
    }

    pub fn crew_type_for_side(self, side_type: u8) -> u16 {
        match side_type {
            0 => self.allied_crew,
            1 => self.soviet_crew,
            4 => self.third_crew,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survivor_count_clamps_and_fraction() {
        assert_eq!(survivor_count(50, 100, true), 1);
        assert_eq!(survivor_count(250, 100, true), 1);
        assert_eq!(survivor_count(250, 100, false), 2);
        assert_eq!(survivor_count(900, 100, false), 5);
        assert_eq!(survivor_count(0, 100, false), 0);
    }

    #[test]
    fn mutation_drains_by_ready_tick() {
        let mut q = MutationQueue::default();
        q.bind_animation(7, 10);
        let victim = MutationVictim {
            id: 1,
            animation: 0,
            owner: 0,
            house: None,
            x: 3,
            y: 4,
            sub_cell: 0,
            on_bridge: false,
        };
        assert!(q.enqueue_mutation(5, victim));
        let mut out = Vec::new();
        q.drain_mutations(14, &mut out, |_| false);
        assert!(out.is_empty());
        q.drain_mutations(15, &mut out, |_| false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].infantry_type, 7);
        assert_eq!(out[0].victim, victim);
    }
}
