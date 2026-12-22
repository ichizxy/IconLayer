use super::*;

pub(super) fn validate(req: &Request<'_>) -> AppResult<()> {
    req.dir.validate().map_err(|_| "directory_identity")?;
    for item in req.items {
        item.validate().map_err(|_| "item_identity")?;
    }
    Ok(())
}

// The installed Everything verb contains spaces and is not a persistent
// organization key. Move a real canonical sibling from this very query.
pub(super) fn configure(
    session: &Session,
    req: &Request<'_>,
    rows: &[Entry],
    organized: bool,
) -> AppResult<Option<u32>> {
    let mut prefs = session.current();
    prefs.menu_organization = organized;
    let mut moved = None;
    if organized {
        let scope = visibility::scope(req.items);
        let descriptions = session
            .in_menu(|| visibility::identify(scope, &visibility::Path::root(req.items), rows));
        let preferred = if req.items.is_empty() {
            "refresh"
        } else {
            "copy"
        };
        let (row, entry) = rows
            .iter()
            .zip(descriptions)
            .filter_map(|(row, entry)| {
                let entry = entry?;
                (row.enabled
                    && row.child.is_invalid()
                    && row.offset.is_some()
                    && row.raw.is_some()
                    && entry.persistent())
                .then_some((row, entry))
            })
            .min_by_key(|(row, _)| row.raw.as_deref() != Some(preferred))
            .ok_or("no_movable_sibling")?;
        let roots = std::slice::from_ref(&entry.key);
        let group = prefs
            .create_folder(scope, roots, None, "Fixture commands")
            .map_err(|_| "create_group")?;
        prefs
            .move_node(scope, roots, &entry.key, Some(&group), None)
            .map_err(|_| "move_sibling")?;
        moved = row.offset;
    }
    session.commit(prefs).map_err(|_| "commit_rules")?;
    Ok(moved)
}

pub(super) fn select(
    req: &Request<'_>,
    shell: &Native,
    policy: &files::Policy,
    pos: usize,
    row: &Entry,
    moved: Option<u32>,
) -> AppResult<original::Pick> {
    assert_eq!(
        crate::settings::organized(visibility::scope(req.items)),
        moved.is_some()
    );
    if req.mode == Mode::Native && moved.is_none() {
        if req.keys.shift {
            return original::Selection::new(shell, None)
                .and_then(|s| s.resolve(shell, row.id))
                .map_err(|_| "original_receipt".into());
        }
        return probe::grouped::drive_with_capture(req.owner, &[pos], None, false, false, || {
            shell
                .track_original(
                    req,
                    None,
                    &|| validate(req).map_err(Into::into),
                    &mut Report::default(),
                )
                .map_err(String::from)
        })
        .map_err(|_| "original_track")?
        .ok_or_else(|| "original_cancelled".into());
    }
    let mut list = Catalog::session(req, shell, policy).map_err(|_| "projection")?;
    let rows = std::mem::take(&mut list.rows);
    let bound = |r: &Row, offset: u32| {
        r.command.filter(|&id| {
            matches!(list.choices.get(id),
            Some(Choice::Native { offset: actual, .. }) if *actual == offset)
        })
    };
    if let Some(offset) = moved {
        let groups = rows.iter().filter(|r| {
            r.folder
                && r.enabled()
                && matches!(r.children.as_slice(), [child] if bound(child, offset).is_some())
        });
        if groups.count() != 1 || rows.iter().any(|r| bound(r, offset).is_some()) {
            return Err("sibling_not_grouped".into());
        }
        println!("moved_sibling_verified=true");
    }
    let offset = row.offset.ok_or("missing_offset")?;
    let mut tokens = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.enabled())
        .filter_map(|(i, r)| bound(r, offset).map(|token| (i, token)));
    let (index, expected) = tokens.next().ok_or("missing_projection")?;
    if tokens.next().is_some() {
        return Err("duplicate_projection".into());
    }
    if !req.keys.shift {
        let source = RefCell::new(&mut list);
        let load = |key| source.borrow_mut().load(key, req, shell, policy);
        let selected = if req.mode == Mode::Native {
            let close = |key| source.borrow_mut().close(key);
            probe::grouped::drive_with_capture(req.owner, &[index], None, false, false, || {
                mirror::show_session(req.owner, req.at, &rows, &load, &close)
            })
            .map_err(|_| "mirror_track")?
        } else {
            presenter::management::grouped_with_capture(req, &rows, &[index], None, &load)
                .map_err(|_| "drawn_track")?
        };
        if selected != Some(expected) {
            return Err("wrong_popup_token".into());
        }
    }
    list.finish(shell, expected)
        .map_err(|_| "projection_receipt".into())
}
