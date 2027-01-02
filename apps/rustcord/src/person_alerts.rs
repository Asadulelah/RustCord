//! Notices about people you picked: NotifyUserChanges (their status and
//! voice channel) and Stalker (their messages, typing and profile). Both only
//! look at events Discord sends anyway: nothing is asked for or kept.

use crate::app::RustCord;
use crate::i18n::{tr, trf};
use crate::tray::{Notification, NotificationTarget};
use discord::model::{channel_kind, Id, Message, User};
use rencord::plugins::{notify_user_changes as changes, stalker};
use rencord::SettingValue;
use serde::Deserialize;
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
    /// Them as the event has them, for someone RustCord doesn't know yet.
    person: Option<User>,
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

/// Who the event `name` is about. A server that isn't open tells who joined
/// and left its voice channels in one event.
fn about(name: &str, d: &Value) -> Vec<Id> {
    let one = match name {
        "PRESENCE_UPDATE" | "GUILD_MEMBER_UPDATE" | "RELATIONSHIP_UPDATE" => &d["user"]["id"],
        "MESSAGE_CREATE" => &d["author"]["id"],
        "VOICE_STATE_UPDATE" | "TYPING_START" => &d["user_id"],
        "PASSIVE_UPDATE_V2" => {
            let list = |key: &str| d[key].as_array().into_iter().flatten();
            let mut users: Vec<Id> = list("updated_voice_states").map(|v| &v["user_id"]).chain(list("removed_voice_states")).filter_map(Id::from_value).collect();
            users.sort();
            users.dedup();
            return users;
        }
        // (Statuses come with the member list too, often before their own event.)
        "GUILD_MEMBER_LIST_UPDATE" => {
            let ops = d["ops"].as_array().into_iter().flatten();
            let items = ops.flat_map(|op| op["items"].as_array().into_iter().flatten().chain([&op["item"]]));
            let mut users: Vec<Id> = items.filter_map(|i| Id::from_value(&i["member"]["user"]["id"])).collect();
            users.sort();
            users.dedup();
            return users;
        }
        _ => return Vec::new(),
    };
    Id::from_value(one).into_iter().collect()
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

    /// Before the event `name` is applied: the people picked it is about.
    pub(crate) fn people_before(&self, name: &str, d: &Value) -> Vec<Before> {
        about(name, d).into_iter().filter_map(|user| self.person_before(name, user, d)).collect()
    }

    fn person_before(&self, name: &str, user: Id, d: &Value) -> Option<Before> {
        let (notify, stalk) = (self.watches(Watch::Changes, user), self.watches(Watch::Stalk, user));
        if !(notify || stalk) || Some(user) == self.store.me_id() {
            return None;
        }
        let wants = |plugin: &str, setting: &str| self.rencord.enabled(plugin).is_some_and(|p| p.settings.bool(setting));
        // (Someone offline has no status in the store. Of a friend that says
        // it; of anyone else only once they were seen to go.)
        let known = self.store.presences.get(&user).is_some() || self.store.seen_offline.contains(&user) || self.store.relationships.get(&user).is_some_and(|r| r.kind == 1);
        let status = (notify && known && wants(changes::ID, "notifyStatus")).then(|| self.store.status_of(user).to_string());
        // The channel in front of you shows it already.
        let focused = self.ctx.input(|i| i.focused);
        let elsewhere = Id::from_value(&d["channel_id"]).filter(|c| !focused || self.current_channel != Some(*c));
        let typing = elsewhere.filter(|c| {
            let already = self.store.typing.get(c).is_some_and(|l| l.iter().any(|t| t.user == user && t.since.elapsed() < TYPING_FOR));
            name == "TYPING_START" && stalk && !already && wants(stalker::ID, "trackStartedTyping")
        });
        let message = elsewhere.filter(|_| name == "MESSAGE_CREATE" && stalk && wants(stalker::ID, "trackSentMessage")).and_then(|_| self.sent_notice(d));
        let profile = (stalk && wants(stalker::ID, "trackUserProfileChanges")).then(|| profile_change(self.store.users.get(&user)?, if name == "MESSAGE_CREATE" { &d["author"] } else { &d["user"] })).flatten();
        let person = [&d["member"]["user"], &d["author"], &d["user"]].into_iter().filter_map(|u| User::deserialize(u).ok()).find(|u| u.id == user && !u.username.is_empty());
        Some(Before { user, person, status, voice: self.seen_voice(user).filter(|_| notify), typing, message, profile })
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
        // (Told even without a name: they were picked.)
        let unnamed = || User { id: user, username: tr("Someone").into(), ..Default::default() };
        let person = self.store.users.get(&user).cloned().or(before.person).unwrap_or_else(unnamed);
        let name = self.store.name_in(None, None, &person);
        let now = self.store.status_of(user).to_string();
        if before.status.is_some() && now == "offline" {
            self.store.seen_offline.insert(user);
        } else {
            self.store.seen_offline.remove(&user);
        }
        if before.status.is_some_and(|was| was != now) {
            notices.push((trf("{name} is now {status}.", &[("name", &name), ("status", &tr(status_name(&now)))]), None));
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
            self.audio.message(false, self.cue_volume(crate::audio::Cue::Message));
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
    fn an_event_tells_who_it_is_about() {
        assert_eq!(about("PRESENCE_UPDATE", &json!({ "user": { "id": "2" } })), [Id(2)]);
        assert_eq!(about("MESSAGE_CREATE", &json!({ "author": { "id": "3" } })), [Id(3)]);
        assert_eq!(about("VOICE_STATE_UPDATE", &json!({ "user_id": "4", "channel_id": null })), [Id(4)]);
        let closed_server = json!({ "guild_id": "1", "updated_voice_states": [{ "user_id": "6", "channel_id": "9" }], "removed_voice_states": ["5"] });
        assert_eq!(about("PASSIVE_UPDATE_V2", &closed_server), [Id(5), Id(6)]);
        let item = json!({ "member": { "user": { "id": "8" } } });
        let list = json!({ "ops": [{ "op": "SYNC", "items": [{ "group": { "id": "online" } }, item] }, { "op": "UPDATE", "item": item }] });
        assert_eq!(about("GUILD_MEMBER_LIST_UPDATE", &list), [Id(8)]);
        assert!(about("MESSAGE_DELETE", &json!({ "id": "7" })).is_empty());
    }

    #[test]
    fn unknown_statuses_read_as_offline() {
        assert_eq!(status_name("dnd"), "Do Not Disturb");
        assert_eq!(status_name("invisible"), "Offline");
    }
}
