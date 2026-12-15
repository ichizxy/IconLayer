use super::*;

fn cells(run: &str) -> Result<i32, ()> {
    Ok(run.graphemes(true).count() as i32)
}

#[test]
fn wrapping_measures_whole_runs_and_moves_a_cluster_with_the_dot() {
    let mut measured = vec![];
    let lines = wrap(
        |run| {
            measured.push(run.to_owned());
            cells(run)
        },
        "中e\u{301}.👨‍👩‍👧",
        2,
    )
    .unwrap();
    assert_eq!(measured, ["中e\u{301}", "中e\u{301}.", "e\u{301}.👨‍👩‍👧"]);
    assert_eq!(lines, ["中", "e\u{301}.", "👨‍👩‍👧"]);
    assert_eq!(wrap(cells, "字.", 0).unwrap(), ["字", "."]);
    assert_eq!(wrap(cells, "", 0).unwrap(), [""]);
}

#[test]
fn system_breaks_resume_at_consumed_utf16_offsets_even_on_zero_progress() {
    let mut offsets = vec![];
    let runs = wrap_utf16(
        |offset| {
            offsets.push(offset);
            match offset {
                0 => 2, // inside a surrogate pair
                1 => 5, // before the combining mark
                5 => 0,
                7 => 3, // inside the family
                15 => usize::MAX,
                _ => panic!("unexpected offset {offset}"),
            }
        },
        "中👍🏽e\u{301}👨‍👩‍👧.zip",
    );
    assert_eq!(offsets, [0, 1, 5, 7, 15]);
    assert_eq!(runs, ["中", "👍🏽", "e\u{301}", "👨‍👩‍👧", ".zip"]);
    assert_eq!(wrap_utf16(|_| 3, "🚀 文档"), ["🚀 ", "文档"]);
}

#[test]
fn clipping_skips_unnecessary_probes_and_keeps_the_marker_at_any_width() {
    let unavailable = |_: &str| Err("unexpected measurement");
    assert_eq!(fit(unavailable, "全文", 0, false).unwrap(), "全文");
    assert_eq!(fit(unavailable, "", 0, true).unwrap(), "...");
    assert_eq!(fit(cells, "中👨‍👩‍👧", 4, true).unwrap(), "中...");
    assert_eq!(fit(cells, "中", 0, true).unwrap(), "...");
}

#[test]
fn balanced_caption_prefers_the_extension_and_measures_only_search_candidates() {
    let name = "中e\u{301}👨‍👩‍👧草稿版本.txt";
    let mut measured = vec![];
    let caption = middle_fit(
        |run| {
            measured.push(run.to_owned());
            cells(run)
        },
        name,
        8,
    )
    .unwrap();
    assert_eq!(caption, "中e\u{301}👨‍👩‍👧….txt");
    assert_eq!(
        measured,
        [
            name,
            "中e\u{301}…txt",
            "中e\u{301}👨‍👩‍👧草….txt",
            "中e\u{301}👨‍👩‍👧…txt",
            caption.as_str()
        ]
    );
    assert_eq!(middle_fit(cells, "中", 0).unwrap(), "…");
    assert_eq!(middle_fit(cells, name, 11).unwrap(), name);
}

#[test]
fn failed_measurements_do_not_become_shortened_labels() {
    let failure = |_: &str| Err("unavailable");
    assert_eq!(wrap(failure, "中文", 2), Err("unavailable"));
    assert_eq!(fit(failure, "中", 2, true), Err("unavailable"));
    assert_eq!(middle_fit(failure, "中文", 2), Err("unavailable"));
    assert_eq!(
        middle_fit(
            |run| if run == "中文" {
                Ok(2)
            } else {
                Err("candidate")
            },
            "中文",
            1
        ),
        Err("candidate")
    );
}
