//! A conversation as Markdown, to keep, copy or share, and a new session
//! carried on from a shared copy: titan-core's `export`, as Titan GPUI's
//! Export, Copy, Share and Continue from a Shared Copy use it. Neovim does
//! the saving: the text comes back to it, and it opens it in a buffer.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use serde_json::{Value, json};
use titan_core::export;

use crate::host::Host;

impl Host {
    /// The session's whole conversation (its transcript when Claude kept
    /// one, else what the feed holds), as Markdown; `shared`: cleaned to
    /// give someone else; `pictures`: with its pictures as images, for a
    /// reader here. Made off the main loop, answered on `reply`.
    pub fn export(&self, key: &str, shared: bool, pictures: bool, reply: Sender<Value>) {
        let Some(h) = self.sessions.iter().find(|h| h.key == key) else {
            let _ = reply.send(json!({ "type": "error", "error": "There is no such session." }));
            return;
        };
        let s = &h.session;
        let title = s.title.clone().unwrap_or_else(|| s.display_name());
        let folder = s.cwd.as_ref().map(|c| c.to_string_lossy().into_owned());
        let transcript = s.conversation_id().zip(s.cwd.as_deref()).and_then(|(id, cwd)| titan_core::transcript::find(id, cwd, &s.home));
        let (items, id) = (s.items.clone(), s.conversation_id().map(String::from));
        std::thread::spawn(move || {
            let items = transcript.map(|t| titan_core::transcript::replay(&t, usize::MAX, None)).filter(|i| !i.is_empty()).unwrap_or(items);
            let v = if shared {
                let user = std::env::var("USER").unwrap_or_default();
                let made = export::shared(&items, Some(&title), folder.as_deref(), &user);
                json!({ "type": "export", "shared": true, "title": title, "text": made.text, "hidden": made.hidden })
            } else {
                let text = if pictures {
                    export::markdown_with_pictures(&items, Some(&title), folder.as_deref(), id.as_deref())
                } else {
                    export::markdown(&items, Some(&title), folder.as_deref(), id.as_deref())
                };
                json!({ "type": "export", "shared": false, "title": title, "folder": folder, "text": text })
            };
            let _ = reply.send(v);
        });
    }

    /// A new session in `cwd` carrying on from a shared copy at `path`: the
    /// copy kept in titand's own folder, and the message that mentions it
    /// handed back to go in the prompt, unsent, since someone else wrote it.
    pub fn continue_shared(&mut self, path: &Path, cwd: PathBuf) -> Result<(String, String), String> {
        let (file, title) = export::import_shared(path)?;
        let key = self.create(cwd, Some(title), None);
        Ok((key, export::continue_message(&file)))
    }
}
