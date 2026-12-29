//! Port of Vencord's PermissionsViewer: "View Permissions" in a member's, a
//! channel's and a server's menu lists what someone may do there and which
//! roles or channel overwrites let them. It changes nothing and asks
//! Discord for nothing. The client draws it (it looks the plugin up by [`ID`]).

use crate::{Category, Plugin, PluginMeta, PluginSettings, SettingDef};

pub const ID: &str = "PermissionsViewer";

pub struct PermissionsViewer;

impl Plugin for PermissionsViewer {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: ID,
            description: "Shows the permissions someone has in a server or channel, and which roles give them.",
            authors: &["RustCord", "kag-zstudios", "Asadulelah"],
            vencord_equivalent: Some(ID),
            default_enabled: false,
            category: Category::ServersAndChannels,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef::select(
            "permissionsSortOrder",
            "Order of roles",
            "Which of the roles giving a permission is listed first.",
            "highestRole",
            &[("highestRole", "Highest role"), ("lowestRole", "Lowest role")],
        )]
    }
}

/// The roles giving a permission are listed lowest first.
pub fn lowest_first(settings: &PluginSettings) -> bool {
    settings.text("permissionsSortOrder") == "lowestRole"
}
