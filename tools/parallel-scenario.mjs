import assert from 'node:assert/strict';

function sections(table) {
  return Object.fromEntries(Object.entries(table).map(([name, values]) => [
    name, Object.entries(values).map(([key, value]) => [key, String(value)]),
  ]));
}

// Script actual battle requests. Keep the simulation as the only source of randomness.
export function parallelScenario({ profile, size = 'quick', seed = 43, ticks = 32 }) {
  assert.ok(profile === 'ra2' || profile === 'yuri');
  assert.ok(['quick', 'stress', 'wide', 'timed', 'opening'].includes(size));
  assert.ok(Number.isSafeInteger(ticks) && ticks > 0);
  assert.ok(Number.isSafeInteger(seed) && seed >= 0 && seed <= 0xffffffff);
  const cpu = profile === 'ra2'
    ? { country: 'Russians', yard: 'NACNST', power: 'NAPOWR', tank: 'HTNK' }
    : { country: 'YuriCountry', yard: 'YACNST', power: 'YAPOWR', tank: 'LTNK' };
  // The stress roster stays above the 2,048-unit split even while patients
  // are off the field. The quick run exercises the same orders below it.
  const [columns, rows] = { quick: [8, 4], stress: [32, 34], wide: [48, 44], timed: [48, 44], opening: [16, 10] }[size];
  const dense = size === 'timed';
  const width = dense ? 320 : 4 * columns + 32;
  const height = dense ? 256 : 2 * rows + 24;
  const mid = width / 2;
  const yard = { Strength: 1000, Factory: 'BuildingType', ConstructionYard: 'yes', TechLevel: -1, Cost: 5000 };
  // Interleave both sides for dense, delayed guard searches with live combat.
  const tank = { Strength: dense ? 5000 : 500, Primary: 'Cannon', Armor: 'heavy', Speed: 7, Sight: 6, Cost: 700 };
  const rules = sections({
    General: { IRepairRate: '0.001', IRepairStep: 20, NormalTargetingDelay: dense ? 2 : 0 },
    Repair: { Rate: '0.01' },
    BuildingTypes: ['GACNST', cpu.yard, cpu.power, 'HOSP'],
    VehicleTypes: ['MTNK', cpu.tank],
    InfantryTypes: ['GI'],
    GI: { Strength: 100, Speed: 4 },
    GACNST: { ...yard, Owner: 'Americans' },
    [cpu.yard]: { ...yard, Owner: cpu.country },
    [cpu.power]: { Strength: 750, Cost: 20, Power: 200, Prerequisite: cpu.yard, Owner: cpu.country, TechLevel: 1 },
    HOSP: { Strength: 1000, TechLevel: -1, Hospital: 'yes' },
    MTNK: { ...tank, Owner: 'Americans' },
    [cpu.tank]: { ...tank, Owner: cpu.country },
    Cannon: { Damage: 45, Range: 6, ROF: 8, Warhead: 'AP' },
    AP: { Verses: Array(11).fill('100%').join(',') },
  });
  const units = [];
  const health = [100, 240, 800];
  const types = {};
  // Input health is relative to the wire default for each kind, before Strength scaling.
  function add(side, kind, type, x, y, hp = health[kind]) {
    const id = units.length + 1;
    types[id] = type;
    units.push({ id, side, kind, x, y, hp });
    return id;
  }
  if (size === 'opening') {
    // A full solo roster, with three soldiers sharing each of three cells per side.
    // Side IDs 2 and 3 are reserved for scenario actors.
    const skirmishSeats = [], skirmishCountries = [], infantrySpots = [];
    const spacing = 16;
    for (let i = 0; i < columns * rows; i++) {
      const side = i < 2 ? i : i + 2;
      skirmishSeats.push({ side, team: 0, cpu: side ? 2 : 0 });
      skirmishCountries.push([side, side ? cpu.country : 'Americans']);
      const x = (i % columns) * spacing + 4;
      const y = Math.floor(i / columns) * spacing + 4;
      add(side, 2, side ? cpu.yard : 'GACNST', x, y);
      for (let group = 0; group < 3; group++) {
        add(side, 1, side ? cpu.tank : 'MTNK', x + group, y + 4);
        for (const slot of [2, 3, 4]) {
          infantrySpots.push([add(side, 0, 'GI', x + group, y + 6), slot]);
        }
      }
    }
    const last = skirmishSeats.at(-1).side;
    const start = {
      op: 'start', profileId: profile, width: columns * spacing, height: rows * spacing,
      units, types, rules, skirmishSeats, skirmishCountries, playerCountry: 'Americans',
      blocked: [], simulationSeed: seed, skirmishAi: true, startingCredits: 10000,
      infantrySpots, openingRefunds: [[0, 75], [last, 150]],
      openingEscorts: units.filter(u => u.kind !== 2).map(u => u.id),
    };
    const [[scout], [peer], ...rest] = infantrySpots;
    const openings = [
      start,
      { ...start, infantrySpots: [[scout, 3], [peer, 2], ...rest] },
      { ...start, openingRefunds: [[0, 75]] },
      { ...start, openingEscorts: [] },
      { ...start, infantrySpots: [...infantrySpots].reverse() },
    ];
    const move = { op: 'move', ids: [scout], x: 4, y: 13 };
    const requests = [
      ...openings, move,
      ...Array.from({ length: ticks }, () => ({ op: 'step', ticks: 1 })),
    ];
    let initial;
    function verify(index, state, stamp) {
      assert.ifError(state.error);
      assert.equal(state.tick, Math.max(0, index - openings.length));
      if (index < openings.length) {
        assert.equal(state.units.length, units.length);
        assert.equal(state.credits, 10075);
        if (index === 0) initial = stamp;
        else if (index === openings.length - 1) assert.equal(stamp, initial, 'spot order changed the opening');
        else assert.notEqual(stamp, initial, 'lost sub-cell, AI refund or escort order');
      }
      if (state.tick === 32) assert.equal(state.units.find(u => u.id === scout).y, move.y);
    }
    return { requests, verify };
  }

  const movers = [];
  const admissions = [];
  const attacker = add(0, 1, 'MTNK', mid - 4, 7);
  const scout = add(0, 1, 'MTNK', 4, 15);
  // Each half of the roster has its own facility and a mobile force.
  for (const side of [0, 1]) {
    add(side, 2, side ? cpu.yard : 'GACNST', side ? width - 6 : 5, 5);
    const x = side ? 16 : 10;
    const hospital = add(0, 2, 'HOSP', x, 5);
    const patient = add(0, 0, 'GI', x - 1, 5, 50);
    admissions.push({ op: 'enterFacility', ids: [patient], target: hospital });
    for (let row = 0; row < rows; row++) {
      for (let col = 0; col < columns; col++) {
        const x = dense ? mid + 2 * col - columns + side : mid + (side ? 1 : -1) * (10 + 2 * col);
        const id = add(side, 1, side ? cpu.tank : 'MTNK', x, 20 + 2 * row);
        if (!side && col < 2) movers.push(id);
      }
    }
  }
  const target = add(1, 2, 'HOSP', mid + 5, 7);
  const start = {
    op: 'start', profileId: profile, width, height, units, types, rules,
    blocked: [14, 15, 16].map(y => y * width + 8),
    simulationSeed: seed, startingCredits: 10000, skirmishAi: true,
    skirmishSeats: [{ side: 0, team: 0, cpu: 0 }, { side: 1, team: 0, cpu: 2 }],
    skirmishCountries: [[0, 'Americans'], [1, cpu.country]], playerCountry: 'Americans',
  };
  const requests = [
    start,
    ...admissions,
    { op: 'move', ids: [scout], x: 14, y: 15 },
    { op: 'attack', ids: [attacker], target },
    { op: 'attackMove', ids: movers, x: mid + 5, y: 20 + rows },
  ];
  const lastOrder = requests.length - 1;
  for (let tick = 0; tick < ticks; tick++) requests.push({ op: 'step', ticks: 1 });

  function verify(index, state) {
    assert.ifError(state.error);
    assert.equal(state.tick, Math.max(0, index - lastOrder));
    if (index === 0) assert.equal(state.units.length, units.length);
    if (index === lastOrder) {
      for (const { ids: [patient] } of admissions) {
        assert.ok(!state.units.some(u => u.id === patient), 'hospital did not admit its patient');
      }
    }
    // Check observable effects independently of any particular digest or thread count.
    if (state.tick === 16) {
      const live = new Map(state.units.map(u => [u.id, u]));
      for (const { ids: [patient] } of admissions) {
        assert.equal(live.get(patient)?.hp, 100, 'patient did not recover and return');
      }
      assert.ok(live.get(scout).x > 8, 'scout did not pass the obstacle');
      assert.ok(live.get(target).hp < 1000, 'ordered attack did not damage its target');
      if (dense) return;
      function moved(unit) {
        const now = live.get(unit.id);
        return now && (now.x !== unit.x || now.y !== unit.y);
      }
      assert.ok(movers.some(id => moved(units[id - 1])), 'formation did not advance');
      assert.ok(units.some(u => u.side === 1 && u.kind === 1 && moved(u)),
        'AI did not move to defend its facility');
    }
    if (dense && state.tick === 64) {
      for (const side of [0, 1]) {
        assert.ok(state.units.some(u => u.side === side && u.kind === 1 && u.id > 2 && u.hp < tank.Strength),
          'dense guards did not exchange fire');
      }
    }
    if (state.tick === 32) {
      assert.ok(state.units.some(u => u.side === 1 && u.typeId === cpu.power),
        'AI did not construct its power plant');
    }
  }
  return { requests, verify };
}

