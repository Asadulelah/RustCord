//! NotifyUserChanges, after the Vencord plugin of that name: a notice when
//! someone you picked changes their status or voice channel. The client
//! watches the events Discord sends it anyway (`person_alerts.rs`).

use crate::{Category, Plugin, PluginMeta, SettingDef};

pub const ID: &str = "NotifyUserChanges";
/// The setting with the people picked.
pub const PEOPLE: &str = "userIds";

pub struct NotifyUserChanges;

impl Plugin for NotifyUserChanges {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: ID,
            description: "Tells you when people you picked come online, go offline or change voice channel. Pick them in their right-click menu.",
            authors: &["RustCord", "Asadulelah"],
            vencord_equivalent: Some(ID),
            default_enabled: false,
            category: Category::FriendsAndProfiles,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::bool("notifyStatus", "Status", "Tell you when their status changes.", true),
            SettingDef::bool("notifyVoice", "Voice channels", "Tell you when they join or leave a voice channel you can see.", false),
            SettingDef::text(PEOPLE, "People", "User IDs, comma separated.", "123456789012345678, …", false),
        ]
    }
}
