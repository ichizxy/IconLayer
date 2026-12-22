//! A counterbalanced owner-only comparison. Never navigate a Shell view by
//! keystrokes. The view supplies a fresh context even for an outer-owner run.
use super::*;

pub(super) fn anchor(outer: HWND) -> AppResult<POINT> {
    let mut client = RECT::default();
    unsafe { GetClientRect(outer, &mut client) }.map_err(shell::error)?;
    let mut point = POINT { x: 24, y: 24 };
    verify!(client.right > point.x && client.bottom > point.y);
    unsafe { ClientToScreen(outer, &mut point) }
        .ok()
        .map_err(shell::error)?;
    Ok(point)
}

// Each triplet returns to the first arm. Reverse the starting arm for
// the two empty states and for the two single-file states.
fn order(phase: &str) -> [bool; 3] {
    let child_first = matches!(phase, "alpha" | "clear");
    [child_first, !child_first, child_first]
}

fn triplet(
    p: &Probe<'_>,
    pair: &Pair,
    host: &Host,
    phase: &str,
    ids: &[usize],
    at: POINT,
) -> AppResult<usize> {
    let outer = p.window.hwnd;
    let view = host.hwnd();
    let source = if ids.is_empty() {
        "IShellView.SVGIO_BACKGROUND"
    } else {
        "IShellView.SVGIO_SELECTION"
    };
    let items: Vec<_> = ids.iter().map(|&i| pair.files[i].clone()).collect();
    let validate = || {
        check_view(p, pair, host, ids)?;
        verify!(anchor(outer)? == at);
        Ok(())
    };
    // Probe discoverability once per arm, outside the three popup trials.
    // Each popup then takes exactly the same path except for its owner HWND.
    validate()?;
    let top = host.owner_probe(false, ids)?;
    verify!(top == outer);
    validate()?;
    let child_hwnd = host.owner_probe(true, ids)?;
    verify!(child_hwnd == view);
    let mut samples = Vec::new();
    for (index, child) in order(phase).into_iter().enumerate() {
        let arm = if child { "view" } else { "outer" };
        let owner = if child { child_hwnd } else { top };
        let case = format!("{phase}-{}-{arm}", index + 1);
        println!(
            r#"{{"case":"{case}","source":"{source}","requested":"native","arm":"{arm}","requested_owner":{},"outer":{},"view":{},"at":[{},{}],"model":{ids:?}}}"#,
            owner.0 as usize, outer.0 as usize, view.0 as usize, at.x, at.y
        );
        let req = Request {
            owner,
            items: &items,
            dir: &pair.dir,
            layer: false,
            at,
            keys: Mods::default(),
            mode: Mode::Native,
        };
        validate()?;
        let context = host.context(ids)?;
        let mut query = None;
        probe::owner_popup(
            &req,
            context,
            outer,
            view,
            &case,
            &validate,
            |menu, span, ctx| {
                query = Some(Query::read(&case, menu, span, ctx)?);
                rows::children(&case, menu)
            },
        )?;
        validate()?;
        let query = query.ok_or("缺少视图菜单输入结构")?;
        println!(
            r#"{{"case":"{case}","provider":"system_classic","result":"cancelled","commands":0,"model_after":{ids:?},"focus":"outer","capture":false}}"#
        );
        samples.push((case, query));
    }
    // Preserve differences, including drift in the return arm. An input
    // comparison does not assert the actual owner (recorded by the popup).
    for (left, right) in [(0, 1), (1, 2), (0, 2)] {
        let (a, first) = &samples[left];
        let (b, second) = &samples[right];
        first.compare(second, a, b);
    }
    Ok(samples.len())
}

/// Two preplanned observations, not a fallback. Only a completed cancellation
/// and a revalidated fixture permit the next fresh context.
pub(in crate::check) fn extension_pair() -> AppResult<()> {
    verify!(crate::session::isolated());
    let pair = Pair::new(Study::Owner)?;
    let p = pair.preview()?;
    let owner = p.window.hwnd;
    let host = Host::for_owner(owner, &pair.root, &pair.paths)?;
    unsafe {
        let _ = SetFocus(Some(owner));
    }
    check_model(&p, &pair, &[])?;
    host.sync(&[])?;
    let at = anchor(owner)?;
    let validate = || {
        check_view(&p, &pair, &host, &[])?;
        verify!(anchor(owner)? == at);
        Ok(())
    };
    let mut replaced = 0;
    for (case, add) in [("direct", false), ("management", true)] {
        validate()?;
        let req = Request {
            owner,
            items: &[],
            dir: &pair.dir,
            layer: false,
            at,
            keys: Mods::default(),
            mode: Mode::Native,
        };
        println!(
            r#"{{"case":"{case}","source":"IShellView.SVGIO_BACKGROUND","requested":"native","owner":{},"view":{},"at":[{},{}],"model":[]}}"#,
            owner.0 as usize,
            host.hwnd().0 as usize,
            at.x,
            at.y
        );
        let context = host.context(&[])?;
        let same = probe::extension_popup(&req, context, host.hwnd(), case, &validate, add)?;
        validate()?;
        replaced += usize::from(!same);
        println!(
            r#"{{"case":"{case}","result":"cancelled","model_after":[],"focus":"outer","capture":false,"same_handle":{same}}}"#
        );
    }
    let view = host.hwnd();
    host.close()?;
    verify!(!unsafe { IsWindow(Some(view)) }.as_bool());
    check_model(&p, &pair, &[])?;
    drop(p);
    verify!(!unsafe { IsWindow(Some(owner)) }.as_bool());
    pair.verify()?;
    println!(
        r#"{{"scope":"management_pair","popups":2,"replaced":{replaced},"commands":0,"view_and_owner":"destroyed"}}"#
    );
    if replaced != 0 {
        return Err(format!(
            "管理组对照有 {replaced} 个异柄弹窗，不允许映射命令"
        ));
    }
    Ok(())
}

pub(super) fn survey() -> AppResult<()> {
    verify!(crate::session::isolated());
    let pair = Pair::new(Study::Owner)?;
    let p = pair.preview()?;
    check_model(&p, &pair, &[])?;
    let host = Host::for_owner(p.window.hwnd, &pair.root, &pair.paths)?;
    let at = anchor(p.window.hwnd)?;
    let mut popups = 0;
    drive(&pair, p, host, |p, host, phase, ids| {
        popups += triplet(p, &pair, host, phase, ids, at)?;
        Ok(())
    })?;
    verify!(popups == 15);
    println!(
        r#"{{"scope":"active_view_owner","popups":{popups},"commands":0,"fixture":"same_members_ids_and_bytes","view_and_owner":"destroyed","pixel_capture":false,"submenu_navigation":false}}"#
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::order;

    #[test]
    fn each_selection_returns_to_its_starting_owner() {
        for phase in ["background", "alpha", "both", "beta", "clear"] {
            let [first, second, back] = order(phase);
            assert_ne!(first, second);
            assert_eq!(first, back);
        }
        assert_ne!(order("background"), order("clear"));
        assert_ne!(order("alpha"), order("beta"));
    }
}
