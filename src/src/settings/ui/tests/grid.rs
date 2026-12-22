use super::*;

#[test]
fn desktop_grid_controls() -> AppResult<()> {
    private_session(|owner| unsafe {
        for (dpi, w, h, mode) in [
            (96, 800, 700, Mode::Builtin),
            (96, 380, 312, Mode::Builtin),
            (144, 1200, 1000, Mode::Custom),
        ] {
            let place = Placement::on(dpi, layout::rect(0, 0, w, h), None)?;
            let current = Preferences {
                mode,
                ..Default::default()
            };
            let d = open(owner, &current, &[], place)?;
            let c = |id| child(d.hwnd, id);
            assert!(checked(d.hwnd, GRID_SYSTEM));
            assert!(!IsWindowEnabled(c(GRID_WIDTH)).as_bool());
            if w == 800 {
                capture(d.hwnd, "grid-system")?;
            }
            for (id, pair) in [
                (GRID_COMPACT, (72, 84)),
                (GRID_STANDARD, (80, 96)),
                (GRID_LOOSE, (96, 112)),
            ] {
                click(c(id));
                assert_eq!(d.draft.borrow().grid_spacing, Some(pair));
                assert!(checked(d.hwnd, id));
            }
            assert_eq!(
                GetNextDlgTabItem(d.hwnd, Some(c(GRID_LOOSE)), false).map_err(error)?,
                c(GRID_WIDTH)
            );
            send(c(GRID_WIDTH), WM_KEYDOWN, VK_RIGHT.0 as _, 0);
            assert_eq!(d.draft.borrow().grid_spacing, Some((97, 112)));
            assert!(checked(d.hwnd, GRID_CUSTOM) && !checked(d.hwnd, GRID_LOOSE));
            send(c(GRID_HEIGHT), WM_KEYDOWN, VK_END.0 as _, 0);
            assert_eq!(d.draft.borrow().grid_spacing, Some((97, 256)));
            click(c(GRID_SYSTEM));
            assert_eq!(d.draft.borrow().grid_spacing, None);
            click(c(GRID_CUSTOM));
            assert_eq!(d.draft.borrow().grid_spacing, Some((97, 256)));
            capture(d.hwnd, &format!("grid-{w}"))?;
            click(c(GRID_WIDTH));
            assert_ne!(d.draft.borrow().grid_spacing, Some((97, 256)));
            send(c(GRID_WIDTH), WM_KEYDOWN, VK_HOME.0 as _, 0);
            click(c(SAVE));
            let saved = d.run(owner)?.unwrap();
            assert_eq!(saved.grid_spacing, Some((48, 256)));
            let reopened = open(
                owner,
                &saved,
                &[],
                Placement::on(dpi, layout::rect(0, 0, w, h), None)?,
            )?;
            assert!(checked(reopened.hwnd, GRID_CUSTOM));
            click(child(reopened.hwnd, GRID_SYSTEM));
            click(child(reopened.hwnd, CANCEL));
            assert!(reopened.run(owner)?.is_none());
        }
        Ok(())
    })
}

#[test]
fn desktop_grid_preview_runs_outside_control_callbacks() -> AppResult<()> {
    private_session(|owner| unsafe {
        let current = Preferences::default();
        let place = Placement::monitor(None)?;
        let d = open(owner, &current, &[], place)?;
        click(child(d.hwnd, GRID_STANDARD));
        click(child(d.hwnd, GRID_COMPACT));
        let mut frames = Vec::new();
        PostMessageW(Some(child(d.hwnd, LARGE)), BM_CLICK, WPARAM(0), LPARAM(0)).map_err(error)?;
        PostMessageW(Some(child(d.hwnd, CANCEL)), BM_CLICK, WPARAM(0), LPARAM(0)).map_err(error)?;
        let answer = d.pump(owner, None, &mut |p| {
            assert!(d.draft.try_borrow_mut().is_ok());
            frames.push((p.size, p.grid_spacing));
            Ok(())
        })?;
        assert!(answer.is_none());
        assert_eq!(
            frames,
            [
                (None, Some((72, 84))),
                (Some(IconSize::Large), Some((72, 84)))
            ]
        );

        let d = open(owner, &current, &[], Placement::monitor(None)?)?;
        click(child(d.hwnd, GRID_CUSTOM));
        assert_eq!(
            d.pump(owner, None, &mut |_| Err("preview".into()))
                .unwrap_err(),
            "preview"
        );
        Ok(())
    })
}
