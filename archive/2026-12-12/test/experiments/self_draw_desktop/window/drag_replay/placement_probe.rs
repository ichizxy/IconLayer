//! Run in Release: cargo test --locked --offline --release --example self_draw_desktop
//! desktop_placement_probe -- --ignored --nocapture
use super::*;
use std::{hint::black_box, time::Instant};

#[test]
#[ignore = "Release timing probe; no windows, injected input, or workspace writes"]
fn desktop_placement_probe() -> Result<()> {
    const BATCH: u32 = 512;
    const ROUNDS: usize = 7;
    let work = RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1394,
    };
    for count in [12, 84, 168] {
        // Column-major anchors without Shell order. The occupied destination
        // uses the standard displacement chain, not the recorded dense queue.
        let seeds: Vec<_> = (0..count)
            .map(|i| (p(20 + i / 9 * STEP.x, 2 + i % 9 * STEP.y), false))
            .collect();
        let mut model = Model::with_organizer(
            &ReplayHost::new(&seeds),
            Area {
                work,
                monitor: work,
            },
            144,
            Some(None),
        )?;
        let source_id = count as usize - 1;
        let source = model
            .visuals
            .iter()
            .find(|visual| visual.item.id == source_id)
            .unwrap()
            .item
            .image;
        let grab = p(source.left + 20, source.top + 24);
        start(&mut model, grab);
        for (case, target) in [
            ("empty", p(20 + 20 * STEP.x, 2)),
            ("short-chain", seeds[(count - 3) as usize].0),
            ("long-chain", seeds[0].0),
        ] {
            let at = p(target.x + 20, target.y + 5 + 24);
            model.pointer = Some(at);
            model.send(Event::Move(at, Modifiers::default()));
            let preview = model.organizer_placement_preview().unwrap();
            let drag = preview.pointer_drag.unwrap();
            let guide = drag.guide.unwrap();
            assert_eq!(drag.delta, p(at.x - grab.x, at.y - grab.y));
            assert_eq!(preview.dragged_ids, [source_id]);
            assert_eq!((guide.left, guide.top), (target.x - 20, target.y));
            assert_eq!(
                preview.displaced.len(),
                match case {
                    "empty" => 0,
                    "short-chain" => 2,
                    _ => count as usize - 1,
                }
            );
            let time_round = || {
                let start = Instant::now();
                for _ in 0..BATCH {
                    black_box(black_box(&model).organizer_placement_preview());
                }
                start.elapsed().as_nanos() as f64 / f64::from(BATCH)
            };
            time_round();
            let ns_per_call: [f64; ROUNDS] = std::array::from_fn(|_| time_round());
            println!(
                "placement-probe {}",
                json!({
                    "items": count,
                    "case": case,
                    "displaced": preview.displaced.iter().map(|shift| {
                        [shift.render as i32, shift.rect.left, shift.rect.top]
                    }).collect::<Vec<_>>(),
                    "guide": [guide.left, guide.top, guide.right, guide.bottom],
                    "ghost_delta": [drag.delta.x, drag.delta.y],
                    "calls_per_round": BATCH,
                    "ns_per_call": ns_per_call,
                })
            );
        }
    }
    Ok(())
}
