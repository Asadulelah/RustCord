//! What someone may do in a server or one of its channels, and what lets
//! them (Rencord's PermissionsViewer): Discord's calculation, step by step.

use discord::model::{permissions, Guild, Id, PermissionOverwrite, Role};

/// What gives someone a permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant {
    /// One of their roles (@everyone's id is the server's).
    Role(Id),
    /// A channel overwrite: for one of their roles, @everyone (the server's
    /// id) or them by name.
    Overwrite(Id),
}

/// Someone's permissions and where each comes from.
#[derive(Debug, PartialEq, Eq)]
pub enum Grants {
    /// The server's owner: every permission.
    Owner,
    /// Administrator, from these roles (highest first): every permission, in every channel.
    Administrator(Vec<Id>),
    /// Each permission they hold, lowest bit first, with what grants it
    /// (roles highest first).
    Each(Vec<(u64, Vec<Grant>)>),
}

/// `base` with a channel's overwrites applied: @everyone's, then those of
/// `roles` together (allows win), then `user`'s own.
fn overwritten(base: u64, overwrites: &[PermissionOverwrite], everyone: Id, roles: &[Id], user: Id) -> u64 {
    let mut perms = base;
    if let Some(o) = overwrites.iter().find(|o| o.id == everyone && !o.is_member()) {
        perms = (perms & !o.deny_bits()) | o.allow_bits();
    }
    let (mut allow, mut deny) = (0, 0);
    for o in overwrites.iter().filter(|o| !o.is_member() && o.id != everyone && roles.contains(&o.id)) {
        allow |= o.allow_bits();
        deny |= o.deny_bits();
    }
    perms = (perms & !deny) | allow;
    if let Some(o) = overwrites.iter().find(|o| o.is_member() && o.id == user) {
        perms = (perms & !o.deny_bits()) | o.allow_bits();
    }
    perms
}

/// What `user`, holding `roles`, may do in `guild` and why, with a channel's
/// overwrites when `channel` gives them.
pub fn of(guild: &Guild, user: Id, roles: &[Id], channel: Option<&[PermissionOverwrite]>) -> Grants {
    if guild.owner_id == Some(user) {
        return Grants::Owner;
    }
    let mut held: Vec<&Role> = guild.roles.iter().filter(|r| r.id == guild.id || roles.contains(&r.id)).collect();
    held.sort_by_key(|r| (std::cmp::Reverse(r.position), r.id));
    let admin: Vec<Id> = held.iter().filter(|r| r.permission_bits() & permissions::ADMINISTRATOR != 0).map(|r| r.id).collect();
    if !admin.is_empty() {
        return Grants::Administrator(admin);
    }
    let base = held.iter().fold(0, |p, r| p | r.permission_bits());
    let overwrites = channel.unwrap_or_default();
    let perms = overwritten(base, overwrites, guild.id, roles, user);
    // The overwrites of `ids` allowing `bit`.
    let allowing = |bit: u64, ids: &[Id]| -> Vec<Grant> {
        ids.iter().filter(|id| overwrites.iter().any(|o| o.id == **id && o.allow_bits() & bit != 0 && o.is_member() == (**id == user))).map(|id| Grant::Overwrite(*id)).collect()
    };
    let own_roles: Vec<Id> = held.iter().map(|r| r.id).filter(|id| *id != guild.id).collect();
    let each = (0..64).map(|i| 1u64 << i).filter(|bit| perms & bit != 0).map(|bit| {
        // The last step that let it through is what grants it.
        let from = [&[user][..], &own_roles, &[guild.id]].into_iter().map(|ids| allowing(bit, ids)).find(|from| !from.is_empty());
        (bit, from.unwrap_or_else(|| held.iter().filter(|r| r.permission_bits() & bit != 0).map(|r| Grant::Role(r.id)).collect()))
    });
    Grants::Each(each.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use discord::model::permissions::{ADMINISTRATOR, ATTACH_FILES, SEND_MESSAGES, VIEW_CHANNEL};
    use serde_json::json;

    fn guild() -> Guild {
        serde_json::from_value(json!({
            "id": "500", "name": "g", "owner_id": "1",
            "roles": [
                { "id": "500", "name": "@everyone", "permissions": (VIEW_CHANNEL | SEND_MESSAGES).to_string(), "position": 0 },
                { "id": "600", "name": "Helpers", "permissions": (SEND_MESSAGES | ATTACH_FILES).to_string(), "position": 1 },
                { "id": "601", "name": "Mods", "permissions": ATTACH_FILES.to_string(), "position": 2 },
                { "id": "602", "name": "Admin", "permissions": ADMINISTRATOR.to_string(), "position": 3 },
            ],
        }))
        .unwrap()
    }

    #[test]
    fn a_servers_permissions_come_from_roles() {
        let role = |id| Grant::Role(Id(id));
        assert_eq!(of(&guild(), Id(1), &[], None), Grants::Owner);
        assert_eq!(of(&guild(), Id(2), &[Id(602), Id(600)], None), Grants::Administrator(vec![Id(602)]));
        let expected = vec![(VIEW_CHANNEL, vec![role(500)]), (SEND_MESSAGES, vec![role(600), role(500)]), (ATTACH_FILES, vec![role(601), role(600)])];
        assert_eq!(of(&guild(), Id(2), &[Id(600), Id(601)], None), Grants::Each(expected));
    }

    #[test]
    fn in_a_channel_the_last_overwrite_counts() {
        // @everyone can't send, Helpers may again, and member 2 alone may attach files.
        let overwrites: Vec<PermissionOverwrite> = serde_json::from_value(json!([
            { "id": "500", "type": 0, "allow": "0", "deny": (SEND_MESSAGES | ATTACH_FILES).to_string() },
            { "id": "600", "type": 0, "allow": SEND_MESSAGES.to_string(), "deny": "0" },
            { "id": "2", "type": 1, "allow": ATTACH_FILES.to_string(), "deny": "0" },
        ]))
        .unwrap();
        let view = (VIEW_CHANNEL, vec![Grant::Role(Id(500))]);
        let expected = vec![view.clone(), (SEND_MESSAGES, vec![Grant::Overwrite(Id(600))]), (ATTACH_FILES, vec![Grant::Overwrite(Id(2))])];
        assert_eq!(of(&guild(), Id(2), &[Id(600)], Some(&overwrites)), Grants::Each(expected));
        assert_eq!(of(&guild(), Id(3), &[], Some(&overwrites)), Grants::Each(vec![view]));
    }
}
