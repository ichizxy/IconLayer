//! Product-specific evidence. A match is never a capture target on its own:
//! the common selector must also prove a dedicated classic WorkerW.
use super::{FILETIME, PCWSTR, Player, Tile, w};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Class {
    Video,
    Scene,
    Mpv,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Provider {
    WallpaperEngine,
    Lively,
}

pub(super) fn classes() -> impl Iterator<Item = (PCWSTR, Class)> {
    [
        (w!("WPEVideoWallpaper"), Class::Video),
        (w!("WPEDesktopDX11Window"), Class::Scene),
        (w!("mpv"), Class::Mpv),
    ]
    .into_iter()
}

impl Class {
    fn provider(self) -> Provider {
        match self {
            Self::Video | Self::Scene => Provider::WallpaperEngine,
            Self::Mpv => Provider::Lively,
        }
    }
}

impl Provider {
    #[cfg(test)]
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::WallpaperEngine => "Wallpaper Engine",
            Self::Lively => "Lively Wallpaper",
        }
    }

    fn accepts(self, path: &str) -> bool {
        match self {
            Self::WallpaperEngine => {
                let file = path.rsplit('\\').next().unwrap_or_default();
                file.eq_ignore_ascii_case("wallpaper64.exe")
                    || file.eq_ignore_ascii_case("wallpaper32.exe")
            }
            Self::Lively => bundled_mpv(path),
        }
    }
}

// Fixture-tested only. lively-community/lively (core-separation): Constants.cs
// + VideoMpvPlayer.cs launch this plugin; WinDesktopCore.TryAttachToDesktop
// reparents it to WorkerW. mpv-player/mpv video/out/w32_common.c defines "mpv".
// Restrict to the standard install folder (lively #2322), not arbitrary mpv.
fn bundled_mpv(path: &str) -> bool {
    let [drive, b':', b'\\', ..] = path.as_bytes() else {
        return false;
    };
    if !drive.is_ascii_alphabetic() {
        return false;
    }
    let mut parts = path[3..].rsplit('\\');
    for expected in ["mpv.exe", "mpv", "plugins", "Lively Wallpaper"] {
        if !parts
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case(expected))
        {
            return false;
        }
    }
    parts.all(|s| !s.is_empty() && !s.ends_with(['.', ' ']) && !s.contains(['/', ':', '\0']))
}

// WE videos and scenes must share one process. Lively can start a separate
// player per screen, but all instances must run the very same installed image.
pub(super) fn identify(
    tiles: &[Tile],
    mut inspect: impl FnMut(u32) -> Option<(FILETIME, String)>,
) -> Option<(Provider, Vec<Player>)> {
    let first = tiles.first()?;
    let provider = first.class.provider();
    if tiles.iter().any(|tile| {
        tile.class.provider() != provider
            || (provider == Provider::WallpaperEngine && tile.pid != first.pid)
    }) {
        return None;
    }
    let (started, image) = inspect(first.pid)?;
    if !provider.accepts(&image) {
        return None;
    }
    let mut players = vec![Player {
        pid: first.pid,
        started,
    }];
    for tile in &tiles[1..] {
        let pid = tile.pid;
        if players.iter().any(|player| player.pid == pid) {
            continue;
        }
        let (started, path) = inspect(pid)?;
        if !image.eq_ignore_ascii_case(&path) {
            return None;
        }
        players.push(Player { pid, started });
    }
    Some((provider, players))
}