// Reuse the 160-seat opening. Only the first twelve seats are human. The
// worker replays this tape from each human's view of the same ordered world.
export function lanScenario({ profile, ticks = 32, localRow }) {
  const { requests: [start] } = parallelScenario({ profile, size: 'opening', ticks: 1 });
  start.online = true;
  start.shroud = true;
  const humans = start.skirmishSeats.slice(0, 12);
  const local = humans[localRow].side;
  const country = start.skirmishCountries[1][1];
  Object.assign(start.rules, sections({
    Countries: ['Americans', country], Americans: { Side: 'GDI' },
    [country]: { Side: profile === 'ra2' ? 'Nod' : 'ThirdSide' },
  }));
  const requests = [start, [local, null, []]];
  // Independent little-endian wire fixtures. Both engines must reproduce
  // these bytes, decode them, then apply the result for the attributed side.
  const word = n => [n & 255, n >>> 8 & 255, n >>> 16 & 255, n >>> 24];
  // One selected unit, delta from zero. The unsigned word remains the
  // canonical representation whenever the variable integer is no smaller.
  function selection(id) {
    let value = ((id << 1) ^ (id >> 31)) >>> 0;
    const payload = [];
    while (value >= 128) {
      payload.push(128 | (value & 127));
      value >>>= 7;
    }
    payload.push(value);
    return payload.length < 4 ? [1, 128, ...payload] : [1, 0, ...word(id)];
  }
  function move({ side, id, x, y }, dx) {
    requests.push([side, { op: 'move', ids: [id], x: x + dx, y: y + 3 },
      [1, ...selection(id), ...word(x + dx), ...word(y + 3)]]);
  }
  const scouts = humans.map(seat => {
    seat.cpu = 0;
    const scout = start.units.find(u => u.side === seat.side && u.kind === 0);
    move(scout, 0);
    return scout;
  });
  // Each player can see their own target, but not the distant players' targets.
  const targets = new Map();
  for (const { side } of humans) {
    const tank = start.units.find(u => u.side === side && u.kind === 1);
    const id = start.units.length + 1;
    start.units.push({ id, kind: 2, side: start.skirmishSeats[12].side, x: tank.x + 5, y: tank.y, hp: 800 });
    start.types[id] = 'HOSP';
    targets.set(side, id);
    requests.push([side, { op: 'attack', ids: [tank.id], target: id },
      [5, ...selection(tank.id), ...word(id)]]);
  }
  // A guest reserves its own depot. Every peer must retain the guest as
  // issuer while the shared simulation advances under the host perspective.
  const driver = humans.at(-2).side;
  const yard = start.units.find(u => u.side === driver && u.kind === 2);
  const depot = start.units.length + 1;
  const damaged = depot + 1;
  start.rules.BuildingTypes.push(['4', 'Depot']);
  start.rules.VehicleTypes.push(['2', 'Rover']);
  Object.assign(start.rules, sections({
    Depot: { Strength: 800, UnitRepair: 'yes', NumberImpassableRows: 1 },
    Rover: { Strength: 240, Speed: 7, Cost: 600 },
  }));
  start.rules.General.push(['RepairPercent', '15%'], ['RepairStep', '8']);
  start.foundations = { [depot]: [3, 3] };
  start.units.push(
    { id: depot, kind: 2, side: driver, x: yard.x + 3, y: yard.y, hp: 800 },
    { id: damaged, kind: 1, side: driver, x: yard.x + 6, y: yard.y + 1, hp: 232 });
  start.types[depot] = 'Depot';
  start.types[damaged] = 'Rover';
  requests.push([driver, { op: 'enterFacility', ids: [damaged], target: depot },
    [36, ...selection(damaged), ...word(depot)]]);
  const builder = humans.at(-1).side;
  const typeId = profile === 'ra2' ? 'NAPOWR' : 'YAPOWR';
  requests.push([builder, { op: 'build', typeId }, [18, 6, 0, ...Buffer.from(typeId)]]);
  const lastOrder = requests.length - 1;
  const tickAt = requests.map(() => 0);
  for (let tick = 1; tick <= ticks; tick++) {
    // Give every player another turn in reverse seat order during live combat.
    if (tick === 17) {
      for (const scout of [...scouts].reverse()) {
        move(scout, 4);
        tickAt.push(tick - 1);
      }
    }
    requests.push({ op: 'step', ticks: 1 });
    tickAt.push(tick);
  }

  function verify(index, state) {
    const label = profile + ' LAN side ' + local + ' request ' + index;
    assert.equal(state.error, undefined, label);
    assert.equal(state.tick, tickAt[index], label);
    if (!index) return;
    const live = new Map(state.units.map(u => [u.id, u]));
    const own = scouts[localRow];
    const other = scouts[(localRow + 6) % scouts.length];
    if (index <= lastOrder) {
      assert.equal(live.get(own.id)?.side, 0, label + ' wrong local house');
      assert.ok(!live.has(other.id), label + ' remote view exposed');
      const spent = local === builder && index === lastOrder ? 20 : 0;
      assert.equal(state.credits, (local === 0 ? 10075 : 10000) - spent, label + ' wrong wallet');
    }
    if (state.tick === 16) {
      assert.ok(live.get(own.id)?.y > own.y, label + ' scout did not move');
      assert.ok(live.get(targets.get(local))?.hp < 1000, label + ' target undamaged');
    }
    if (state.tick === 32) {
      assert.ok(live.get(own.id)?.x > own.x, label + ' second order did not apply');
      if (local === driver) {
        assert.equal(live.get(damaged)?.hp, 240, label + ' vehicle did not repair');
        assert.equal(state.credits, 9997, label + ' wrong depot bill');
      }
    }
  }
  return { requests, verify };
}

