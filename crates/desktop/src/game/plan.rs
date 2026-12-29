use super::{
    BattleView, CAM_ORIGIN_X, CAM_ORIGIN_Y, Canvas, Capture, Game, Input, Mode, Pose, Terrain,
};
use rera21_match::battle::{BattleSession, PlanBlock, PlannedOrder, Request};
use std::collections::HashMap;
use std::time::Instant;

use crate::canvas::Image;

// Each branch stores the original formation order and references shared
// nodes by index. A circuit is a suffix, never a list of replicated orders.
#[derive(Default)]
struct Branch {
    members: Vec<u32>,
    nodes: Vec<usize>,
    repeat: Option<usize>,
    // Offset into the canonical circuit. Joining at B in A-B-C-A
    // must not reverse B-C after one of the shared points is removed.
    entrance: usize,
}

impl Branch {
    fn tail(&self) -> Option<usize> {
        self.nodes.last().copied()
    }

    fn destination(&self, index: usize) -> usize {
        if self.repeat == Some(index) {
            self.nodes[index + self.entrance]
        } else {
            self.nodes[index]
        }
    }

    fn remove_node(&mut self, pos: usize) {
        self.nodes.remove(pos);
        let Some(start) = self.repeat else {
            return;
        };
        let entry = start + self.entrance;
        let start = start - usize::from(pos < start);
        let next = entry - usize::from(pos < entry);
        self.entrance = if next == self.nodes.len() {
            0
        } else {
            next - start
        };
        if self.nodes.len() >= start + 3 {
            self.repeat = Some(start);
        } else {
            // The closing edge is gone. Keep only points reachable from
            // this group's entry on the remaining one-way path.
            self.nodes.drain(start..start + self.entrance);
            self.repeat = None;
            self.entrance = 0;
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Scold {
    Notice,
    OrderAndNotice,
}

#[derive(Default)]
pub(super) struct Plan {
    pub(super) active: bool,
    steps: Vec<PlannedOrder>,
    branches: Vec<Branch>,
    owner: HashMap<u32, usize>,
    selected: Option<usize>,
    notice: Option<(Instant, &'static str, &'static str)>,
    revision: u64,
    added_cues: usize,
    scold: Option<Scold>,
}

const INVALID: (&str, &str) = ("msg:planningmodeinvalidnodex", "无法在此处添加路径点。");
const MIXED: (&str, &str) = ("msg:planningmodeheterosel", "所选单位必须位于同一条路径。");

impl Plan {
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    /// The first link fans out from each selected unit. Subsequent links
    /// each start at one waypoint, regardless of formation size.
    pub(super) fn added_cues(&self) -> usize {
        self.added_cues.max(1)
    }

    fn clear_route(&mut self) {
        self.added_cues = 0;
        self.scold = None;
        self.active = false;
        self.steps.clear();
        self.branches.clear();
        self.owner.clear();
        self.selected = None;
    }
    pub(super) fn cancel(&mut self) {
        self.clear_route();
        self.notice = None;
    }
    pub(super) fn deselect(&mut self) {
        self.selected = None;
    }

    fn pop(&mut self) {
        let Some(i) = self.selected.take().filter(|&i| i < self.steps.len()) else {
            return;
        };
        self.steps.remove(i);
        for branch in &mut self.branches {
            if let Some(pos) = branch.nodes.iter().position(|&node| node == i) {
                branch.remove_node(pos);
                if self.selected.is_none() {
                    self.selected = branch
                        .nodes
                        .get(pos)
                        .or_else(|| branch.repeat.and_then(|start| branch.nodes.get(start)))
                        .map(|&n| n - usize::from(n > i));
                }
            }
            for node in &mut branch.nodes {
                *node -= usize::from(*node > i);
            }
        }
        let count = self.branches.len();
        self.branches.retain(|b| !b.nodes.is_empty());
        if self.branches.len() != count {
            self.owner.clear();
            for (index, branch) in self.branches.iter().enumerate() {
                self.owner
                    .extend(branch.members.iter().map(|&id| (id, index)));
            }
        }
    }

    fn error(&mut self, now: Instant, (key, text): (&'static str, &'static str)) {
        self.notice = Some((now, key, text));
        self.scold = Some(Scold::Notice);
    }
    pub(super) fn begin(&mut self, now: Instant, button: bool) {
        self.notice = Some(if button {
            (
                now,
                "msg:planningmodeintro1button",
                "进入路径点模式。再次单击路径点按钮退出。",
            )
        } else {
            (
                now,
                "msg:planningmodeintro1key",
                "进入路径点模式。松开路径点功能键退出。",
            )
        });
        self.active = true;
    }
    pub(super) fn take_prompt(&mut self) -> Option<(Instant, &'static str, &'static str)> {
        self.notice.take()
    }
    pub(super) fn reject(&mut self, cmd: crate::commands::Command, now: Instant) -> bool {
        use crate::commands::Command::*;
        let (key, text) = match cmd {
            StopObject => ("msg:planningmodenostop", "路径点模式下无法停止。"),
            ScatterObject => ("msg:planningmodenoscatter", "路径点模式下无法散开。"),
            DeployObject => ("msg:planningmodenodeploy", "路径点模式下无法部署。"),
            GuardObject => ("msg:planningmodenoguardarea", "路径点模式下无法就地守卫。"),
            _ => return false,
        };
        self.error(now, (key, text));
        // A rejected unit order and its warning each request feedback.
        // Area guard is a mode restriction with only a warning.
        if cmd != GuardObject {
            self.scold = Some(Scold::OrderAndNotice);
        }
        true
    }
    fn hit(&self, at: (i32, i32), land: &Terrain, view: &BattleView) -> Option<usize> {
        if !self.active {
            return None;
        }
        self.steps.iter().position(|step| {
            anchor(step, land, view.camera, &view.poses).is_some_and(|(x, y)| {
                (-8..8).contains(&(at.0 - x)) && (-8..8).contains(&(at.1 - y))
            })
        })
    }
    pub(super) fn release_node(&mut self, pressed: usize, released: Option<usize>, now: Instant) {
        if self.active && released == Some(pressed) && pressed < self.steps.len() {
            self.selected = Some(pressed);
            self.notice = Some((
                now,
                "msg:planningmodedeletehelp",
                "已选中路径点，按 Delete 删除。",
            ));
        }
    }
    /// Non-unit requests can still update the economy or advance the battle.
    /// An unsupported unit action must never escape as an immediate command.
    pub(super) fn record(
        &mut self,
        request: Request,
        session: Option<&BattleSession>,
        now: Instant,
    ) -> Result<(), Request> {
        use crate::commands::Command;
        match &request {
            Request::Start(_)
            | Request::Step { .. }
            | Request::State {}
            | Request::Produce { .. }
            | Request::Cancel {}
            | Request::Repair { .. }
            | Request::Build { .. }
            | Request::PauseBuild { .. }
            | Request::Place { .. }
            | Request::Sell { .. }
            | Request::SellWall { .. }
            | Request::CancelBuild { .. }
            | Request::CancelAllBuild { .. }
            | Request::Support { .. }
            | Request::ChronoShift { .. } => return Err(request),
            _ => {}
        }
        let Some(session) = session else {
            return Ok(());
        };
        let step = match PlannedOrder::from_request(request) {
            Ok(step) => step,
            Err(request) => {
                let command = match request {
                    Request::Stop { .. } => Command::StopObject,
                    Request::Guard { .. } => Command::GuardObject,
                    Request::Scatter { .. } => Command::ScatterObject,
                    Request::Deploy { .. }
                    | Request::DeploySelected { .. }
                    | Request::Unload { .. } => Command::DeployObject,
                    _ => {
                        self.error(
                            now,
                            ("msg:planningmodeunsupported", "该操作不支持路径点模式。"),
                        );
                        return Ok(());
                    }
                };
                self.reject(command, now);
                return Ok(());
            }
        };
        let Ok(tail) = self.common_tail(step.ids()) else {
            self.error(now, MIXED);
            return Ok(());
        };
        if tail.is_some()
            && self
                .branches
                .iter()
                .any(|b| b.tail() == tail && b.repeat.is_some())
        {
            self.error(now, INVALID);
            return Ok(());
        }
        if let Err(reason) = session.check_waypoint(&self.steps, &step) {
            let (key, text) = match reason {
                PlanBlock::Locked => return Ok(()),
                PlanBlock::Aircraft => ("msg:planningmodenoaircraft", "战机不能使用路径点。"),
                PlanBlock::Building => ("msg:planningmodenobuildings", "建筑不能使用路径点。"),
                PlanBlock::Terminal => ("msg:postterminatingcommand", "上一条指令已结束路径。"),
                PlanBlock::Continuous => ("msg:postcontinualcommand", "上一条指令将持续执行。"),
                PlanBlock::Invalid => ("msg:planningmodeinvalidnodex", "无法在此处添加路径点。"),
            };
            self.error(now, (key, text));
            return Ok(());
        }
        self.push(step);
        Ok(())
    }

    fn branch_of(&self, actor: u32) -> Option<&Branch> {
        self.branches.get(*self.owner.get(&actor)?)
    }

    fn new_branch(&mut self, branch: Branch) {
        let index = self.branches.len();
        self.owner
            .extend(branch.members.iter().map(|&id| (id, index)));
        self.branches.push(branch);
    }

    fn common_tail(&self, ids: &[u32]) -> Result<Option<usize>, ()> {
        let tail = |&actor: &u32| self.branch_of(actor).and_then(Branch::tail);
        let mut ends = ids.iter().map(tail);
        let first = ends.next().flatten();
        if ends.any(|end| end != first) {
            Err(())
        } else {
            Ok(first)
        }
    }

    fn push(&mut self, step: PlannedOrder) {
        self.selected = None;
        let i = self.steps.len();
        let current = step
            .members()
            .first()
            .and_then(|&id| self.branch_of(id))
            .and_then(Branch::tail);
        self.added_cues = if current.is_none() {
            step.ids().len()
        } else {
            1
        };
        if let Some(tail) = current {
            for branch in self.branches.iter_mut().filter(|b| b.tail() == Some(tail)) {
                branch.nodes.push(i);
            }
        } else {
            self.new_branch(Branch {
                members: step.members().to_vec(),
                nodes: vec![i],
                repeat: None,
                entrance: 0,
            });
        }
        self.steps.push(step);
        self.revision = self.revision.wrapping_add(1);
    }

    /// An ordinary press on an existing marker may close a circuit only on
    /// the selection's own path, with two nodes *after* the chosen marker.
    fn can_close(&self, ids: &[u32], at: usize) -> bool {
        if ids.is_empty() || at >= self.steps.len() {
            return false;
        }
        let Ok(Some(tail)) = self.common_tail(ids) else {
            return false;
        };
        self.branches
            .iter()
            .filter(|b| b.tail() == Some(tail))
            .all(|b| {
                b.repeat.is_none()
                    && b.nodes
                        .iter()
                        .position(|&v| v == at)
                        .is_some_and(|start| start + 3 <= b.nodes.len())
            })
    }

    fn close(
        &mut self,
        ids: &[u32],
        at: usize,
        now: Instant,
        eligible: impl Fn(u32) -> bool,
    ) -> bool {
        if !self.can_close(ids, at) {
            self.error(now, INVALID);
            return false;
        }
        let tail = self.branch_of(ids[0]).and_then(Branch::tail);
        for branch in self.branches.iter().filter(|b| b.tail() == tail) {
            let start = branch.nodes.iter().position(|&v| v == at).unwrap();
            if branch.members.iter().any(|&id| !eligible(id)) {
                self.error(
                    now,
                    (
                        "msg:planningmodenopatrolloopx",
                        "所选部队不支持移动攻击，无法巡逻。",
                    ),
                );
                return false;
            }
            if branch.nodes[start..]
                .iter()
                .any(|&i| !self.steps[i].patrol_leg())
            {
                self.error(now, INVALID);
                return false;
            }
        }
        for branch in self.branches.iter_mut().filter(|b| b.tail() == tail) {
            let start = branch.nodes.iter().position(|&v| v == at).unwrap();
            branch.repeat = Some(start);
            for &node in &branch.nodes[start..] {
                self.steps[node].make_advance();
            }
        }
        self.added_cues = 1;
        self.revision = self.revision.wrapping_add(1);
        self.selected = None;
        self.notice = Some((
            now,
            "msg:planningmodeloophelp",
            "已建立巡逻循环。下达新命令即可停止巡逻。",
        ));
        true
    }

    /// An explicit join leaves the selected branch's one-way prefix in
    /// place. Joining in the middle of a loop rotates the new group's entry
    /// point without changing the original group's first destination.
    fn join(
        &mut self,
        ids: &[u32],
        at: usize,
        now: Instant,
        eligible: impl Fn(u32) -> bool,
    ) -> bool {
        let Ok(tail) = self.common_tail(ids) else {
            self.error(now, MIXED);
            return false;
        };
        if ids.is_empty() || at >= self.steps.len() {
            return false;
        }
        if tail.is_some_and(|i| !self.steps[i].patrol_leg()) {
            self.error(now, INVALID);
            return false;
        }
        let Some((target, at_index)) = self
            .branches
            .iter()
            .find_map(|b| Some((b, b.nodes.iter().position(|&n| n == at)?)))
        else {
            return false;
        };
        let (from, repeat, entrance) = match target.repeat {
            Some(start) if start <= at_index => (start, Some(0), at_index - start),
            Some(start) => (at_index, Some(start - at_index), target.entrance),
            None => (at_index, None, 0),
        };
        let suffix = target.nodes[from..].to_vec();
        // A shared path cannot transplant an actor-specific mission (for
        // example a capture or a transport order) onto a different actor.
        if suffix.iter().any(|&node| !self.steps[node].patrol_leg()) {
            self.error(now, INVALID);
            return false;
        }
        let joining = |b: &&Branch| b.tail() == tail;
        if self
            .branches
            .iter()
            .filter(joining)
            .any(|b| b.repeat.is_some() || b.nodes.iter().any(|n| suffix.contains(n)))
        {
            self.error(now, INVALID);
            return false;
        }
        if ids
            .iter()
            .copied()
            .chain(
                self.branches
                    .iter()
                    .filter(joining)
                    .flat_map(|b| b.members.iter().copied()),
            )
            .any(|id| !eligible(id))
        {
            self.error(
                now,
                if repeat.is_some() {
                    (
                        "msg:planningmodenojoinpatrolx",
                        "所选部队无法加入巡逻循环。",
                    )
                } else {
                    ("msg:planningmodenomergex", "所选部队无法合并路径。")
                },
            );
            return false;
        }
        if tail.is_none() {
            self.new_branch(Branch {
                members: ids.to_vec(),
                nodes: suffix,
                repeat,
                entrance,
            });
        } else {
            for branch in self.branches.iter_mut().filter(|b| b.tail() == tail) {
                branch.repeat = repeat.map(|start| branch.nodes.len() + start);
                branch.entrance = entrance;
                branch.nodes.extend_from_slice(&suffix);
            }
        }
        self.added_cues = 1;
        self.revision = self.revision.wrapping_add(1);
        self.selected = None;
        self.notice = Some((now, "msg:mergedwaypoints", "已合并路径。"));
        true
    }

    fn take_program(&mut self) -> Vec<PlannedOrder> {
        // A linear plan without a join is already in the precise input
        // order, including interleaved commands from independent squads.
        if self.branches.iter().all(|b| b.repeat.is_none())
            && self.branches.iter().map(|b| b.nodes.len()).sum::<usize>() == self.steps.len()
        {
            return std::mem::take(&mut self.steps);
        }
        self.compile()
    }

    /// Emit each shared leg as one order. Two units reaching it together
    /// must use the same formation and a common command sequence number.
    /// A patrol is a terminal instruction, so the dependency graph here
    /// contains only finite steps and one instruction per circuit entry.
    fn compile(&self) -> Vec<PlannedOrder> {
        #[derive(Default)]
        struct Leg {
            members: Vec<u32>,
            predecessors: usize,
            next: Option<usize>,
            circuit: Option<Vec<(i32, i32)>>,
        }
        let mut legs = Vec::new();
        legs.resize_with(self.steps.len(), Leg::default);
        for branch in &self.branches {
            let finite = branch.repeat.unwrap_or(branch.nodes.len());
            let circuit = branch.repeat.map(|start| {
                let entry = branch.destination(start);
                legs[entry].circuit.get_or_insert_with(|| {
                    let (before, after) = branch.nodes[start..].split_at(branch.entrance);
                    after
                        .iter()
                        .chain(before)
                        .map(|&n| self.steps[n].cell().expect("validated patrol leg"))
                        .collect()
                });
                entry
            });
            let mut prev: Option<usize> = None;
            for node in branch.nodes[..finite].iter().copied().chain(circuit) {
                if let Some(p) = prev {
                    if legs[p].next.is_none() {
                        legs[p].next = Some(node);
                        legs[node].predecessors += 1;
                    } else {
                        debug_assert_eq!(legs[p].next, Some(node));
                    }
                }
                legs[node].members.extend_from_slice(&branch.members);
                prev = Some(node);
            }
        }
        // Prefer input order between independent commands. A prefix may
        // have been created after the path it joins.
        let mut ready: std::collections::BTreeSet<usize> = legs
            .iter()
            .enumerate()
            .filter(|(_, leg)| !leg.members.is_empty() && leg.predecessors == 0)
            .map(|(n, _)| n)
            .collect();
        let mut out = Vec::with_capacity(self.steps.len());
        while let Some(n) = ready.pop_first() {
            let leg = std::mem::take(&mut legs[n]);
            let order = if let Some(cells) = leg.circuit {
                PlannedOrder::patrol(leg.members, cells)
            } else {
                self.steps[n].for_members(leg.members)
            };
            out.push(order);
            if let Some(next) = leg.next {
                legs[next].predecessors -= 1;
                if legs[next].predecessors == 0 {
                    ready.insert(next);
                }
            }
        }
        debug_assert!(legs.iter().all(|leg| leg.members.is_empty()));
        out
    }

    pub(super) fn draw(
        &self,
        c: &mut Canvas,
        land: &Terrain,
        view: &BattleView,
        input: &Input,
        marker: Option<&Image>,
    ) -> bool {
        if !self.active || self.steps.is_empty() {
            return false;
        }
        let hovered = if input.mode == Mode::Normal
            && input.drag.is_none()
            && input.field.in_raster(input.hover)
        {
            self.hit(input.hover, land, view)
                .filter(|&i| input.selected.is_empty() || self.can_close(&input.selected, i))
        } else {
            None
        };
        let position = |n: usize| anchor(&self.steps[n], land, view.camera, &view.poses);
        let color = |n: usize| {
            let step = &self.steps[n];
            if step.attack() && !step.advance() {
                [255, 115, 115, 255]
            } else {
                MOVE
            }
        };
        // Highlight shared legs after drawing every inactive incoming branch.
        for active in [false, true] {
            let edge = if active { WHITE } else { BLACK };
            for (index, branch) in self.branches.iter().enumerate() {
                let selected = self.selected.is_some_and(|i| branch.nodes.contains(&i))
                    || input
                        .selected
                        .iter()
                        .any(|id| self.owner.get(id) == Some(&index));
                if selected != active {
                    continue;
                }
                let mut draw = |start, idx| {
                    if let Some(end) = position(idx) {
                        segment(c, start, end, color(idx), edge, view.tick);
                        if self.steps[idx].advance() {
                            draw_marker(c, start, end, edge, marker);
                        }
                    }
                };
                let first = branch.destination(0);
                for &id in &branch.members {
                    if let Some(p) = crate::input::pose_by_id(&view.poses, id) {
                        draw((p.x, p.y), first);
                    }
                }
                for (i, pair) in branch.nodes.windows(2).enumerate() {
                    if let Some(start) = position(pair[0]) {
                        draw(start, branch.destination(i + 1));
                    }
                }
                if let Some(index) = branch.repeat
                    && let Some(start) = position(*branch.nodes.last().unwrap())
                {
                    draw(start, branch.nodes[index]);
                }
                for &idx in &branch.nodes {
                    let Some(end) = position(idx) else { continue };
                    square(c, end, 4, 1, edge);
                    square(c, end, 3, 3, color(idx));
                }
            }
        }
        for (idx, size) in [(hovered, 8), (self.selected, 12)] {
            if let Some(at) = idx.and_then(position) {
                square(c, at, size, 3, WHITE);
            }
        }
        hovered.is_some()
    }
}

// The planning glyph is a small frame of the mounted cursor sheet. Keep the
// edge test in screen space and clip to the field before touching the canvas.
fn draw_marker(
    c: &mut Canvas,
    (x, y): (i32, i32),
    (u, v): (i32, i32),
    edge: Color,
    glyph: Option<&Image>,
) {
    let Some(img) = glyph else { return };
    let (dx, dy) = (i64::from(u - x), i64::from(v - y));
    if dx * dx + dy * dy < 37 * 37 {
        return;
    }
    let (cx, cy) = ((x + u) / 2, (y + v) / 2);
    if !(-10..c.field_width() + 10).contains(&cx) || !(-10..(c.h as i32 - 32) + 10).contains(&cy) {
        return;
    }
    let (ox, oy) = (img.w as i32 / 2 + 1, img.h as i32 / 2);
    for j in -10i32..=10 {
        for i in -10i32..=10 {
            let (sx, sy) = (ox + i, oy + j);
            let mut value = if i.abs() == 10 || j.abs() == 10 {
                MOVE
            } else {
                edge
            };
            if (0..img.w as i32).contains(&sx) && (0..img.h as i32).contains(&sy) {
                let p = (sy as usize * img.w + sx as usize) * 4;
                let pixel = &img.pixels[p..p + 4];
                if pixel[3] > 0 {
                    value.copy_from_slice(pixel);
                }
            }
            put(c, cx + i, cy + j, value);
        }
    }
}

type Color = [u8; 4];
const WHITE: Color = [255; 4];
const BLACK: Color = [0, 0, 0, 255];
const MOVE: Color = [131, 214, 164, 255];

fn square(c: &mut Canvas, (x, y): (i32, i32), radius: i32, width: i32, color: Color) {
    let inner = radius - width;
    for dy in -radius..radius {
        for dx in -radius..radius {
            if !(-inner..inner).contains(&dy) || !(-inner..inner).contains(&dx) {
                put(c, x + dx, y + dy, color);
            }
        }
    }
}

fn put(c: &mut Canvas, x: i32, y: i32, color: Color) {
    if y < (c.h as i32 - 32) {
        super::target_lines::put_field(c, x, y, color);
    }
}

fn anchor(
    step: &PlannedOrder,
    land: &Terrain,
    cam: (i32, i32),
    poses: &[Pose],
) -> Option<(i32, i32)> {
    if let Some((x, y)) = step.cell() {
        let (x, y) = land.world(x, y);
        Some((x + CAM_ORIGIN_X - cam.0, y + CAM_ORIGIN_Y - cam.1))
    } else {
        crate::input::pose_by_id(poses, step.target()?).map(|p| (p.x, p.y))
    }
}
/// Animate a two-pixel dashed core inside a four-pixel stroke. Restrict
/// work to the visible part of the dominant axis even on large maps.
fn segment(
    c: &mut Canvas,
    start: (i32, i32),
    end: (i32, i32),
    tint: Color,
    edge: Color,
    tick: u32,
) {
    let vertical = start.1.abs_diff(end.1) > start.0.abs_diff(end.0);
    let ((a, b), (u, v), limit) = if vertical {
        ((start.1, start.0), (end.1, end.0), (c.h as i32 - 32))
    } else {
        (start, end, c.field_width())
    };
    let len = (u - a).abs();
    if len == 0 {
        return;
    }
    let dir = (u - a).signum();
    let (first, last) = if dir > 0 {
        (-a, limit - 1 - a)
    } else {
        (a - limit + 1, a)
    };
    for n in first.max(0)..=last.min(len) {
        let major = a + n * dir;
        let minor = b + (i64::from(v - b) * i64::from(n) / i64::from(len)) as i32;
        let dash = (n as u32).wrapping_sub(tick) % 8 < 4;
        for off in -1..=2 {
            let color = if dash && (0..=1).contains(&off) {
                tint
            } else {
                edge
            };
            let (x, y) = if vertical {
                (minor + off, major)
            } else {
                (major, minor + off)
            };
            put(c, x, y, color);
        }
    }
}
impl Game {
    pub(super) fn waypoint_at(&self, at: (i32, i32)) -> Option<usize> {
        if !self.plan.active
            || self.input.mode != Mode::Normal
            || !self.viewport.field.in_raster(at)
        {
            return None;
        }
        self.plan
            .hit(at, self.land.as_ref()?, self.views.displayed.as_ref()?)
    }
    pub(super) fn expand_waypoint_group(&mut self) {
        if !self.plan.active || self.input.selected.is_empty() {
            return;
        }
        let mut selected: std::collections::HashSet<u32> =
            self.input.selected.iter().copied().collect();
        let tails: std::collections::HashSet<usize> = self
            .plan
            .branches
            .iter()
            .filter(|b| b.members.iter().any(|id| selected.contains(id)))
            .filter_map(Branch::tail)
            .collect();
        if tails.is_empty() {
            return;
        }
        for b in &self.plan.branches {
            if b.tail().is_some_and(|n| tails.contains(&n)) {
                self.input
                    .selected
                    .extend(b.members.iter().copied().filter(|&id| selected.insert(id)));
            }
        }
        if let Some(super::BattleResponse::State { units, cargo, .. }) = self.state.as_ref() {
            self.input.sync_live_selection(units, cargo.as_deref());
        }
    }

    pub(super) fn join_or_select_node(&mut self, pressed: usize, released: Option<usize>) {
        let now = self.hud.ui_now();
        if self.input.selected.is_empty() {
            self.plan.release_node(pressed, released, now);
        } else if released == Some(pressed)
            && let Some(session) = self.session.as_ref()
            && self.plan.close(&self.input.selected, pressed, now, |id| {
                session.can_patrol(id)
            })
        {
            self.input.cancel();
        }
    }

    pub(super) fn merge_waypoint(&mut self) {
        if !self.plan.active || self.input.selected.is_empty() || self.press_origin.is_some() {
            return;
        }
        let now = self.hud.ui_now();
        let Some(at) = self.waypoint_at(self.input.hover) else {
            self.plan.error(now, INVALID);
            self.plan_feedback();
            return;
        };
        if let Some(session) = self.session.as_ref()
            && self
                .plan
                .join(&self.input.selected, at, now, |id| session.can_patrol(id))
        {
            self.input.cancel();
            self.audio.general("addplanningmodecommandsound");
        }
        self.plan_feedback();
    }
    // Consume each rejection at the input boundary, even when several
    // inputs share a tick or the same notice is still on screen.
    pub(super) fn plan_feedback(&mut self) {
        if let Some(cue) = self.plan.scold.take() {
            if cue == Scold::OrderAndNotice {
                self.audio.general("scoldsound");
            }
            self.audio.general("scoldsound");
        }
    }
    pub(super) fn delete_waypoint(&mut self) {
        if self.plan.active
            && self.input.selected.is_empty()
            && !matches!(self.press_origin, Some(Capture::Waypoint(_)))
        {
            self.plan.pop();
        }
    }
    pub(super) fn execute_plan(&mut self) {
        if !self.plan.active {
            return;
        }
        self.audio.general("endplanningmodesound");
        let steps = self.plan.take_program();
        self.plan.clear_route();
        let tick = self.tick();
        self.saves.record_plan(tick, &steps);
        let committed = self
            .session
            .as_mut()
            .is_some_and(|session| session.commit_plan(steps.into_iter()));
        if committed {
            self.plan.notice = Some((
                self.hud.ui_now(),
                "msg:planningmodeintro3",
                "离开路径点模式后，部队将依次执行计划。",
            ));
            self.target_lines.restart(self.tick());
            self.pending_order_tick = Some(self.tick());
        }
    }
}

#[cfg(test)]
mod tests;
