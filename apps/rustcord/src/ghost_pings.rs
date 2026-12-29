//! MessageLogger's ghost pings: a message that mentioned you and was deleted
//! before you read it. RustCord doesn't keep the messages of channels that
//! aren't open, so the ones with a mention of you wait here.

use crate::app::RustCord;
use crate::i18n::{tr, trf};
use discord::model::{Id, Message};

/// Most messages held at once; the oldest go first.
const HELD: usize = 200;

/// Whether `m`, which pings you, names you: in a DM every message pings.
fn names_you(m: &Message, me: Id) -> bool {
    m.guild_id.is_some() || m.mention_everyone || m.mentions.iter().any(|u| u.id == me)
}

impl RustCord {
    /// `m` pinged you: kept until you read it.
    pub(crate) fn hold_ping(&mut self, m: &Message) {
        if !self.rencord.enabled("MessageLogger").is_some_and(|p| p.settings.bool("ghostPings")) {
            self.pings_held.clear();
            return;
        }
        if self.store.me_id().is_some_and(|me| names_you(m, me)) {
            self.pings_held.push_back(m.clone());
            if self.pings_held.len() > HELD {
                self.pings_held.pop_front();
            }
        }
    }

    /// The copy of a message that is being deleted, if it pinged you and you haven't read it.
    pub(crate) fn take_ping(&mut self, channel: Id, id: Id) -> Option<Message> {
        let at = self.pings_held.iter().position(|m| m.id == id && m.channel_id == channel)?;
        let read = self.store.read_states.get(&channel).and_then(|r| r.last_read).is_some_and(|read| read >= id);
        self.pings_held.remove(at).filter(|_| !read)
    }

    pub(crate) fn tell_ghost_ping(&mut self, m: &Message) {
        let mut notice = self.notification_about(m);
        // (Nothing to answer or react to any more.)
        notice.offers = None;
        let line = trf("{name} mentioned you and deleted the message: {text}", &[("name", &notice.whole_title()), ("text", &notice.text)]);
        notice.text = format!("{}: {}", tr("Ghost ping"), notice.text);
        self.person_tell(line, m.author.id, notice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dm_only_counts_with_a_mention() {
        let me = Id(9);
        let mut m = Message::default();
        assert!(!names_you(&m, me), "a plain DM");
        m.mentions.push(discord::model::User { id: me, ..Default::default() });
        assert!(names_you(&m, me));
        assert!(names_you(&Message { guild_id: Some(Id(1)), ..Default::default() }, me), "a role ping in a server");
    }
}
