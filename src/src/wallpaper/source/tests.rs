use super::*;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn fixture() -> Source {
    Source {
        shell: 1,
        shell_pid: 11,
        worker: 2,
        bounds: rect(0, 0, 5120, 1440),
        provider: Provider::WallpaperEngine,
        players: vec![Player {
            pid: 22,
            started: stamp(1),
        }],
        tiles: vec![
            Tile {
                window: 3,
                class: Class::Video,
                pid: 22,
                bounds: rect(0, 0, 2560, 1440),
            },
            Tile {
                window: 4,
                class: Class::Scene,
                pid: 22,
                bounds: rect(2560, 0, 5120, 1440),
            },
        ],
    }
}

fn stamp(n: u32) -> FILETIME {
    FILETIME {
        dwLowDateTime: n,
        dwHighDateTime: 2,
    }
}

const MPV: &str = r"C:\Program Files\Lively Wallpaper\plugins\mpv\mpv.exe";

fn lively_tiles() -> Vec<Tile> {
    let mut tiles = fixture().tiles;
    tiles[0].class = Class::Mpv;
    tiles[1].class = Class::Mpv;
    tiles[1].pid = 23;
    tiles
}

#[test]
fn leaves_keep_host_order_and_physical_coordinates_for_both_providers() {
    let engine = fixture();
    assert_eq!(
        engine.tiles().collect::<Vec<_>>(),
        [
            (HWND(3usize as _), rect(0, 0, 2560, 1440)),
            (HWND(4usize as _), rect(2560, 0, 5120, 1440)),
        ]
    );

    let mut tiles = lively_tiles();
    tiles[0].bounds = rect(-2560, -720, 0, 720);
    tiles[1].bounds = rect(0, -720, 2560, 720);
    tiles.reverse();
    let (provider, players) =
        provider::identify(&tiles, |pid| Some((stamp(pid), MPV.into()))).unwrap();
    let lively = Source {
        tiles,
        provider,
        players,
        bounds: rect(-2560, -720, 2560, 720),
        ..engine
    };
    assert_eq!(
        lively.tiles().collect::<Vec<_>>(),
        [
            (HWND(4usize as _), rect(0, -720, 2560, 720)),
            (HWND(3usize as _), rect(-2560, -720, 0, 720)),
        ]
    );
}

#[test]
fn only_exact_player_executables_match() {
    let tiles = fixture().tiles;
    let accepts = |s: &str| provider::identify(&tiles, |_| Some((stamp(1), s.into()))).is_some();
    assert!(accepts(r"C:\test\Wallpaper64.EXE"));
    assert!(accepts(r"C:\test\wallpaper32.exe"));
    for name in [
        r"C:\wallpaper64.exe\other.exe",
        "wallpaper64.exe.bak",
        "xwallpaper32.exe",
        "icon-layer.exe",
        MPV,
        "",
    ] {
        assert!(!accepts(name));
    }
}

#[test]
fn engine_video_and_scene_share_one_player() {
    let mut s = fixture();
    assert_eq!(s.label(), "Wallpaper Engine");
    let mut reads = 0;
    let (provider, players) = provider::identify(&s.tiles, |_| {
        reads += 1;
        Some((stamp(1), r"C:\test\wallpaper64.exe".into()))
    })
    .unwrap();
    assert_eq!(reads, 1);
    assert_eq!((provider, players), (s.provider, s.players));
    s.tiles[1].pid += 1;
    assert!(provider::identify(&s.tiles, |_| panic!()).is_none());
    s.tiles[1].class = Class::Mpv;
    assert!(provider::identify(&s.tiles, |_| panic!()).is_none());
    s.tiles[1].pid -= 1;
    assert!(provider::identify(&s.tiles, |_| panic!()).is_none());
}

#[test]
fn mpv_class_requires_the_standard_lively_bundle() {
    let tiles = lively_tiles();
    let accepts =
        |s: &str| provider::identify(&tiles[..1], |_| Some((stamp(1), s.into()))).is_some();
    assert!(accepts(MPV));
    assert!(accepts(r"D:\动态\Lively Wallpaper\Plugins\Mpv\MPV.EXE"));
    for path in [
        "mpv.exe",
        r"C:\test\wallpaper64.exe",
        r"C:\mpv\mpv.exe",
        r"C:\other\plugins\mpv\mpv.exe",
        r"C:\not Lively Wallpaper\plugins\mpv\mpv.exe",
        r"C:\Lively Wallpaper\otherplugins\mpv\mpv.exe",
        r"C:\Lively Wallpaper\plugins\othermpv\mpv.exe",
        r"C:\Lively Wallpaper\plugins\mpv\mpv.exe.bak",
        r"C:\Lively Wallpaper\plugins\mpv\mpv.exe\other.exe",
        r"C:\..\Lively Wallpaper\plugins\mpv\mpv.exe",
        r"\\remote\Lively Wallpaper\plugins\mpv\mpv.exe",
        r"Lively Wallpaper\plugins\mpv\mpv.exe",
    ] {
        assert!(!accepts(path), "{path}");
    }
}

