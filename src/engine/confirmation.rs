use crate::model::{Track, album_identity};

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Confirmation {
    pub(super) candidate: String,
    pub(super) consecutive: usize,
    pub(super) counted: String,
    pub(super) album: String,
    pub(super) album_tracks: std::collections::HashSet<String>,
    pub(super) album_recorded: bool,
    pub(super) pending_album: String,
    pub(super) pending_tracks: std::collections::HashSet<String>,
}
impl Confirmation {
    pub(super) fn side_flip_target(&self, last: Option<&Track>) -> Option<String> {
        last.filter(|t| self.counted == t.identity())
            .and_then(crate::discogs::side_flip_target)
    }

    pub(super) fn ready_for_display(&self, t: &Track, last: Option<&Track>, min: usize) -> bool {
        let id = t.identity();
        last.is_some_and(|previous| previous.identity() == id)
            || min <= 1
            || (self.candidate == id && self.consecutive + 1 >= min)
    }

    pub(super) fn observe(&mut self, t: &Track, min: usize) -> (bool, bool) {
        let id = t.identity();
        if self.candidate == id {
            self.consecutive += 1
        } else {
            self.candidate = id.clone();
            self.consecutive = 1
        };
        let count = self.consecutive >= min && self.counted != id;
        let album = t
            .album
            .as_deref()
            .map(|a| album_identity(&t.artist, a))
            .unwrap_or_default();
        let mut new_album = false;
        if count {
            self.counted = id.clone();
            if !album.is_empty() {
                if self.album.is_empty() {
                    self.album = album.clone();
                }
                if self.album == album {
                    self.pending_album.clear();
                    self.pending_tracks.clear();
                    self.album_tracks.insert(id);
                    // Two DISTINCT, confirmed tracks: one session, regardless
                    // of differences in explicit remaster/edition suffixes.
                    if self.album_tracks.len() >= 2 && !self.album_recorded {
                        self.album_recorded = true;
                        new_album = true;
                    }
                } else {
                    // A single confirmed but unrelated album match must not
                    // end an ongoing session (and permit duplicate counting).
                    // Switch only after two confirmed tracks on the new album.
                    if self.pending_album != album {
                        self.pending_album = album.clone();
                        self.pending_tracks.clear();
                    }
                    self.pending_tracks.insert(id);
                    if self.pending_tracks.len() >= 2 {
                        self.album = album;
                        self.album_tracks = std::mem::take(&mut self.pending_tracks);
                        self.pending_album.clear();
                        self.album_recorded = true;
                        new_album = true;
                    }
                }
            }
        };
        (count, new_album)
    }
    pub(super) fn failure(&mut self) {
        self.candidate.clear();
        self.consecutive = 0;
    }
}
