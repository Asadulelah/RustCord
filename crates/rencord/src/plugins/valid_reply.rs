//! Port of Vencord's ValidReply: a reply whose original isn't there
//! ("Original message was deleted") asks Discord for that one message when
//! you point at it, once, and shows it if it still exists.

use crate::{Category, Plugin, PluginMeta};
use discord::model::Id;

pub const ID: &str = "ValidReply";

pub struct ValidReply;

impl Plugin for ValidReply {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: ID,
            description: "Point at a reply's \"Original message was deleted\" to look for the message once more. It asks Discord for that one message.",
            authors: &["RustCord", "kag-zstudios", "Asadulelah"],
            vencord_equivalent: Some(ID),
            default_enabled: false,
            category: Category::Chat,
        }
    }
}

const TAG: &str = "valid-reply:";

/// The tag of the one request for `msg`.
pub fn tag(msg: Id) -> String {
    format!("{TAG}{msg}")
}

/// Which message a tag from [`tag`] asked for.
pub fn tagged(tag: &str) -> Option<Id> {
    tag.strip_prefix(TAG)?.parse().ok().map(Id)
}

/// The request: the page of one message around it, as Discord's web client
/// asks for a message it jumps to.
pub fn path(channel: Id, msg: Id) -> String {
    format!("/channels/{channel}/messages?limit=1&around={msg}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_known_by_its_tag() {
        assert_eq!(tagged(&tag(Id(42))), Some(Id(42)));
        assert_eq!(tagged("note:42"), None);
        assert_eq!(path(Id(1), Id(2)), "/channels/1/messages?limit=1&around=2");
    }
}
