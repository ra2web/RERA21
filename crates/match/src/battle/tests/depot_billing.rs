use super::*;

#[test]
fn a_controlled_house_pays_for_its_vehicle_and_resumes_after_a_credit() {
    for (profile, depot_owner, primary, admitted) in [
        ("ra2", "Armor", "Gun", true),
        ("yuri", "Armor", "Gun", true),
        ("ra2", "Workshop", "Gun", true),
        ("yuri", "Workshop", "Gun", false),
        ("ra2", "Workshop", "none", true),
        ("yuri", "Workshop", "none", true),
    ] {
        // Distinct houses share a country and tactical side. Their map order
        // deliberately differs from the order of their population slots.
        let body = json!({
            "op":"start", "campaign":true, "profileId":profile,
            "width":14, "height":9, "blocked":[],
            "scenario":{
                "Basic":[["Player","Home"]],
                "Houses":[["0","Home"],["1","Workshop"],["2","Armor"]],
                "Home":[["Country","North"],["Allies","Armor,Workshop"],["Credits","17"]],
                "Workshop":[["Country","South"],["Allies","Home,Armor"],["Credits","7"]],
                "Armor":[["Country","South"],["Allies","Home,Workshop"],["Credits","1"],["PlayerControl","yes"]]
            },
            "rules":{
                "Countries":[["0","North"],["1","South"]],
                "North":[["Side","GDI"]],"South":[["Side","Nod"]],
                "General":[["RepairPercent","15%"],["RepairStep","8"],["URepairRate",".016"]],
                "BuildingTypes":[["0","Depot"]],"VehicleTypes":[["0","Tank"]],"InfantryTypes":[["0","Scout"]],
                "Depot":[["Strength","800"],["UnitRepair","yes"],["NumberImpassableRows","1"]],
                "Tank":[["Strength","240"],["Speed","7"],["Cost","2400"],["Primary",primary]],
                "Gun":[["Damage","25"],["Range","4"],["ROF","45"],["Warhead","AP"]],
                "AP":[["Verses","100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]],
                "Scout":[["Strength","100"],["Sight","8"],["Speed","4"]]
            },
            "types":{"1":"Depot","2":"Tank","3":"Scout"},
            "owners":{"1":depot_owner,"2":"Armor","3":"Home"},
            "foundations":{"1":[3,3]},
            "units":[
                {"id":1,"side":2,"kind":2,"x":3,"y":2,"hp":800},
                {"id":2,"side":2,"kind":1,"x":8,"y":3,"hp":171},
                {"id":3,"side":0,"kind":0,"x":2,"y":5,"hp":100}
            ]
        });
        let mut session = BattleSession::new();
        let start = handle(&mut session, &body);
        assert!(
            matches!(start, BattleResponse::State { .. }),
            "{profile}: {start:?}"
        );
        let owner = session.campaign_house_slot("Armor").unwrap();
        let workshop = session.campaign_house_slot("Workshop").unwrap();
        assert_ne!(owner, workshop);
        assert_eq!(session.campaign_unit_house(2), Some(owner));
        assert_eq!(
            session.campaign_unit_house(1),
            session.campaign_house_slot(depot_owner)
        );
        let check = |s: &mut BattleSession, hp, balance| {
            let b = s.battle.as_ref().unwrap();
            let m = s.mission.as_mut().unwrap();
            assert_eq!(unit_by_sorted_id(b.units(), 2).unwrap().hp, hp, "{profile}");
            assert_eq!(*m.house_balance_mut(owner).unwrap(), balance);
            assert_eq!(*m.house_balance_mut(workshop).unwrap(), 700);
            assert_eq!(b.credits(), 1700);
        };
        check(&mut session, 171, 100);
        let order = session.contextual_order(&[2], 1);
        if !admitted {
            assert!(order.is_none());
            let stamp = session.sync_stamp();
            assert_eq!(
                session.dispatch(Request::EnterFacility {
                    ids: vec![2],
                    target: 1,
                }),
                BattleResponse::error("invalid_facility")
            );
            assert_eq!(session.sync_stamp(), stamp);
            session.step(8, &[]);
            assert!(!session.battle.as_ref().unwrap().entry_pending_unit(2));
            check(&mut session, 171, 100);
            continue;
        }
        let order = order.unwrap();
        assert!(matches!(&order, Request::EnterFacility { ids, target: 1 } if ids == &[2]));
        assert!(matches!(
            session.dispatch(order),
            BattleResponse::State { .. }
        ));

        // A step costs (2400 / 30) * 15% = 12. Four credits cannot buy
        // the last five HP, even when an allied depot has plenty of funds.
        for _ in 0..40 {
            session.step(8, &[]);
        }
        check(&mut session, 235, 4);
        assert_eq!(
            session.battle.as_ref().unwrap().entry_destination(2),
            Some(1)
        );
        let stamp = session.sync_stamp().unwrap();
        session.mission.as_mut().unwrap().credit_house(owner, 8);
        assert_ne!(session.sync_stamp().unwrap(), stamp);
        check(&mut session, 235, 12);
        for _ in 0..12 {
            session.step(8, &[]);
        }
        check(&mut session, 240, 0);
        assert!(!session.battle.as_ref().unwrap().entry_pending_unit(2));
    }
}
