//! Notices about people you picked: NotifyUserChanges (their status and
//! voice channel) and Stalker (their messages, typing and profile). Both only
//! look at events Discord sends anyway: nothing is asked for or kept.

use crate::app::RustCord;
use crate::i18n::{tr, trf};
use crate::tray::{Notification, NotificationTarget};
use discord::model::{channel_kind, Id, Message, User};
use rencord::plugins::{notify_user_changes as changes, stalker};
use rencord::SettingValue;
use serde_json::Value;
use std::time::Duration;

/// Typing again within this long is the same typing.
const TYPING_FOR: Duration = Duration::from_secs(10);

/// Which plugin someone is picked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watch {
    Changes,
    Stalk,
}

impl Watch {
    /// The plugin, and its setting with the people picked.
    fn plugin(self) -> (&'static str, &'static str) {
        match self {
            Watch::Changes => (changes::ID, changes::PEOPLE),
            Watch::Stalk => (stalker::ID, stalker::PEOPLE),
        }
    }
}

/// Someone picked, as an event about them finds them.
pub(crate) struct Before {
    user: Id,
    status: Option<String>,
    voice: Option<Id>,
    /// They start typing here.
    typing: Option<Id>,
    /// The notice for the message they sent.
    message: Option<Notification>,
    /// Their profile as the event has it, when it differs.
    profile: Option<(User, Vec<&'static str>)>,
}

/// `old` with what `new` (a user in an event, often partial) says, and what
/// that changes.
fn profile_change(old: &User, new: &Value) -> Option<(User, Vec<&'static str>)> {
    let (mut user, mut changed) = (old.clone(), Vec::new());
    if let Some(name) = new["username"].as_str().filter(|n| !n.is_empty() && *n != old.username) {
        user.username = name.into();
        changed.push("username");
    }
    // (Null takes one away; left out, it's as it was.)
    let given = |key: &str| new.get(key).map(|v| v.as_str().map(String::from));
    if let Some(name) = given("global_name").filter(|n| *n != old.global_name) {
        user.global_name = name;
        changed.push("display name");
    }
    if let Some(avatar) = given("avatar").filter(|a| *a != old.avatar) {
        user.avatar = avatar;
        changed.push("picture");
    }
    (!changed.is_empty()).then_some((user, changed))
}

fn status_name(status: &str) -> &'static str {
    match status {
        "online" => "Online",
        "idle" => "Idle",
        "dnd" => "Do Not Disturb",
        _ => "Offline",
    }
}

impl RustCord {
    fn watches(&self, which: Watch, user: Id) -> bool {
        let (plugin, people) = which.plugin();
        self.rencord.enabled(plugin).is_some_and(|p| p.settings.list(people).iter().any(|id| *id == user.to_string()))
    }

    /// The switches for `user` in their menus: what each does, its label and whether it's on.
    pub(crate) fn watch_rows(&self, user: Id) -> Vec<(Watch, &'static str, bool)> {
        [(Watch::Changes, "Notify on Changes"), (Watch::Stalk, "Stalk User")]
            .into_iter()
            .filter(|(w, _)| self.rencord.enabled(w.plugin().0).is_some() && Some(user) != self.store.me_id())
            .map(|(w, label)| (w, label, self.watches(w, user)))
            .collect()
    }

    pub(crate) fn toggle_watch(&mut self, which: Watch, user: Id) {
        let (plugin, people) = which.plugin();
        let Some(i) = self.rencord.entries().iter().position(|e| e.meta.id == plugin) else { return };
        let (mut ids, user) = (self.rencord.entries()[i].settings.list(people), user.to_string());
        match ids.iter().position(|id| *id == user) {
            Some(at) => drop(ids.remove(at)),
            None => ids.push(user),
        }
        self.rencord.set_setting(i, people, SettingValue::Text(ids.join(", ")));
    }

    /// Before the event `name` is applied: `None` unless it is about someone picked.
    pub(crate) fn person_before(&self, name: &str, d: &Value) -> Option<Before> {
        let about = match name {
            "PRESENCE_UPDATE" | "GUILD_MEMBER_UPDATE" | "RELATIONSHIP_UPDATE" => &d["user"],
            "MESSAGE_CREATE" => &d["author"],
            "VOICE_STATE_UPDATE" | "TYPING_START" => &Value::Null,
            _ => return None,
        };
        let user = Id::from_value(if about.is_null() { &d["user_id"] } else { &about["id"] })?;
        let (notify, stalk) = (self.watches(Watch::Changes, user), self.watches(Watch::Stalk, user));
        if !(notify || stalk) || Some(user) == self.store.me_id() {
            return None;
        }
        let wants = |plugin: &str, setting: &str| self.rencord.enabled(plugin).is_some_and(|p| p.settings.bool(setting));
        // (Discord leaves offline friends out of its list; of anyone else
        // unlisted RustCord just doesn't know.)
        let known = self.store.presences.contains_key(&user) || self.store.relationships.get(&user).is_some_and(|r| r.kind == 1);
        let status = (notify && known && wants(changes::ID, "notifyStatus")).then(|| self.store.status_of(user).to_string());
        // The channel in front of you shows it already.
        let focused = self.ctx.input(|i| i.focused);
        let elsewhere = Id::from_value(&d["channel_id"]).filter(|c| !focused || self.current_channel != Some(*c));
        let typing = elsewhere.filter(|c| {
            let already = self.store.typing.get(c).is_some_and(|l| l.iter().any(|t| t.user == user && t.since.elapsed() < TYPING_FOR));
            name == "TYPING_START" && stalk && !already && wants(stalker::ID, "trackStartedTyping")
        });
        let message = elsewhere.filter(|_| name == "MESSAGE_CREATE" && stalk && wants(stalker::ID, "trackSentMessage")).and_then(|_| self.sent_notice(d));
        let profile = (stalk && wants(stalker::ID, "trackUserProfileChanges")).then(|| profile_change(self.store.users.get(&user)?, about)).flatten();
        Some(Before { user, status, voice: self.seen_voice(user).filter(|_| notify), typing, message, profile })
    }

