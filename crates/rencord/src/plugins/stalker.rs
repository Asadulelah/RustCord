//! Stalker, after the Vencord user plugin of that name: a notice when
//! someone you picked writes, starts typing or changes their profile. The
//! client watches the events Discord sends it anyway (`person_alerts.rs`);
//! nothing is asked for and no record is kept.

use crate::{Category, Plugin, PluginMeta, PluginSettings, SettingDef};

pub const ID: &str = "Stalker";
/// The setting with the people picked.
pub const PEOPLE: &str = "whitelistedIds";

pub struct Stalker;

impl Plugin for Stalker {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: ID,
            description: "Tells you when people you picked send a message, start typing or change their name or picture. Pick them in their right-click menu.",
            authors: &["RustCord", "Asadulelah"],
            vencord_equivalent: Some(ID),
            default_enabled: false,
            category: Category::FriendsAndProfiles,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::bool("trackSentMessage", "Messages", "Tell you when they send a message in a channel you can see.", true),
            SettingDef::bool("trackStartedTyping", "Typing", "Tell you when they start typing.", true),
            SettingDef::bool("trackUserProfileChanges", "Profile changes", "Tell you when their name or picture changes.", true),
            SettingDef::bool("showMessageBody", "Show the message", "Include what they wrote in the notice.", true),
            SettingDef::number("charLimit", "Longest message shown", "Characters of the message in the notice. 0 shows all of it.", 100.0, 0.0, 2000.0),
            SettingDef::text(PEOPLE, "People", "User IDs, comma separated.", "123456789012345678, …", false),
        ]
    }
}

/// What a notice says of a message: `None` without its text.
pub fn body(settings: &PluginSettings, text: &str) -> Option<String> {
    if !settings.bool("showMessageBody") {
        return None;
    }
    let limit = settings.number("charLimit").max(0.0) as usize;
    if limit == 0 || text.chars().count() <= limit {
        return Some(text.to_string());
    }
    Some(text.chars().take(limit).chain(['…']).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SettingValue;

    #[test]
    fn a_long_message_is_cut_and_can_be_left_out() {
        let mut s = PluginSettings::new(Stalker.settings(), Default::default());
        assert_eq!(body(&s, "hello").as_deref(), Some("hello"));
        s.set("charLimit", SettingValue::Number(2.0));
        assert_eq!(body(&s, "héllo").as_deref(), Some("hé…"));
        s.set("charLimit", SettingValue::Number(0.0));
        assert_eq!(body(&s, "hello").as_deref(), Some("hello"));
        s.set("showMessageBody", SettingValue::Bool(false));
        assert_eq!(body(&s, "hello"), None);
    }
}
