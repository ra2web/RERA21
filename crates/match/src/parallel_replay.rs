//! Diagnostic-only tape adapter shared by the native replay and browser worker.
//! Ordinary object frames keep the production handler. Arrays belong only to
//! this harness, so release builds expose no extra authority over other seats.
use crate::{
    battle::{BattleResponse, BattleSession, NativeOpening, Request},
    lan_order,
};

/// [side, null, []] selects this peer's view. [side, order, wire] requires
/// both backends to produce and play the same independently supplied bytes.
pub fn frame(session: &mut BattleSession, input: &[u8]) -> BattleResponse {
    if !input.starts_with(b"[") {
        return session.handle_frame(input);
    }
    // [start, terrain] binds a typed map in the diagnostic harness. Terrain
    // stays out of the public start message and out of network orders.
    if input.starts_with(b"[{") {
        let Ok((Request::Start(start), terrain)) =
            serde_json::from_slice::<(Request, Vec<u8>)>(input)
        else {
            return BattleResponse::error("invalid_replay");
        };
        let cells = terrain.len();
        return session.start_native(
            *start,
            NativeOpening {
                playable: vec![true; cells],
                ground_levels: vec![0; cells],
                facings: &Default::default(),
                terrain,
                ramps: Vec::new(),
                terrain_objects: Vec::new(),
                overlays: Vec::new(),
                smudges: Vec::new(),
                bridges: Vec::new(),
            },
        );
    }
    let Ok((side, order, wire)) = serde_json::from_slice::<(u8, Option<Request>, Vec<u8>)>(input)
    else {
        return BattleResponse::error("invalid_replay");
    };
    let reply = match order {
        None if wire.is_empty() && session.set_local_human(side) => session.saved_state(),
        Some(req) if lan_order::encode(&req).as_ref() == Some(&wire) => {
            let Some(decoded) = lan_order::decode(&wire) else {
                return BattleResponse::error("invalid_lan_bytes");
            };
            session.dispatch_human(side, decoded)
        }
        _ => return BattleResponse::error("invalid_lan_replay"),
    };
    session.finish_pulses();
    reply
}
