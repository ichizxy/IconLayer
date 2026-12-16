use super::*;
use Step::*;

const REVISION: u64 = 42;
const POPUP: u8 = 91;
const CREATED: u8 = 99;
const PARTIAL: Outcome = Outcome {
    completed: 1,
    uncertain: 1,
    unattempted: 1,
    cancelled: true,
    copied_only: 0,
    interrupted: 0,
    renamed: 0,
    skipped: 0,
    failed: 0,
};

// A borrowed transcript also checks ordering, the exact batch and no replay.
#[derive(Debug, PartialEq, Eq)]
enum Step<'a> {
    Guard(Access),
    Validate(u8),
    Launch(u8),
    LayoutOffer(LayoutAction),
    Show(View<'a, u8, u8>),
    Create(CreateKind, u8),
    CancelCut,
    RefreshCut,
    Offer(Command, &'a [u8], u8),
    Submit(Command, &'a [u8], u8),
    Finish(Command, Result<Outcome, ()>),
    // Optional response to the preceding call.
    Reject,
    Dismiss,
    Close,
}

const CHECK: Step<'static> = Guard(Access::Interactive);
const LOCAL: Step<'static> = Guard(Access::LocalView);

struct Fake<'a> {
    pending: &'a [Step<'a>],
    closed: bool,
}

impl Fake<'_> {
    fn take(&mut self, expected: Step<'_>) -> bool {
        if self.pending.first() != Some(&expected) {
            return false;
        }
        self.pending = &self.pending[1..];
        true
    }

    fn call(&mut self, step: Step<'_>) -> Result<(), ()> {
        assert_eq!(self.pending.first(), Some(&step));
        self.pending = &self.pending[1..];
        if self.take(Reject) { Err(()) } else { Ok(()) }
    }
}

impl Services<u8> for Fake<'_> {
    type Error = ();
    type Shelf = u8;

    fn check(&mut self, revision: u64, access: Access) -> Result<(), ()> {
        assert_eq!(revision, REVISION);
        self.call(Guard(access))
    }

    fn closed(&self) -> bool {
        self.closed
    }

    fn validate(&mut self, item: &u8) -> Result<(), ()> {
        self.call(Validate(*item))
    }

    fn activate(&mut self, item: &u8, revision: u64) -> Result<ControlFlow<()>, ()> {
        assert_eq!(revision, REVISION);
        self.call(Launch(*item))?;
        self.closed = self.take(Close);
        Ok(if self.take(Dismiss) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }

    fn can_arrange(&mut self, action: LayoutAction) -> bool {
        self.call(LayoutOffer(action)).is_ok()
    }

    fn present(&mut self, view: View<'_, u8, u8>, revision: u64) -> Result<(), ()> {
        assert_eq!(revision, REVISION);
        self.call(Show(view))
    }

    fn create(&mut self, kind: CreateKind, dir: &u8) -> Result<u8, ()> {
        self.call(Create(kind, *dir))?;
        Ok(CREATED)
    }

    fn cancel_cut(&mut self) -> Result<(), ()> {
        self.call(CancelCut)
    }

    fn refresh_cut(&mut self) {
        self.call(RefreshCut).unwrap();
    }

    fn available(&mut self, command: Command, items: &[u8], dir: &u8) -> bool {
        self.call(Offer(command, items, *dir)).is_ok()
    }

    fn execute_file(
        &mut self,
        command: Command,
        items: &[u8],
        dir: &u8,
        revision: u64,
    ) -> Result<Outcome, ()> {
        assert_eq!(revision, REVISION);
        self.call(Submit(command, items, *dir))?;
        Ok(PARTIAL)
    }

    fn finish_file(&mut self, command: Command, receipt: Result<Outcome, ()>) -> Result<(), ()> {
        self.call(Finish(command, receipt))?;
        receipt.map(|_| ())
    }
}