// A long detour with independent destinations, followed by a new command
// while the group is still walking. Compare every turn, including idle ones.
export function marchScenario(profile, op = 'attackMove') {
  const width = 256, height = 256;
  const terrain = Array(width * height).fill(11);
  const blocked = [];
  for (let y = 0; y < 124; y++) {
    const index = y * width + 96;
    terrain[index] = 9;
    blocked.push(index);
  }
  const units = Array.from({ length: 16 }, (_, i) => ({
    id: i + 1, side: 0, kind: 0, x: 48, y: 6 + i * 4, hp: 100
  }));
  const sentry = { id: units.length + 1, side: 1, kind: 0, x: 243, y: 234, hp: 100 };
  const start = {
    op: 'start', profileId: profile, width, height, blocked, units: [...units, sentry],
    types: Object.fromEntries([...units, sentry].map(u => [u.id, 'Scout'])),
    rules: sections({ InfantryTypes: ['Scout'], Scout: { Strength: 100, Locomotor: 'Infantry', Speed: 6 } }),
    simulationSeed: 43
  };
  const requests = [[start, terrain]];
  for (const u of units) requests.push({ op, ids: [u.id], x: 144, y: u.y + 6 });
  let tick = 0;
  for (let i = 0; i < 64; i++) {
    if (i === 32) requests.push({ op: 'move', ids: [1, 2], x: 12, y: 20 });
    requests.push({ op: 'step', ticks: 1 });
  }
  function verify(index, state) {
    if (!index) tick = 0;
    if (requests[index].op === 'step') tick++;
    assert.ifError(state.error);
    assert.equal(state.tick, tick);
    assert.ok(state.units.every(u => u.x !== 96 || u.y >= 124), 'crossed water');
    if (tick === 64) assert.ok(state.units.some((u, i) => u.side === 0 && u.y > units[i].y), 'no detour');
  }
  return { name: profile + '-' + op + '-march', diagnostic: true, requests, verify };
}
