//! Keeps a shared window's share going when the application replaces the window: many games
//! close theirs and open another on the way in and out of fullscreen (#578), and a game's
//! launcher hands over to the game itself (#711).
use super::{cloaked, window_id};
use crate::screen::follow_key::game_key;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{HANDLE, HWND},
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};
use windows_capture::window::Window;

/// How often the shared window is looked at (its title may change while it is shared).
const LOOK: Duration = Duration::from_secs(2);

/// What tells one application window from another.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    id: u64,
    process: u32,
    class: String,
    title: String,
    /// The installed game this program belongs to, when it is one ([`game_key`]).
    game: String,
}

/// The shared window as last seen, and the windows there were then (`None`: Windows has not
/// listed them yet, so none can be told to be new).
pub(crate) struct Followed {
    window: Seen,
    others: Option<Vec<u64>>,
    looked: Instant,
}

impl Followed {
    pub(crate) fn new(id: u64) -> Option<Self> {
        let window = look(&Window::from_raw_hwnd(usize::try_from(id).ok()? as *mut _))?;
        let others = others(&window);
        Some(Self {
            window,
            others,
            looked: Instant::now(),
        })
    }

    /// Looks at the window again, now and then.
    pub(crate) fn tick(&mut self) {
        if self.looked.elapsed() < LOOK {
            return;
        }
        self.looked = Instant::now();
        let handle = Window::from_raw_hwnd(self.window.id as usize as *mut _);
        if let Some(now) = look(&handle).filter(|now| now.process == self.window.process) {
            // (The last list stands when Windows doesn't give one now.)
            self.others = others(&now).or(self.others.take());
            self.window = now;
        }
    }

    /// The window to share now that its capture ended: itself if it is still there, else
    /// with `follow` (a game) the one its application has just opened in its place, or the
    /// game's own window when its launcher closed.
    pub(crate) fn window(&self, follow: bool) -> Option<u64> {
        let seen: Vec<Seen> = Window::enumerate()
            .ok()?
            .iter()
            .filter(|window| !cloaked(window))
            .filter_map(look)
            .collect();
        successor(
            &self.window,
            self.others.as_deref().filter(|_| follow),
            &seen,
        )
    }
}

/// The same window, or one that takes its place: of the same process, class and title, or of
/// the same installed game, and not there the last time anyone looked. A window that was
/// already open (another document of the same application) is never shared by itself, and
/// neither is one of several, or any without `others`: then only the same window is.
fn successor(shared: &Seen, others: Option<&[u64]>, now: &[Seen]) -> Option<u64> {
    let same = |seen: &&Seen| seen.process == shared.process && seen.class == shared.class;
    if now.iter().filter(same).any(|seen| seen.id == shared.id) {
        return Some(shared.id);
    }
    let others = others?;
    let replacement = now
        .iter()
        .filter(same)
        .filter(|seen| seen.title == shared.title && !others.contains(&seen.id));
    if let Some(id) = only(replacement) {
        return Some(id);
    }
    if shared.game.is_empty() {
        return None;
    }
    let handover = now
        .iter()
        .filter(|seen| seen.game == shared.game && !others.contains(&seen.id));
    only(handover)
}

/// The one candidate there is, if there is just one.
fn only<'a>(candidates: impl Iterator<Item = &'a Seen>) -> Option<u64> {
    let mut candidates = candidates;
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first.id)
}

/// The windows there are besides this one.
fn others(shared: &Seen) -> Option<Vec<u64>> {
    let windows = Window::enumerate().ok()?;
    let others = windows.iter().map(window_id).filter(|id| *id != shared.id);
    Some(others.collect())
}

fn look(window: &Window) -> Option<Seen> {
    let process = process(window);
    (process != 0).then(|| Seen {
        id: window_id(window),
        process,
        class: class(window),
        title: window.title().unwrap_or_default(),
        game: program_path(process)
            .as_deref()
            .and_then(game_key)
            .unwrap_or_default(),
    })
}

#[allow(unsafe_code)]
fn process(window: &Window) -> u32 {
    let mut process = 0_u32;
    // SAFETY: the pointer is valid for the call; a window that is gone leaves 0.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            HWND(window.as_raw_hwnd()),
            Some(&mut process),
        )
    };
    process
}

