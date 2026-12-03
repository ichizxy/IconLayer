//! Recorded occupied-grid cases, projected to the organizer's main monitor.
use super::*;

const CAPTURE: &str = include_str!(
    "../../../self_draw_desktop_evidence/native/desktop-drag-full-grid-observations.json"
);
const ORDERS: &str = include_str!(
    "../../../self_draw_desktop_evidence/native/desktop-drag-primary-shell-order.json"
);
pub(super) const WORK: RECT = RECT {
    left: 0,
    top: 0,
    right: 2560,
    bottom: 1394,
};

pub(super) struct Case {
    pub name: String,
    // Using the native view order in this test host assigns that order to the
    // same stable bindings that own the recorded anchors.
    pub seeds: Vec<(Point, bool)>,
    pub before: BTreeMap<usize, Point>,
    pub after: BTreeMap<usize, Point>,
    pub positions_changed: BTreeMap<usize, Point>,
    pub selected: BTreeSet<usize>,
    pub selection_clicks: Vec<(Point, bool)>,
    pub press: Point,
    pub release: Point,
}

fn xy(value: &Value) -> Point {
    p(number(&value[0]), number(&value[1]))
}

fn number(value: &Value) -> i32 {
    value.as_i64().unwrap().try_into().unwrap()
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn name(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn on_primary(at: Point) -> bool {
    (WORK.left..WORK.right).contains(&at.x) && (WORK.top..WORK.bottom).contains(&at.y)
}

fn anchors(value: &Value) -> impl Iterator<Item = (String, Point)> + '_ {
    rows(value)
        .iter()
        .map(|v| (name(&v[0]).to_owned(), p(number(&v[1]), number(&v[2]))))
}

fn order<'a>(orders: &'a Value, key: &str) -> impl Iterator<Item = Point> + 'a {
    let key = orders["same_order_as"][key].as_str().unwrap_or(key);
    rows(&orders["orders"][key]).iter().map(|v| {
        let slot = number(v);
        p(20 + slot / 9 * STEP.x, 2 + slot % 9 * STEP.y)
    })
}

impl Case {
    fn new(
        label: &str,
        pre: &BTreeMap<String, Point>,
        ordered: impl Iterator<Item = Point>,
        changes: &[Value],
        selected: impl Iterator<Item = String>,
        points: (Point, Point),
        selection_clicks: Vec<(Point, bool)>,
    ) -> Self {
        let by_anchor: BTreeMap<_, _> = pre
            .iter()
            .filter(|(_, at)| on_primary(**at))
            .map(|(key, at)| ((at.x, at.y), key.as_str()))
            .collect();
        let seeds: Vec<_> = ordered.map(|at| (at, false)).collect();
        assert_eq!(
            seeds.len(),
            by_anchor.len(),
            "{label}: complete primary roster"
        );
        let ids: BTreeMap<_, _> = seeds
            .iter()
            .enumerate()
            .map(|(i, (at, _))| (by_anchor[&(at.x, at.y)], i))
            .collect();
        let before: BTreeMap<_, _> = seeds
            .iter()
            .enumerate()
            .map(|(i, (anchor, _))| (i, p(anchor.x - 20, anchor.y)))
            .collect();
        let positions_changed: BTreeMap<_, _> = changes
            .iter()
            .map(|change| {
                let key = name(&change["id"]);
                assert_eq!(pre[key], xy(&change["from"]), "{label}: native from");
                let to = xy(&change["to"]);
                assert!(on_primary(to), "{label}: fixtures stay on primary");
                (ids[key], p(to.x - 20, to.y))
            })
            .collect();
        let mut after = before.clone();
        after.extend(positions_changed.iter().map(|(&i, &at)| (i, at)));
        Self {
            name: label.into(),
            seeds,
            before,
            after,
            positions_changed,
            selected: selected.map(|key| ids[key.as_str()]).collect(),
            selection_clicks,
            press: points.0,
            release: points.1,
        }
    }
}

