//! MessageLogger's pictures: with "Save pictures of deleted messages" on, a
//! deleted message's pictures are fetched once more, while Discord still has
//! them, and kept beside RustCord's other cached data. Each is named after its
//! message; one whose message left the log goes too.

use crate::app::RustCord;
use discord::model::{Id, Message};
use rencord::plugins::MessageLogger;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// The biggest picture kept.
const BIGGEST: usize = 25 << 20;
/// What an account's pictures may take together; the oldest go first.
const ROOM: u64 = 300 << 20;

fn folder(account: Id) -> Option<PathBuf> {
    Some(crate::paths::cache_dir()?.join("message-log").join(account.to_string()))
}

/// The message a saved picture is of: "<message>-<attachment>.png".
fn message_of(path: &Path) -> Option<Id> {
    path.file_stem()?.to_str()?.split_once('-')?.0.parse().ok().map(Id)
}

/// The account's saved pictures by message, oldest first.
pub(crate) fn list(account: Id) -> BTreeMap<Id, Vec<PathBuf>> {
    let mut out: BTreeMap<Id, Vec<PathBuf>> = BTreeMap::new();
    for path in folder(account).and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten().map(|e| e.path()) {
        if let Some(id) = message_of(&path) {
            out.entry(id).or_default().push(path);
        }
    }
    out
}

/// What has to go: pictures of messages not in `logged`, then the oldest
/// until the rest takes `room`.
fn to_drop(pictures: &[(Id, u64)], logged: &HashSet<Id>, room: u64) -> HashSet<Id> {
    let mut gone: HashSet<Id> = pictures.iter().map(|(id, _)| *id).filter(|id| !logged.contains(id)).collect();
    let mut left: u64 = pictures.iter().filter(|(id, _)| logged.contains(id)).map(|(_, size)| size).sum();
    for (id, size) in pictures.iter().filter(|(id, _)| logged.contains(id)) {
        if left <= room {
            break;
        }
        gone.insert(*id);
        left -= size;
    }
    gone
}

fn tidy(account: Id, logged: &HashSet<Id>) {
    let files = list(account);
    let size = |paths: &[PathBuf]| paths.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum::<u64>();
    let sizes: Vec<(Id, u64)> = files.iter().map(|(id, paths)| (*id, size(paths))).collect();
    for path in to_drop(&sizes, logged, ROOM).iter().filter_map(|id| files.get(id)).flatten() {
        if let Err(e) = std::fs::remove_file(path) {
            log::warn!("message log: couldn't remove a saved picture: {e}");
        }
    }
}

/// The first of `urls` that still has the picture, with the extension of what
/// it really is (never the link's own).
async fn fetch(urls: &[String]) -> Option<(Vec<u8>, &'static str)> {
    'urls: for url in urls.iter().filter(|u| u.starts_with("https://")) {
        // (Errors without the address: attachment links are signed.)
        let mut response = match reqwest::get(url).await.and_then(|r| r.error_for_status()) {
            Ok(r) => r,
            Err(e) => {
                log::info!("message log: a picture is gone: {}", e.without_url());
                continue;
            }
        };
        let mut bytes = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(piece)) if bytes.len() + piece.len() <= BIGGEST => bytes.extend_from_slice(&piece),
                Ok(None) => break,
                // Too big, or cut off on the way.
                _ => continue 'urls,
            }
        }
        let kind = match image::guess_format(&bytes) {
            Ok(image::ImageFormat::Png) => "png",
            Ok(image::ImageFormat::Jpeg) => "jpg",
            Ok(image::ImageFormat::Gif) => "gif",
            Ok(image::ImageFormat::WebP) => "webp",
            _ => continue,
        };
        return Some((bytes, kind));
    }
    None
}

impl RustCord {
    /// The messages in the account's log.
    fn logged_messages(&self, account: Id) -> HashSet<Id> {
        let Some(entry) = self.rencord.enabled("MessageLogger") else { return HashSet::new() };
        let plugin: &dyn std::any::Any = &*entry.plugin;
        plugin.downcast_ref::<MessageLogger>().map(|log| log.records(account, &entry.settings).map(|r| r.message).collect()).unwrap_or_default()
    }

    /// `m` was deleted and MessageLogger keeps it: save its pictures, if that's on.
    pub(crate) fn save_pictures(&self, m: &Message) {
        let Some(account) = self.store.me_id().filter(|_| !self.demo) else { return };
        let logged = self.logged_messages(account);
        if !self.rencord.enabled("MessageLogger").is_some_and(|p| p.settings.bool("saveImages")) || !logged.contains(&m.id) {
            return;
        }
        let pictures: Vec<(Id, Vec<String>)> = m
            .attachments
            .iter()
            .filter(|a| a.content_type.as_deref().is_some_and(|t| t.starts_with("image/")) && a.size <= BIGGEST as u64)
            .map(|a| (a.id, vec![a.url.clone(), a.proxy_url.clone()]))
            .collect();
        let (Some(dir), false, message) = (folder(account), pictures.is_empty(), m.id) else { return };
        let _ = std::thread::Builder::new().name("rustcord-log-pictures".into()).spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            for (attachment, urls) in pictures {
                let Some((bytes, kind)) = rt.block_on(fetch(&urls)) else { continue };
                let path = dir.join(format!("{message}-{attachment}.{kind}"));
                if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(path, bytes)) {
                    log::warn!("message log: couldn't save a picture: {e}");
                }
            }
            // (Only down to the room there is: a picture another thread has just
            // saved is of a message this one doesn't know to be in the log.)
            tidy(account, &list(account).into_keys().collect());
        });
    }

    /// Entries left the log: their pictures go.
    pub(crate) fn tidy_pictures(&self) {
        if let Some(account) = self.store.me_id().filter(|_| !self.demo) {
            tidy(account, &self.logged_messages(account));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_go_with_their_entry_and_the_oldest_when_full() {
        let logged: HashSet<Id> = [Id(2), Id(3), Id(4)].into();
        let sizes = [(Id(1), 50), (Id(2), 60), (Id(3), 60), (Id(4), 60)];
        assert_eq!(to_drop(&sizes, &logged, 1000), HashSet::from([Id(1)]));
        assert_eq!(to_drop(&sizes, &logged, 130), HashSet::from([Id(1), Id(2)]));
        assert_eq!(to_drop(&sizes, &logged, 0), HashSet::from([Id(1), Id(2), Id(3), Id(4)]));
    }

    #[test]
    fn a_picture_names_its_message() {
        assert_eq!(message_of(Path::new("log/12-34.png")), Some(Id(12)));
        assert_eq!(message_of(Path::new("log/notes.txt")), None);
    }
}
