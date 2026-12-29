//! Port of Vencord's MutualGroupDMs: a tab in someone's full profile with
//! the group DMs you are both in. The client builds it (it looks the plugin
//! up by [`ID`]) from the channels it already has.

use crate::{Category, Plugin, PluginMeta};

pub const ID: &str = "MutualGroupDMs";

pub struct MutualGroupDms;

impl Plugin for MutualGroupDms {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: ID,
            description: "Adds a tab to full profiles with the group DMs you are both in.",
            authors: &["RustCord", "kag-zstudios", "Asadulelah"],
            vencord_equivalent: Some(ID),
            default_enabled: false,
            category: Category::FriendsAndProfiles,
        }
    }
}