    /// The notice for a message, unless it has its own notification.
    fn sent_notice(&self, d: &Value) -> Option<Notification> {
        let m = discord::model::read::<Message>(d).filter(|m| !self.store.should_alert(m))?;
        let mut notice = self.notification_about(&m);
        let settings = &self.rencord.enabled(stalker::ID)?.settings;
        notice.text = stalker::body(settings, &notice.text).unwrap_or_else(|| tr("Sent a message").to_string());
        Some(notice)
    }

    /// The voice channel `user` is in, if you can see it.
    fn seen_voice(&self, user: Id) -> Option<Id> {
        self.store.voice_channel_of(user).filter(|c| self.store.channels.get(c).is_some_and(|c| self.store.can_view(c)))
    }

    /// After the event was applied: tell what it changed.
    pub(crate) fn person_after(&mut self, before: Before) {
        let user = before.user;
        let mut notices = Vec::new();
        if let Some((now, changed)) = before.profile {
            let what: Vec<&str> = changed.into_iter().map(tr).collect();
            let was = self.store.users.get(&user).map(|u| self.store.name_in(None, None, u)).unwrap_or_default();
            // (Known from here on: each server you share tells of it again.)
            self.store.users.insert(user, now);
            notices.push((trf("{name} changed their {what}.", &[("name", &was), ("what", &what.join(", "))]), None));
        }
        let Some(person) = self.store.users.get(&user).cloned() else { return };
        let name = self.store.name_in(None, None, &person);
        let now = self.store.status_of(user);
        if before.status.is_some_and(|was| was != now) {
            notices.push((trf("{name} is now {status}.", &[("name", &name), ("status", &tr(status_name(now)))]), None));
        }
        let voice = self.seen_voice(user);
        let mine = self.voice.as_ref().map(|v| v.channel);
        let tells_voice = self.watches(Watch::Changes, user) && self.rencord.enabled(changes::ID).is_some_and(|p| p.settings.bool("notifyVoice"));
        if tells_voice && voice != before.voice {
            // (In your own call you hear it.)
            if let Some(joined) = voice.filter(|c| Some(*c) != mine) {
                notices.push((trf("{name} joined {channel}.", &[("name", &name), ("channel", &self.store.channel_name(joined))]), Some(joined)));
            } else if let Some(left) = before.voice.filter(|c| voice.is_none() && Some(*c) != mine) {
                notices.push((trf("{name} left {channel}.", &[("name", &name), ("channel", &self.store.channel_name(left))]), Some(left)));
            }
        }
        if let Some(channel) = before.typing {
            notices.push((trf("{name} is typing in {channel}.", &[("name", &name), ("channel", &self.store.channel_name(channel))]), Some(channel)));
        }
        // (Their status is no channel's: a click opens your DM with them, if there is one.)
        let dm = self.store.channels.private().find(|c| c.kind == channel_kind::DM && c.recipients.first().is_some_and(|u| u.id == user)).map(|c| c.id);
        for (text, channel) in notices {
            let target = channel.or(dm).map(|channel| NotificationTarget { account: self.account, guild: self.store.channels.get(&channel).and_then(|c| c.guild_id), channel });
            self.person_tell(text.clone(), user, Notification { title: name.clone(), text, avatar: Some(person.avatar_or_default(128)), target, ..Default::default() });
        }
        if let Some(notice) = before.message {
            self.person_tell(format!("{}: {}", notice.whole_title(), notice.text), user, notice);
        }
    }

    /// A notification about `who` with the message sound, also while RustCord
    /// is in front: you asked for these. With notifications off, a line in the window.
    pub(crate) fn person_tell(&mut self, line: String, who: Id, notice: Notification) {
        let focused = self.ctx.input(|i| i.focused);
        let quiet = self.store.my_status == "dnd" || self.prefs.quiet.now();
        if !quiet && self.prefs.sound_message && self.prefs.sounds_allowed() {
            self.audio.cue(crate::audio::Cue::Message, self.cue_volume());
        }
        if quiet || !self.prefs.desktop_notifications || self.prefs.streaming_hides(|p| p.streamer_no_notifications) {
            if focused {
                self.toast(line, false);
            }
            return;
        }
        // (In game, the overlay shows it.)
        if self.overlay_message(who, &notice) {
            return;
        }
        crate::tray::notify(notice);
        if self.prefs.taskbar_flashing && !focused {
            crate::tray::flash_taskbar(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pat() -> User {
        serde_json::from_value(json!({ "id": "2", "username": "pat", "global_name": "Pat", "avatar": "a1" })).unwrap()
    }

    #[test]
    fn only_what_an_event_says_counts_as_changed() {
        assert!(profile_change(&pat(), &json!({ "id": "2" })).is_none(), "a partial user");
        assert!(profile_change(&pat(), &json!({ "id": "2", "username": "pat", "global_name": "Pat", "avatar": "a1" })).is_none());
        let (now, changed) = profile_change(&pat(), &json!({ "id": "2", "username": "pat", "global_name": null, "avatar": "a2" })).unwrap();
        assert_eq!(changed, ["display name", "picture"]);
        assert_eq!((now.global_name, now.avatar.as_deref()), (None, Some("a2")));
        assert_eq!(now.username, "pat");
    }

    #[test]
    fn unknown_statuses_read_as_offline() {
        assert_eq!(status_name("dnd"), "Do Not Disturb");
        assert_eq!(status_name("invisible"), "Offline");
    }
}
