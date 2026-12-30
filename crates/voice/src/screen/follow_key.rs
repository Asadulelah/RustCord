//! Which installed game a program belongs to, so a share can follow it when a launcher closes
//! and the game opens its own window (League of Legends' launcher to its client, #711).

/// The game folder of a program's path, or `None` when it has none of its own.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn game_key(path: &str) -> Option<String> {
    /// Folders whose next folder is a game's own.
    const MARKERS: &[&str] = &[
        "/steamapps/common/",
        "/epic games/",
        "/riot games/",
        "/xboxgames/",
        "/gog galaxy/games/",
        "/ubisoft game launcher/games/",
        "/ea games/",
        "/origin games/",
        "/hoyoplay/games/",
        "/wargaming.net/",
        "/lutris/",
        "/itch/apps/",
        "/games/",
    ];
    let form = path.to_lowercase().replace('\\', "/");
    let (folder, program) = form.rsplit_once('/')?;
    // (Java runs anything: its folder says nothing about the game.)
    if matches!(program, "" | "java.exe" | "javaw.exe") {
        return None;
    }
    for marker in MARKERS {
        if let Some(at) = form.find(marker) {
            let rest = &form[at + marker.len()..];
            if let Some(end) = rest.find('/').filter(|end| *end > 0) {
                return Some(form[..at + marker.len() + end].to_string());
            }
        }
    }
    (!everyones(folder)).then(|| folder.to_string())
}

/// Whether unrelated programs lie side by side in `folder`.
fn everyones(folder: &str) -> bool {
    const NAMES: &[&str] = &[
        "desktop",
        "downloads",
        "documents",
        "program files",
        "program files (x86)",
        "programs",
        "temp",
        "games",
    ];
    // (Without a slash: a drive's own folder.)
    folder.contains(":/windows/")
        || folder.ends_with(":/windows")
        || folder
            .rsplit_once('/')
            .is_none_or(|(_, name)| NAMES.contains(&name))
}

/// Whether two programs belong to the same game: they share its folder, or the folder of one
/// (the launcher) holds the other's.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn same_game(one: &str, other: &str) -> bool {
    let inside = |outer: &str, inner: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    !one.is_empty() && !other.is_empty() && (inside(one, other) || inside(other, one))
}

#[cfg(test)]
mod tests {
    use super::{game_key, same_game};

    #[test]
    fn a_launcher_and_its_game_share_a_folder() {
        let launcher = game_key(r"C:\Riot Games\League of Legends\LeagueClientUx.exe").unwrap();
        let game = game_key(r"C:\Riot Games\League of Legends\Game\League of Legends.exe").unwrap();
        assert_eq!(launcher, "c:/riot games/league of legends");
        assert_eq!(launcher, game);
        let other = game_key(r"C:\Riot Games\VALORANT\live\VALORANT.exe").unwrap();
        assert!(same_game(&launcher, &game) && !same_game(&launcher, &other));
        // Outside a library: the game lies in the launcher's folder.
        let launcher = game_key(r"D:\League of Legends\LeagueClientUx.exe").unwrap();
        let game = game_key(r"D:\League of Legends\Game\League of Legends.exe").unwrap();
        assert!(same_game(&launcher, &game) && same_game(&game, &launcher));
        let other = game_key(r"D:\League of Legends PBE\LeagueClientUx.exe").unwrap();
        assert!(!same_game(&launcher, &other));
        assert!(!same_game(&launcher, "") && !same_game("", ""));
    }

    #[test]
    fn a_game_in_a_library_keeps_its_own_folder() {
        let game = game_key(r"D:\SteamLibrary\steamapps\common\Some Game\bin\game.exe");
        assert_eq!(
            game.as_deref(),
            Some("d:/steamlibrary/steamapps/common/some game")
        );
        assert_ne!(
            game_key(r"D:\SteamLibrary\steamapps\common\Other Game\game.exe"),
            game
        );
        assert_eq!(
            game_key("/opt/elsewhere/game.exe").as_deref(),
            Some("/opt/elsewhere")
        );
        assert_eq!(game_key("game.exe"), None);
    }

    #[test]
    fn programs_that_only_lie_side_by_side_are_no_game() {
        for path in [
            r"C:\Windows\System32\notepad.exe",
            r"C:\Windows\explorer.exe",
            r"C:\Users\me\Downloads\game.exe",
            r"C:\Users\me\Desktop\game.exe",
            r"D:\game.exe",
            r"D:\Games\game.exe",
            r"C:\Program Files\Java\jre-21\bin\javaw.exe",
        ] {
            assert_eq!(game_key(path), None, "{path}");
        }
    }
}
