//! Bookmarks. In-memory in Milestone 1; SQLite persistence is Phase 3.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub id: u64,
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct BookmarkStore {
    bookmarks: Vec<Bookmark>,
    next_id: u64,
}

impl BookmarkStore {
    pub fn new() -> Self {
        BookmarkStore {
            bookmarks: Vec::new(),
            next_id: 1,
        }
    }

    /// Add a bookmark; returns its id. Adding the same URL twice returns
    /// the existing id instead of duplicating it.
    pub fn add(&mut self, url: &str, title: &str) -> u64 {
        if let Some(existing) = self.find_by_url(url) {
            return existing.id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.bookmarks.push(Bookmark {
            id,
            url: url.to_string(),
            title: title.to_string(),
        });
        id
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|b| b.id != id);
        self.bookmarks.len() != before
    }

    pub fn list(&self) -> &[Bookmark] {
        &self.bookmarks
    }

    pub fn find_by_url(&self, url: &str) -> Option<&Bookmark> {
        self.bookmarks.iter().find(|b| b.url == url)
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.find_by_url(url).is_some()
    }

    pub fn len(&self) -> usize {
        self.bookmarks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bookmarks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_dedupes_and_removes() {
        let mut store = BookmarkStore::new();
        let id = store.add("https://example.com", "Example");
        assert_eq!(store.add("https://example.com", "Example"), id);
        assert_eq!(store.len(), 1);
        assert!(store.is_bookmarked("https://example.com"));
        assert!(store.remove(id));
        assert!(store.is_empty());
    }
}