pub(super) fn cases() -> Vec<Case> {
    let capture: Value = serde_json::from_str(CAPTURE).unwrap();
    let orders: Value = serde_json::from_str(ORDERS).unwrap();
    let mut current = BTreeMap::new();
    let mut states = BTreeMap::new();
    for state in rows(&capture["states"]) {
        for id in rows(&state["removed"]) {
            current.remove(name(id));
        }
        current.extend(anchors(&state["anchors_inserted_or_moved"]));
        states.insert(name(&state["state"]), current.clone());
    }
    let mut cases: Vec<_> = rows(&capture["cases"])
        .iter()
        .filter(|case| case["source_ids"].is_array()) // not an icon drag: file creation
        .map(|case| {
            let label = name(&case["id"]);
            Case::new(
                label,
                &states[name(&case["before_state"])],
                order(&orders, label),
                rows(&case["observed_changes"]),
                rows(&case["source_ids"]).iter().map(|v| name(v).to_owned()),
                (
                    xy(&case["press_screen_px"]),
                    xy(&case["cursor_after_injection_screen_px"]),
                ),
                rows(&case["selection_clicks"])
                    .iter()
                    .map(|click| {
                        (
                            xy(&click["click_client_px"]),
                            click["ctrl"].as_bool().unwrap(),
                        )
                    })
                    .collect(),
            )
        })
        .collect();
    let pair = &capture["paired_remote_vacancy"];
    // All four ABBA samples have the same inputs when projected to the main
    // monitor, including the relative native order. The remote item varies.
    let common_order: Vec<_> = order(&orders, "pair-01").collect();
    for case in rows(&pair["cases"]) {
        assert_eq!(
            order(&orders, name(&case["case"])).collect::<Vec<_>>(),
            common_order
        );
    }
    cases.push(Case::new(
        "pair-01/02/03/04",
        &anchors(&pair["reference_anchors_client_px"]).collect(),
        common_order.into_iter(),
        rows(&pair["common_after_release_changes"]),
        std::iter::once(name(&pair["design"]["source_fixture_id"]).to_owned()),
        (
            xy(&pair["common_pointer"]["press_screen_px"]),
            xy(&pair["common_pointer"]["cursor_after_injection_screen_px"]),
        ),
        Vec::new(),
    ));
    let holdout = &capture["two_column_occupied_holdout"];
    let reference = &holdout["reference_anchors_in_native_order_client_px"];
    cases.push(Case::new(
        "two-column occupied holdout",
        &anchors(reference).collect(),
        anchors(reference)
            .map(|(_, at)| at)
            .filter(|&at| on_primary(at)),
        rows(&holdout["observed_changes"]),
        std::iter::once(name(&holdout["source"]["id"]).to_owned()),
        (
            xy(&holdout["pointer"]["press_screen_px"]),
            xy(&holdout["pointer"]["observed_cursor_after_injection_screen_px"]),
        ),
        Vec::new(),
    ));
    cases
}

pub(super) fn cells(model: &Model) -> BTreeMap<usize, Point> {
    model
        .visuals
        .iter()
        .map(|v| (v.item.id, v.item.cell))
        .collect()
}

pub(super) fn check_preview(case: &Case, model: &Model) {
    let preview = model
        .organizer_placement_preview()
        .expect("placement preview");
    let drawn: BTreeMap<_, _> = preview
        .changed_cells()
        .map(|(id, r)| (id, p(r.left, r.top)))
        .collect();
    let expected: BTreeMap<_, _> = case
        .positions_changed
        .keys()
        .chain(&case.selected)
        .map(|&id| (id, case.after[&id]))
        .collect();
    assert_eq!(
        drawn.len(),
        expected.len(),
        "{}: preview change count",
        case.name
    );
    for (id, at) in expected {
        assert_eq!(drawn[&id], at, "{}: preview item {id}", case.name);
    }
    assert!(!preview.stacked, "{}", case.name);
}

