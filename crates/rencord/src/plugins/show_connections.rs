//! Port of Vencord's ShowConnections: a person's connected accounts in the
//! small profile card too, not only in the full profile. The client draws
//! them (it looks the plugin up by [`ID`]) from the profile it already has.

use crate::{Category, Plugin, PluginMeta};

pub const ID: &str = "ShowConnections";

pub struct ShowConnections;

impl Plugin for ShowConnections {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: ID,
            description: "Shows someone's connected accounts in the small profile card too.",
            authors: &["RustCord", "kag-zstudios", "Asadulelah"],
            vencord_equivalent: Some(ID),
            default_enabled: false,
            category: Category::FriendsAndProfiles,
        }
    }
}