#[test]
fn lively_players_must_share_an_install_and_all_remain_current() {
    let tiles = lively_tiles();
    let (provider, players) = provider::identify(&tiles, |pid| {
        Some((
            stamp(pid),
            if pid == 22 {
                MPV.into()
            } else {
                MPV.to_ascii_uppercase()
            },
        ))
    })
    .unwrap();
    assert_eq!(provider, Provider::Lively);
    assert_eq!(provider.label(), "Lively Wallpaper");
    assert_eq!(players.len(), 2);
    assert_eq!(
        players[1],
        Player {
            pid: 23,
            started: stamp(23)
        }
    );
    let mut s = Source {
        provider,
        players,
        tiles,
        ..fixture()
    };
    let original = Source {
        provider,
        players: vec![
            Player {
                pid: 22,
                started: stamp(22),
            },
            Player {
                pid: 23,
                started: stamp(23),
            },
        ],
        tiles: lively_tiles(),
        ..fixture()
    };
    assert_eq!(s, original);
    s.players[1].started = stamp(24);
    assert_ne!(s, original);
    assert!(
        provider::identify(&s.tiles, |pid| (pid == 22)
            .then(|| (stamp(pid), MPV.into())))
        .is_none()
    );
    assert!(
        provider::identify(&s.tiles, |pid| {
            Some((
                stamp(pid),
                if pid == 22 {
                    MPV.into()
                } else {
                    MPV.replace("C:", "D:")
                },
            ))
        })
        .is_none()
    );
}

#[test]
fn unknown_sibling_stale_handle_or_ambiguous_class_rejects_host() {
    let [left, right, other] = [3usize, 4, 5].map(|n| HWND(n as _));
    let known = || vec![(left, Class::Video), (right, Class::Scene)];
    assert_eq!(
        partition(&[right, left], known()),
        Some(vec![Class::Scene, Class::Video])
    );
    assert!(partition(&[left], vec![(left, Class::Mpv)]).is_some());
    assert!(partition(&[], vec![]).is_none());
    assert!(partition(&[left, right, other], known()).is_none());
    assert!(partition(&[left, other], known()).is_none());
    assert!(
        partition(
            &[left, right],
            vec![(left, Class::Video), (left, Class::Scene)]
        )
        .is_none()
    );
    assert!(partition(&[left], known()).is_none());
}

#[test]
fn known_layout_single_screen_and_negative_origin() {
    let mut s = fixture();
    assert!(tiled(s.bounds(), &s.tiles));
    assert!(tiled(s.tiles[0].bounds, &s.tiles[..1]));
    for r in std::iter::once(&mut s.bounds).chain(s.tiles.iter_mut().map(|t| &mut t.bounds)) {
        r.left -= 2560;
        r.right -= 2560;
        r.top -= 720;
        r.bottom -= 720;
    }
    assert!(tiled(s.bounds(), &s.tiles));
}

#[test]
fn rejects_gaps_overlaps_partial_and_invalid_rects() {
    let mut s = fixture();
    assert!(!tiled(s.bounds(), &[]));
    assert!(!tiled(s.bounds(), &s.tiles[..1]));
    for r in [
        rect(2561, 0, 5120, 1440),
        rect(2559, 0, 5119, 1440), // overlap and gap, same total area
        rect(2560, 0, 5121, 1440),
        rect(2560, 0, 2560, 1440),
        rect(2560, 0, 2559, 1440),
        rect(2560, 1, 5120, 1440),
        rect(2560, -1, 5120, 1439),
    ] {
        s.tiles[1].bounds = r;
        assert!(!tiled(s.bounds(), &s.tiles));
    }
    assert!(!tiled(rect(i32::MIN, 0, i32::MAX, 1), &s.tiles));
}

#[test]
fn a_replaced_process_or_window_never_reuses_the_session() {
    let expected = fixture();
    assert_eq!(expected, fixture());
    let changes: [fn(&mut Source); 11] = [
        |s| s.shell += 1,
        |s| s.shell_pid += 1,
        |s| s.worker += 1,
        |s| s.players[0].pid += 1,
        |s| s.players[0].started.dwLowDateTime += 1,
        |s| s.provider = Provider::Lively,
        |s| s.bounds.bottom -= 1,
        |s| s.tiles[0].window += 1,
        |s| s.tiles[0].class = Class::Scene,
        |s| s.tiles[0].pid += 1,
        |s| s.tiles[0].bounds.top += 1,
    ];
    for change in changes {
        let mut current = fixture();
        change(&mut current);
        assert_ne!(expected, current);
    }
}