#[test]
fn recorded_dense_explorer_mouse_queues() -> Result<()> {
    use organizer::Command;
    for case in cases() {
        let mut model = Model::with_organizer(
            &ReplayHost::recorded_shell_order(&case.seeds),
            Area {
                work: WORK,
                monitor: WORK,
            },
            144,
            Some(None),
        )?;
        model.send(Event::Focus(true));
        assert_eq!(cells(&model), case.before, "{}: initial cells", case.name);
        for (i, &(at, ctrl)) in case.selection_clicks.iter().enumerate() {
            let time = 20 + i as u32 * 20;
            let mods = Modifiers {
                ctrl,
                ..Modifiers::default()
            };
            model.send(Event::LeftDown(at, mods, time));
            model.send(Event::LeftUp(at, mods, time + 5));
        }
        let mods = Modifiers::default();
        start(&mut model, case.press);
        assert_eq!(
            model.input.selected(),
            &case.selected,
            "{}: grabbed selection",
            case.name
        );
        model.pointer = Some(case.release);
        model.send(Event::Move(case.release, mods));
        check_preview(&case, &model);
        assert_eq!(
            cells(&model),
            case.before,
            "{}: preview is read-only",
            case.name
        );
        let Some(Some(organization::Intent::Commit(command))) =
            model.organize_input(Event::LeftUp(case.release, mods, 150))
        else {
            panic!("{}: no layout commit", case.name);
        };
        model.commit_organizer(command)?;
        assert_eq!(cells(&model), case.after, "{}: final cells", case.name);
        model.commit_organizer(Command::Undo)?;
        assert_eq!(cells(&model), case.before, "{}: undo", case.name);
    }
    Ok(())
}

#[test]
fn dense_queue_keeps_uncalibrated_targets_vacancies_and_explicit_insertion_on_existing_path()
-> Result<()> {
    use organizer::{Command, Position};
    let case = cases().pop().unwrap();
    let source = *case.selected.first().unwrap();
    let from = case.before[&source];
    let target = p(
        from.x + case.release.x - case.press.x,
        from.y + case.release.y - case.press.y,
    );
    let next = p(target.x, target.y + STEP.y);
    let hit = *case
        .before
        .iter()
        .find(|(_, cell)| **cell == target)
        .unwrap()
        .0;
    let vacancy = *case
        .before
        .iter()
        .find(|(_, cell)| **cell == next)
        .unwrap()
        .0;
    for condition in [
        "Agent exact target",
        "unknown target rank",
        "slot corner",
        "next row vacant",
    ] {
        let mut seeds = case.seeds.clone();
        let mut watched = (source, hit);
        if condition == "next row vacant" {
            seeds.remove(vacancy);
            watched = (
                source - usize::from(vacancy < source),
                hit - usize::from(vacancy < hit),
            );
        }
        let mut model = Model::with_organizer(
            &ReplayHost::recorded_shell_order(&seeds),
            Area {
                work: WORK,
                monitor: WORK,
            },
            144,
            Some(None),
        )?;
        model.send(Event::Focus(true));
        let before = cells(&model);
        if condition == "Agent exact target" {
            model.commit_organizer(Command::MoveDesktopItems {
                items: vec![model.entries[source].identity.clone()],
                position: Position {
                    x: target.x * 96 / 144,
                    y: target.y * 96 / 144,
                },
            })?;
        } else {
            if condition == "unknown target rank" {
                model.entries[hit].native_order = None;
                model.layout()?;
            }
            let release = if condition == "slot corner" {
                let corner = p(case.release.x - 50, case.release.y);
                assert_eq!(model.input.painted_hit(&model.hit_layout(), corner), None);
                corner
            } else {
                case.release
            };
            let mods = Modifiers::default();
            start(&mut model, case.press);
            model.pointer = Some(release);
            model.send(Event::Move(release, mods));
            let Some(Some(organization::Intent::Commit(command))) =
                model.organize_input(Event::LeftUp(release, mods, 150))
            else {
                panic!("{condition}: no layout commit");
            };
            model.commit_organizer(command)?;
        }
        let after = cells(&model);
        assert_eq!(after[&watched.0], target, "{condition}: source");
        assert_eq!(after[&watched.1], next, "{condition}: occupant");
        if condition == "next row vacant" {
            assert_eq!(
                before.iter().filter(|(id, at)| after[*id] != **at).count(),
                2
            );
        }
    }
    Ok(())
}
