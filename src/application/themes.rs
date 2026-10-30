use super::{AppResult, background_job::BackgroundJob, ports::ThemeRepository};
use crate::domain::appearance::Appearance;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
pub enum ThemeRequest {
    Import(PathBuf),
    Export {
        directory: PathBuf,
        appearance: Appearance,
    },
}
pub enum ThemeCompletion {
    Imported(Appearance),
    Exported(PathBuf),
}
#[derive(Clone)]
pub struct ThemeExchange {
    repository: Arc<dyn ThemeRepository>,
    in_flight: Arc<AtomicBool>,
}
struct Permit(Arc<AtomicBool>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
impl ThemeExchange {
    pub fn new(repository: impl ThemeRepository) -> Self {
        Self {
            repository: Arc::new(repository),
            in_flight: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn start(
        &self,
        request: ThemeRequest,
        notify: impl FnOnce() + Send + 'static,
    ) -> AppResult<BackgroundJob<ThemeCompletion>> {
        if let ThemeRequest::Export { appearance, .. } = &request {
            appearance.validate()?;
        }
        self.in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "上次主题文件任务仍在处理，请稍后重试")?;
        // The task owns the permit until the actual OS call returns, even when
        // its dialog is closed. Reopening cannot accumulate blocked IO threads.
        let permit = Permit(self.in_flight.clone());
        let repository = self.repository.clone();
        BackgroundJob::start(
            "theme-files",
            move || {
                let _permit = permit;
                match request {
                    ThemeRequest::Import(path) => repository
                        .import(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|appearance| {
                            appearance.validate()?;
                            Ok(ThemeCompletion::Imported(appearance))
                        }),
                    ThemeRequest::Export {
                        directory,
                        appearance,
                    } => repository
                        .export(&directory, &appearance)
                        .map(ThemeCompletion::Exported)
                        .map_err(|e| e.to_string()),
                }
            },
            notify,
        )
    }
}
