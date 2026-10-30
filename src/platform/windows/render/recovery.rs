use super::{AppResult, CanvasCache, Surface};
use windows::{Win32::Foundation::D2DERR_RECREATE_TARGET, core::Error};

pub(super) fn compose(
    cache: &mut CanvasCache,
    mut draw: impl FnMut(&mut CanvasCache) -> AppResult<(Surface, Surface)>,
) -> AppResult<(Surface, Surface)> {
    match draw(cache) {
        Ok(frame) => Ok(frame),
        Err(error) => {
            let recreate = error
                .downcast_ref::<Error>()
                .is_some_and(|error| error.code() == D2DERR_RECREATE_TARGET);
            // All target-bound brushes/bitmaps must go with the failed target.
            // The failed frame is never uploaded; redraw the complete scene on
            // a fresh target once, without changing application state.
            cache.reset();
            if !recreate {
                return Err(error);
            }
            let result = draw(cache);
            if result.is_err() {
                cache.reset();
            }
            // A persistent device failure must reach the existing host recovery
            // path instead of spinning in a retry loop on the UI thread.
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{application::box_session::BoxSession, ui::box_view::BoxView};

    #[test]
    fn recreate_target_discards_failed_frame_and_rebuilds_real_scene() {
        let mut app = BoxSession::default();
        app.items.truncate(1);
        app.select(0, false);
        app.keyboard_active = true;
        app.icons.insert(
            app.items[0].target.clone(),
            crate::application::ports::IconImage {
                size: 1,
                pixels: vec![0xffff0000],
            },
        );
        let view = BoxView { scale: 1.5 };
        let mut cache = CanvasCache::default();
        let (mut baseline, _) =
            super::super::compose_cached(&app, &view, true, &mut cache).unwrap();
        assert_eq!(cache.bitmap_metrics().uploads, 1);
        let mut attempts = 0;
        let (mut recovered, _) = compose(&mut cache, |cache| {
            attempts += 1;
            if attempts == 2 {
                assert_eq!(cache.bitmap_metrics().entries, 0);
            }
            let frame = super::super::compose_cached(&app, &view, true, cache)?;
            if attempts == 1 {
                // Fault injection at the completed-frame boundary. This tests
                // the HRESULT path, not a physical graphics-device removal.
                Err(Error::from_hresult(D2DERR_RECREATE_TARGET).into())
            } else {
                Ok(frame)
            }
        })
        .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(cache.bitmap_metrics().uploads, 1);
        assert_eq!(cache.bitmap_metrics().hits, 0);
        assert_eq!(baseline.pixels(), recovered.pixels());
        assert_eq!(app.selected, vec![0]);
        assert!(app.keyboard_active);
    }

    #[test]
    fn repeated_loss_is_bounded_and_other_errors_are_not_retried() {
        for (code, expected) in [
            (D2DERR_RECREATE_TARGET, 2),
            (windows::Win32::Foundation::E_INVALIDARG, 1),
        ] {
            let mut cache = CanvasCache::default();
            let mut attempts = 0;
            let error = compose(&mut cache, |cache| {
                attempts += 1;
                let surface = Surface::new(32, 32)?;
                cache.begin(&surface, 12.)?.finish()?;
                Err(Error::from_hresult(code).into())
            })
            .err()
            .unwrap();
            assert_eq!(error.downcast_ref::<Error>().unwrap().code(), code);
            assert_eq!(attempts, expected);
            assert_eq!(cache.bitmap_metrics().entries, 0);
        }
    }
}