/// The program `process` runs, full path, or `None` when Windows won't say.
#[allow(unsafe_code)]
fn program_path(process: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) }.ok()?;
    // The owned handle closes the process handle on every path.
    let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    let mut buffer = [0_u16; 1024];
    let mut length = buffer.len() as u32;
    let read = unsafe {
        QueryFullProcessImageNameW(
            HANDLE(process.as_raw_handle()),
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    read.ok()?;
    Some(String::from_utf16_lossy(&buffer[..length as usize]))
}

#[allow(unsafe_code)]
fn class(window: &Window) -> String {
    let mut name = [0_u16; 256];
    // SAFETY: the buffer's length goes with it; a window that is gone returns 0.
    let length = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetClassNameW(
            HWND(window.as_raw_hwnd()),
            &mut name,
        )
    };
    String::from_utf16_lossy(&name[..usize::try_from(length).unwrap_or(0)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::follow_key::game_key;

    fn seen(id: u64, process: u32, title: &str) -> Seen {
        Seen {
            id,
            process,
            class: "Game".into(),
            title: title.into(),
            game: String::new(),
        }
    }

    #[test]
    fn a_game_s_new_fullscreen_window_takes_over() {
        let shared = seen(1, 7, "Some Game");
        // Still there (its capture failed): the same window again.
        assert_eq!(
            successor(
                &shared,
                Some(&[]),
                &[seen(2, 7, "Some Game"), shared.clone()]
            ),
            Some(1)
        );
        // Replaced by a new one.
        assert_eq!(
            successor(
                &shared,
                Some(&[]),
                &[seen(9, 8, "Some Game"), seen(2, 7, "Some Game")]
            ),
            Some(2)
        );
    }

    #[test]
    fn no_other_window_is_shared_instead() {
        let shared = seen(1, 7, "Document");
        // Another window of the application that was already open, one with another title
        // or class, another application's, or two that could be it.
        assert_eq!(
            successor(&shared, Some(&[2]), &[seen(2, 7, "Document")]),
            None
        );
        assert_eq!(
            successor(&shared, Some(&[]), &[seen(2, 7, "Private")]),
            None
        );
        assert_eq!(
            successor(
                &shared,
                Some(&[]),
                &[Seen {
                    class: "Dialog".into(),
                    ..seen(2, 7, "Document")
                }]
            ),
            None
        );
        assert_eq!(
            successor(&shared, Some(&[]), &[seen(2, 8, "Document")]),
            None
        );
        assert_eq!(
            successor(
                &shared,
                Some(&[]),
                &[seen(2, 7, "Document"), seen(3, 7, "Document")]
            ),
            None
        );
        assert_eq!(successor(&shared, Some(&[]), &[]), None);
        // Not a game, or the windows there were are not known: only the same window.
        assert_eq!(successor(&shared, None, &[seen(2, 7, "Document")]), None);
        assert_eq!(
            successor(&shared, None, &[seen(2, 7, "Document"), shared.clone()]),
            Some(1)
        );
    }

    #[test]
    fn a_game_s_own_window_takes_over_from_its_launcher() {
        let launcher = Seen {
            class: "RiotWindowClass".into(),
            game: game_key(r"C:\Riot Games\League of Legends\LeagueClientUx.exe").unwrap(),
            ..seen(1, 7, "League of Legends")
        };
        let client = Seen {
            class: "RiotWindowClass".into(),
            title: "League of Legends (TM) Client".into(),
            game: game_key(r"C:\Riot Games\League of Legends\Game\League of Legends.exe").unwrap(),
            ..seen(2, 9, "")
        };
        assert_eq!(successor(&launcher, Some(&[]), &[client.clone()]), Some(2));
        // Another game, or the game's window that was already open: not taken.
        let other = Seen {
            game: game_key(r"C:\Riot Games\VALORANT\live\VALORANT.exe").unwrap(),
            ..seen(3, 10, "VALORANT")
        };
        assert_eq!(
            successor(&launcher, Some(&[]), &[other.clone(), client.clone()]),
            None
        );
        assert_eq!(successor(&launcher, Some(&[2]), &[client]), None);
        // Not when the share does not follow games.
        assert_eq!(successor(&launcher, None, &[other]), None);
    }
}
