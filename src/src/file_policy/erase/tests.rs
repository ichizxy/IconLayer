use super::*;
use ResultItem::*;

#[test]
fn only_complete_and_item_local_failure_advance() {
    let out = batch(
        &[Complete, Failed, Complete],
        &|| Ok::<_, ()>(()),
        |&status, guard| {
            guard()?;
            Ok(status)
        },
    );
    assert_eq!(
        out,
        Outcome {
            failed: 1,
            ..Outcome::done(2)
        }
    );
}

#[test]
fn stop_keeps_the_untouched_suffix_separate_from_the_current_item() {
    let base = Outcome {
        unattempted: 1,
        ..Outcome::done(1)
    };
    for (second, expected) in [
        (
            Ok(Cancelled),
            Outcome {
                cancelled: true,
                interrupted: 1,
                ..base
            },
        ),
        (
            Ok(Aborted),
            Outcome {
                cancelled: true,
                uncertain: 1,
                ..base
            },
        ),
        (
            Ok(Uncertain),
            Outcome {
                uncertain: 1,
                ..base
            },
        ),
        (
            Ok(Unattempted),
            Outcome {
                unattempted: 2,
                ..base
            },
        ),
        (Ok(Skipped), Outcome { skipped: 1, ..base }),
        (
            Ok(Renamed),
            Outcome {
                completed: 2,
                renamed: 1,
                ..base
            },
        ),
        (Err("provider refused"), Outcome { failed: 1, ..base }),
    ] {
        let out = batch(&[0, 1, 2], &|| Ok(()), |&item, guard| {
            guard()?;
            match item {
                0 => Ok(Complete),
                1 => second,
                _ => panic!("provider called after {second:?}"),
            }
        });
        assert_eq!(out, expected, "{second:?}");
    }
}

#[test]
fn late_denial_is_not_an_attempt_or_a_request_for_a_fresh_grant() {
    let probes = Cell::new(0);
    let out = batch(
        &[0, 1, 2],
        &|| {
            let n = probes.get() + 1;
            probes.set(n);
            if n == 4 { Err("expired") } else { Ok(()) }
        },
        |&item, guard| {
            assert!(item < 2);
            guard()?;
            guard()?; // commit point
            Ok(Complete)
        },
    );
    assert_eq!(probes.get(), 4);
    assert_eq!(
        out,
        Outcome {
            completed: 1,
            ..Outcome::cancelled(2)
        }
    );
}
