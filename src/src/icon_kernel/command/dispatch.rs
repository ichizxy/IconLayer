//! Execute one bound request. Providers may pump messages: check again after
//! an offer, between launches and between creation, relisting and editing.
//! A receipt (even an error) is consumed exactly once, never as a fallback.
use super::{
    Action, Command, CreateKind, FileOperation, LayoutAction, Outcome, Request, ShelfAction, Sort,
};
use core::ops::ControlFlow;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Access {
    /// A review window can reflow or refresh its own view.
    LocalView,
    Interactive,
}

/// A view receives only the part of the original binding it needs. A new
/// item needs a fresh anchor, not the frame of the previous selection.
#[derive(Debug, PartialEq, Eq)]
pub enum View<'a, T, C> {
    Arrange(LayoutAction),
    Refresh,
    Settings,
    CustomizeIcon(&'a T),
    Properties { dir: &'a T, items: &'a [T] },
    Shelf(ShelfAction, C, &'a [T]),
    Rename(&'a T),
    EditCreated(&'a T),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
    MissingShelf,
    SingleItemRequired,
    Unavailable(Command),
    Provider(E),
}

impl<E> From<E> for Failure<E> {
    fn from(error: E) -> Self {
        Self::Provider(error)
    }
}

/// Synchronous command ports. Never hold the live selection across a call.
/// If a provider can reenter during an effect it must recheck the supplied
/// revision and the bound identities immediately before committing.
pub trait Services<T> {
    type Error;
    /// Opaque popup-specific context, including its original anchor.
    type Shelf;

    fn check(&mut self, revision: u64, access: Access) -> Result<(), Self::Error>;
    fn closed(&self) -> bool;
    fn validate(&mut self, item: &T) -> Result<(), Self::Error>;
    /// Break means the user dismissed the chooser, not a failed launch.
    fn activate(&mut self, item: &T, revision: u64) -> Result<ControlFlow<()>, Self::Error>;

    fn can_arrange(&mut self, action: LayoutAction) -> bool;
    fn present(&mut self, view: View<'_, T, Self::Shelf>, rev: u64) -> Result<(), Self::Error>;
    /// Return the committed identity after retiring incompatible histories.
    fn create(&mut self, kind: CreateKind, dir: &T) -> Result<T, Self::Error>;

    fn cancel_cut(&mut self) -> Result<(), Self::Error>;
    fn refresh_cut(&mut self);
    fn available(&mut self, command: Command, items: &[T], dir: &T) -> bool;
    fn execute_file(
        &mut self,
        command: Command,
        items: &[T],
        dir: &T,
        revision: u64,
    ) -> Result<Outcome, Self::Error>;
    fn finish_file(
        &mut self,
        command: Command,
        receipt: Result<Outcome, Self::Error>,
    ) -> Result<(), Self::Error>;
}

impl<T> Request<'_, T> {
    pub fn dispatch<S: Services<T>>(
        self,
        services: &mut S,
        shelf: Option<S::Shelf>,
    ) -> Result<(), Failure<S::Error>> {
        let Self {
            action,
            items,
            dir,
            revision,
        } = self;
        let access = match action {
            Action::ByName | Action::ByType | Action::Layout(_) | Action::Refresh => {
                Access::LocalView
            }
            _ => Access::Interactive,
        };
        services.check(revision, access)?;
        let view = match action {
            Action::ByName => View::Arrange(LayoutAction::Sort(Sort::Name)),
            Action::ByType => View::Arrange(LayoutAction::Sort(Sort::Type)),
            Action::Layout(layout) => View::Arrange(layout),
            Action::Refresh => View::Refresh,
            Action::Settings => View::Settings,
            Action::CustomizeIcon => {
                let [item] = items else {
                    return Err(Failure::SingleItemRequired);
                };
                View::CustomizeIcon(item)
            }
            Action::Properties => View::Properties { dir, items },
            Action::Shelf(command) => {
                View::Shelf(command, shelf.ok_or(Failure::MissingShelf)?, items)
            }
            Action::Open => {
                // Preflight the whole selection before launching its first item.
                for item in items {
                    services.validate(item)?;
                }
                for item in items {
                    if services.closed() {
                        break;
                    }
                    services.check(revision, access)?;
                    if services.activate(item, revision)?.is_break() {
                        break;
                    }
                }
                return Ok(());
            }
            Action::CancelCut => {
                let result = services.cancel_cut();
                services.refresh_cut();
                return result.map_err(Failure::Provider);
            }
            Action::New(kind) => {
                let created = services.create(kind, dir)?;
                services.check(revision, access)?;
                services.present(View::Refresh, revision)?;
                services.check(revision, access)?;
                services.validate(&created)?;
                return services
                    .present(View::EditCreated(&created), revision)
                    .map_err(Failure::Provider);
            }
            Action::File(command) => return self.dispatch_file(command, services),
        };
        services.present(view, revision).map_err(Failure::Provider)
    }

    fn dispatch_file<S: Services<T>>(
        self,
        command: Command,
        services: &mut S,
    ) -> Result<(), Failure<S::Error>> {
        let Self {
            items,
            dir,
            revision,
            ..
        } = self;
        if let Some(layout) = command.preferred_layout(|layout| services.can_arrange(layout)) {
            services.check(revision, Access::Interactive)?;
            return services
                .present(View::Arrange(layout), revision)
                .map_err(Failure::Provider);
        }
        let Some(operation) = command
            .operation(items, dir)
            .filter(|_| services.available(command, items, dir))
        else {
            services.refresh_cut();
            return Err(Failure::Unavailable(command));
        };
        services.check(revision, Access::Interactive)?;
        if let FileOperation::Rename(item) = operation {
            // The editor owns the second decision, including cancellation.
            return services
                .present(View::Rename(item), revision)
                .map_err(Failure::Provider);
        }
        let receipt = services.execute_file(command, items, dir, revision);
        services
            .finish_file(command, receipt)
            .map_err(Failure::Provider)
    }
}
