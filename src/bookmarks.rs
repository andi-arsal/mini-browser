//! Bookmark, disimpan di `bookmarks.json`.

use serde::{Deserialize, Serialize};

use crate::settings;

const FILE: &str = "bookmarks.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
}

/// Perubahan baru tersimpan setelah `save` dipanggil.
#[derive(Default)]
pub struct Bookmarks {
    items: Vec<Bookmark>,
}

impl Bookmarks {
    pub fn load() -> Self {
        Bookmarks {
            items: settings::load_json(FILE),
        }
    }

    pub fn save(&self) {
        settings::save_json(FILE, &self.items);
    }

    /// Menurut urutan ditambahkan.
    pub fn items(&self) -> &[Bookmark] {
        &self.items
    }

    pub fn contains(&self, url: &str) -> bool {
        self.items.iter().any(|item| item.url == url)
    }

    /// Menambahkan alamat ini, atau menghapusnya jika sudah ada.
    pub fn toggle(&mut self, url: &str, title: &str) {
        if self.contains(url) {
            self.remove(url);
        } else {
            let title = if title.is_empty() { url } else { title };
            self.items.push(Bookmark {
                url: url.into(),
                title: title.into(),
            });
        }
    }

    pub fn remove(&mut self, url: &str) {
        self.items.retain(|item| item.url != url);
    }

    pub fn rename(&mut self, url: &str, title: &str) {
        for item in self.items.iter_mut().filter(|item| item.url == url) {
            item.title = title.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_menambah_lalu_menghapus() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.toggle("https://servo.org/", "");
        assert_eq!(bookmarks.items()[0].title, "https://servo.org/");
        bookmarks.rename("https://servo.org/", "Servo");
        assert_eq!(bookmarks.items()[0].title, "Servo");
        bookmarks.toggle("https://servo.org/", "lain");
        assert!(bookmarks.items().is_empty());
    }
}
