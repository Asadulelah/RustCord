//! Port of Vencord's ValidUser: a mention of someone the client doesn't know
//! ("@unknown-user") gets their name when you point at it. The client asks
//! for the profile, as it would if you opened it (see [`ID`]'s uses).

use crate::{Category, Plugin, PluginMeta};

pub const ID: &str = "ValidUser";

pub struct ValidUser;

impl Plugin for ValidUser {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: ID,
            description: "Point at an \"@unknown-user\" mention to load who it is.",
            authors: &["RustCord", "kag-zstudios", "Asadulelah"],
            vencord_equivalent: Some(ID),
            default_enabled: false,
            category: Category::Chat,
        }
    }
}
