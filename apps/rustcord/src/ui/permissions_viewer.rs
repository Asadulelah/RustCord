//! Rencord's PermissionsViewer: what someone may do in a server, or in one
//! of its channels, and which roles or overwrites let them.

use super::{BOTH, PERM_GROUPS, TEXT, VOICE};
use crate::app::RustCord;
use crate::i18n::{tr, trf};
use crate::permission_grants::{self, Grant, Grants};
use crate::style::{bold, medium, Theme};
use crate::ui::guild_menu::{dialog, GuildDialog};
use discord::model::{channel_kind, Id, Role};
use eframe::egui::{self, vec2, Align, Layout, RichText, Sense, Ui};
use rencord::plugins::permissions_viewer as plugin;

impl RustCord {
    pub(in crate::ui) fn views_permissions(&self) -> bool {
        self.rencord.enabled(plugin::ID).is_some()
    }

    /// "View Permissions": `user`'s in `guild`, and in `channel` with a tab
    /// for it (the one it opens on when `on_channel`).
    pub(in crate::ui) fn open_permissions(&mut self, guild: Id, user: Id, channel: Option<Id>, on_channel: bool) {
        self.guild_dialog = Some(GuildDialog::Permissions { guild, user, channel, on_channel });
    }

    /// The open channel, if it's one of `guild`'s.
    pub(in crate::ui) fn permissions_channel(&self, guild: Id) -> Option<Id> {
        self.current_channel.filter(|c| self.store.channels.get(c).is_some_and(|c| c.guild_id == Some(guild) && !self.store.is_hidden(c)))
    }

    pub(in crate::ui) fn permissions_dialog(&mut self, ctx: &egui::Context, g: Id, user: Id, channel: Option<Id>, on_channel: &mut bool) -> bool {
        let t = &self.theme;
        let Some(gs) = self.store.guilds.get(&g) else { return true };
        let lowest_first = self.rencord.enabled(plugin::ID).is_some_and(|e| plugin::lowest_first(&e.settings));
        let roles = if self.store.me_id() == Some(user) {
            self.store.my_roles.get(&g)
        } else {
            // (Someone's profile in the server knows their roles too.)
            let profile = || self.profiles.get(&(user, Some(g)))?.as_ref().ok()?.guild_member.as_ref();
            self.store.members.get(&(g, user)).map(|m| &m.roles).or_else(|| profile().map(|m| &m.roles))
        };
        let known = self.store.me.as_ref().filter(|m| m.id == user).or_else(|| self.store.users.get(&user));
        let name = known.map_or_else(|| user.to_string(), |u| self.store.name_in(Some(g), None, u));
        // A thread's permissions are its channel's.
        let channel = channel.and_then(|c| self.store.channels.get(&c));
        let source = channel.map(|c| c.parent_id.filter(|_| channel_kind::is_thread(c.kind)).and_then(|p| self.store.channels.get(&p)).unwrap_or(c));
        let on = source.filter(|_| *on_channel);
        let grants = permission_grants::of(&gs.guild, user, roles.map_or(&[][..], Vec::as_slice), on.map(|c| c.permission_overwrites.as_slice()));
        // A channel lists its kind's permissions, a category both.
        let scope = match on {
            Some(c) if c.kind == channel_kind::GUILD_CATEGORY => BOTH,
            Some(c) if channel_kind::is_voice(c.kind) => VOICE,
            _ => TEXT,
        };
        let role = |id: Id| gs.guild.roles.iter().find(|r| r.id == id);
        let subtitle = trf("{name} in {server}", &[("name", &name), ("server", &gs.guild.name)]);
        let mut switch_to = None;
        let close = dialog(ctx, t, "Permissions", Some(&subtitle), 560.0, |ui| {
            if let Some(c) = channel {
                ui.horizontal(|ui| {
                    for (label, here) in [(tr("Server").to_string(), false), (self.store.label(c), true)] {
                        if ui.selectable_label(on.is_some() == here, label).clicked() {
                            switch_to = Some(here);
                        }
                    }
                });
                ui.add_space(12.0);
            }
            let say = |ui: &mut Ui, text: &str| {
                ui.add(egui::Label::new(RichText::new(tr(text)).size(14.0).color(t.text_muted)).wrap());
                ui.add_space(6.0);
            };
            if roles.is_none() {
                say(ui, "RustCord doesn't know their roles yet, so this is only what @everyone may do.");
            }
            match &grants {
                Grants::Owner => say(ui, "The server's owner has every permission, in every channel."),
                Grants::Administrator(from) => {
                    say(ui, "Administrator gives every permission, in every channel. It comes from:");
                    ui.horizontal_wrapped(|ui| from.iter().filter_map(|id| role(*id)).for_each(|r| chip(ui, t, r)));
                }
                Grants::Each(each) => {
                    let tall = ui.ctx().screen_rect().height() * 0.6;
                    crate::ui::scroll::vertical().max_height(tall).auto_shrink([false, true]).show(ui, |ui| {
                        for (group, defs) in PERM_GROUPS {
                            let rows: Vec<_> = defs
                                .iter()
                                .filter(|d| on.is_none() || d.scope & scope != 0)
                                .filter_map(|d| each.iter().find(|(bit, _)| *bit == d.bit).map(|(_, from)| (if on.is_some() { d.channel_name } else { d.name }, from)))
                                .collect();
                            if rows.is_empty() {
                                continue;
                            }
                            ui.add_space(12.0);
                            ui.label(bold(tr(group)).size(12.0).color(t.header_secondary));
                            for (permission, from) in rows {
                                grant_row(ui, t, permission, from, lowest_first, &role);
                            }
                        }
                    });
                }
            }
        });
        if let Some(to) = switch_to {
            *on_channel = to;
        }
        close
    }
}

/// A role: its colour's dot and its name.
fn chip(ui: &mut Ui, t: &Theme, r: &Role) {
    let w = ui.painter().layout_no_wrap(r.name.clone(), medium(12.0), t.header_primary).size().x + 26.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
    super::mod_view_page::role_pill(ui, t, rect.min, &r.name, r.color);
}

/// One permission and what grants it: roles, or a channel's overwrites.
fn grant_row<'a>(ui: &mut Ui, t: &Theme, permission: &str, from: &[Grant], lowest_first: bool, role: &impl Fn(Id) -> Option<&'a Role>) {
    ui.add_space(6.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(220.0, 22.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_width(220.0);
            ui.add(egui::Label::new(RichText::new(tr(permission)).size(14.0).color(t.text_normal)).wrap());
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            let mut from = from.to_vec();
            if lowest_first {
                from.reverse();
            }
            for grant in from {
                match grant {
                    Grant::Role(id) => role(id).into_iter().for_each(|r| chip(ui, t, r)),
                    Grant::Overwrite(id) => {
                        let text = role(id).map_or_else(|| tr("Set for them in this channel").to_string(), |r| trf("{role}, set in this channel", &[("role", &r.name)]));
                        ui.label(RichText::new(text).size(12.0).color(t.text_muted));
                    }
                }
            }
        });
    });
}