fn drive(
    request: Request<'_, u8>,
    shelf: Option<u8>,
    pending: &[Step<'_>],
) -> Result<(), Failure<()>> {
    let mut fake = Fake {
        pending,
        closed: false,
    };
    let result = request.dispatch(&mut fake, shelf);
    assert!(fake.pending.is_empty(), "missed: {:?}", fake.pending);
    result
}

fn run(action: Action, items: &[u8], pending: &[Step<'_>]) -> Result<(), Failure<()>> {
    drive(
        Request::bind(action, &1, items, REVISION),
        Some(POPUP),
        pending,
    )
}

#[test]
fn selection_is_preflighted_before_any_open_and_never_rebound() {
    let open = |steps: &[Step<'_>]| run(Action::Open, &[7, 4, 9], steps);
    assert_eq!(
        open(&[CHECK, Validate(7), Validate(4), Validate(9), Reject]),
        Err(Failure::Provider(()))
    );
    for stop in [Dismiss, Close, Reject] {
        let failed = stop == Reject;
        let result = open(&[
            CHECK,
            Validate(7),
            Validate(4),
            Validate(9),
            CHECK,
            Launch(7),
            CHECK,
            Launch(4),
            stop,
        ]);
        assert_eq!(result.is_err(), failed);
    }
    assert_eq!(
        open(&[
            CHECK,
            Validate(7),
            Validate(4),
            Validate(9),
            CHECK,
            Launch(7),
            CHECK,
            Reject
        ]),
        Err(Failure::Provider(()))
    );
}

#[test]
fn view_routes_preserve_context_and_keep_local_authority_separate() {
    let items = &[7, 4];
    for (action, layout) in [
        (Action::ByName, LayoutAction::Sort(Sort::Name)),
        (Action::ByType, LayoutAction::Sort(Sort::Type)),
        (Action::Layout(LayoutAction::Grid), LayoutAction::Grid),
    ] {
        run(action, items, &[LOCAL, Show(View::Arrange(layout))]).unwrap();
    }
    run(Action::Refresh, items, &[LOCAL, Show(View::Refresh)]).unwrap();
    run(Action::Settings, items, &[CHECK, Show(View::Settings)]).unwrap();
    run(
        Action::Properties,
        items,
        &[CHECK, Show(View::Properties { dir: &1, items })],
    )
    .unwrap();
    run(
        Action::CustomizeIcon,
        &[7],
        &[CHECK, Show(View::CustomizeIcon(&7))],
    )
    .unwrap();
    assert_eq!(
        run(Action::CustomizeIcon, items, &[CHECK]),
        Err(Failure::SingleItemRequired)
    );
    let shelf = ShelfAction::Collect;
    run(
        Action::Shelf(shelf),
        items,
        &[CHECK, Show(View::Shelf(shelf, POPUP, items))],
    )
    .unwrap();
    let unbound = Request::bind(Action::Shelf(shelf), &1, items, REVISION);
    assert_eq!(drive(unbound, None, &[CHECK]), Err(Failure::MissingShelf));
    assert_eq!(
        run(Action::Settings, items, &[CHECK, Reject]),
        Err(Failure::Provider(()))
    );
}

#[test]
fn file_offer_and_execution_use_one_snapshot_and_deliver_each_receipt_once() {
    use Command::*;
    let items = &[7, 4, 9];
    for cmd in [Copy, Cut, Recycle, Permanent] {
        run(
            Action::File(cmd),
            items,
            &[
                CHECK,
                Offer(cmd, items, 1),
                CHECK,
                Submit(cmd, items, 1),
                Finish(cmd, Ok(PARTIAL)),
            ],
        )
        .unwrap();
    }
    for cmd in [Paste, PasteLink] {
        let action = Action::File(cmd);
        let folder = &[7];
        let (_, dir) = action
            .menu_target(&1, folder, false, |item| *item == 7)
            .unwrap();
        for target in [dir, &1] {
            let failed = drive(
                Request::bind(action, target, folder, REVISION),
                None,
                &[
                    CHECK,
                    Offer(cmd, &[], *target),
                    CHECK,
                    Submit(cmd, &[], *target),
                    Reject,
                    Finish(cmd, Err(())),
                ],
            );
            assert_eq!(failed, Err(Failure::Provider(())));
        }
    }
}

#[test]
fn stale_offers_invalid_rename_and_failed_clipboard_cleanup_do_not_commit() {
    use Command::*;
    let stale = run(
        Action::File(Cut),
        &[7],
        &[CHECK, Offer(Cut, &[7], 1), CHECK, Reject],
    );
    assert_eq!(stale, Err(Failure::Provider(())));
    let rename = Action::File(Rename);
    assert_eq!(
        run(rename, &[7, 4], &[CHECK, RefreshCut]),
        Err(Failure::Unavailable(Rename))
    );
    run(
        rename,
        &[7],
        &[CHECK, Offer(Rename, &[7], 1), CHECK, Show(View::Rename(&7))],
    )
    .unwrap();
    let cancelled = run(
        Action::CancelCut,
        &[7],
        &[CHECK, CancelCut, Reject, RefreshCut],
    );
    assert_eq!(cancelled, Err(Failure::Provider(())));
}

#[test]
fn only_an_unavailable_layout_can_fall_through_to_file_history() {
    for (cmd, layout) in [
        (Command::Undo, LayoutAction::Undo),
        (Command::Redo, LayoutAction::Redo),
    ] {
        let action = Action::File(cmd);
        let failed = run(
            action,
            &[7],
            &[
                CHECK,
                LayoutOffer(layout),
                CHECK,
                Show(View::Arrange(layout)),
                Reject,
            ],
        );
        assert_eq!(failed, Err(Failure::Provider(())));
        let denied = run(
            action,
            &[7],
            &[
                CHECK,
                LayoutOffer(layout),
                Reject,
                Offer(cmd, &[], 1),
                Reject,
                RefreshCut,
            ],
        );
        assert_eq!(denied, Err(Failure::Unavailable(cmd)));
        run(
            action,
            &[7],
            &[
                CHECK,
                LayoutOffer(layout),
                Reject,
                Offer(cmd, &[], 1),
                CHECK,
                Submit(cmd, &[], 1),
                Finish(cmd, Ok(PARTIAL)),
            ],
        )
        .unwrap();
    }
}

#[test]
fn creation_binds_the_returned_identity_and_never_replays_after_a_failed_refresh() {
    let kind = CreateKind::Text("json");
    let new = |steps: &[Step<'_>]| run(Action::New(kind), &[7], steps);
    let failed = new(&[CHECK, Create(kind, 1), CHECK, Show(View::Refresh), Reject]);
    assert_eq!(failed, Err(Failure::Provider(())));
    let stale = new(&[
        CHECK,
        Create(kind, 1),
        CHECK,
        Show(View::Refresh),
        CHECK,
        Reject,
    ]);
    assert_eq!(stale, Err(Failure::Provider(())));
    new(&[
        CHECK,
        Create(kind, 1),
        CHECK,
        Show(View::Refresh),
        CHECK,
        Validate(CREATED),
        Show(View::EditCreated(&CREATED)),
    ])
    .unwrap();
}
