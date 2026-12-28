//! Which installed game a program belongs to, so a share can follow it when a launcher closes
//! and the game opens its own window (League of Legends' launcher to its client, #711).

/// The game folder of a program's path, or `None` when it has none.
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
    for marker in MARKERS {
        if let Some(at) = form.find(marker) {
            let rest = &form[at + marker.len()..];
            let end = rest.find('/').unwrap_or(rest.len());
            if end > 0 {
                return Some(form[..at + marker.len() + end].to_string());
            }
        }
    }
    let (folder, program) = form.rsplit_once('/')?;
    (!folder.is_empty() && !program.is_empty()).then(|| folder.to_string())
}

#[cfg(test)]
mod tests {
    use super::game_key;

    #[test]
    fn a_launcher_and_its_game_share_a_folder() {
        let launcher = game_key(r"C:\Riot Games\League of Legends\LeagueClientUx.exe");
        let game = game_key(r"C:\Riot Games\League of Legends\Game\League of Legends.exe");
        assert_eq!(launcher, Some("c:/riot games/league of legends".into()));
        assert_eq!(launcher, game);
        assert_ne!(
            game_key(r"C:\Riot Games\VALORANT\live\VALORANT.exe"),
            launcher
        );
    }

    #[test]
    fn a_game_in_a_library_keeps_its_own_folder() {
        let game = game_key(r"D:\SteamLibrary\steamapps\common\Some Game\bin\game.exe");
        assert_eq!(
            game,
            Some("d:/steamlibrary/steamapps/common/some game".into())
        );
        assert_ne!(
            game_key(r"D:\SteamLibrary\steamapps\common\Other Game\game.exe"),
            game
        );
        assert_eq!(
            game_key("/opt/elsewhere/game.exe"),
            Some("/opt/elsewhere".into())
        );
        assert_eq!(game_key("game.exe"), None);
    }
}
