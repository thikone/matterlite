// SPDX-License-Identifier: AGPL-3.0-only

//! The Search tab's server-wide message search (M7 step 4): the query, its pages of posts,
//! the words the server matched in each, and where the search stands.

use std::collections::HashMap;
use std::sync::Arc;

use mm_model::{ChannelId, FileInfo, PostId, PostList, TeamId};

use crate::delta::StoreDelta;
use crate::store::Store;

/// The results of the current search (`posts/search`), newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub terms: String,
    /// The team searched; `None` searches all my teams.
    pub team: Option<TeamId>,
    pub posts: Vec<PostId>,
    /// The words the server matched in each post (`matches`), for highlighting.
    pub matches: HashMap<PostId, Vec<String>>,
    /// Names of chats in the results that I'm not a member of (public channels), as the
    /// server gave them.
    pub chat_names: HashMap<ChannelId, String>,
    /// Pages loaded so far.
    pub pages: u32,
    /// A page came back short: there is nothing more. (The webapp waits for an empty page,
    /// which its infinite scroll hides; a "More results" link would show for nothing.)
    pub end: bool,
    /// A page is being fetched.
    pub loading: bool,
    /// Why the last page failed.
    pub error: Option<String>,
}

/// The Search tab's file search (`files/search`), newest first: the same terms and team as
/// the message search, with the file type filter's `ext:` terms added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileSearchResults {
    /// The terms sent (with the `ext:` filter).
    pub terms: String,
    pub team: Option<TeamId>,
    pub files: Vec<FileInfo>,
    pub pages: u32,
    pub end: bool,
    pub loading: bool,
    pub error: Option<String>,
}

impl FileSearchResults {
    pub fn is_for(&self, terms: &str, team: Option<&TeamId>) -> bool {
        self.terms == terms && self.team.as_ref() == team
    }
}

impl SearchResults {
    pub fn is_for(&self, terms: &str, team: Option<&TeamId>) -> bool {
        self.terms == terms && self.team.as_ref() == team
    }
}

impl Store {
    /// Starts a search (`page` 0) or asks for its next page: marks it loading. A new query
    /// or team drops the old results.
    pub fn start_search(&mut self, terms: &str, team: Option<&TeamId>) -> Vec<StoreDelta> {
        match &mut self.search {
            Some(search) if search.is_for(terms, team) => {
                search.loading = true;
                search.error = None;
            }
            _ => {
                self.search = Some(SearchResults {
                    terms: terms.to_owned(),
                    team: team.cloned(),
                    loading: true,
                    ..SearchResults::default()
                });
            }
        }
        vec![StoreDelta::SearchChanged]
    }

    /// A page of the search's results (asked for `per_page` posts), or why it failed. Answers
    /// for a search that was replaced meanwhile are dropped. The posts are stored (newer
    /// copies winning).
    pub fn set_search_page(
        &mut self,
        terms: &str,
        team: Option<&TeamId>,
        page: u32,
        per_page: u32,
        result: Result<PostList, String>,
    ) -> Vec<StoreDelta> {
        let Some(search) = self
            .search
            .as_mut()
            .filter(|search| search.is_for(terms, team))
        else {
            return Vec::new();
        };
        search.loading = false;
        let list = match result {
            Ok(list) => list,
            Err(error) => {
                search.error = Some(error);
                return vec![StoreDelta::SearchChanged];
            }
        };
        if page == 0 {
            search.posts.clear();
            search.matches.clear();
        }
        search.pages = page + 1;
        search.end = list.order.len() < per_page as usize;
        for post in list.ordered() {
            if !search.posts.contains(&post.id) {
                search.posts.push(post.id.clone());
            }
        }
        search.matches.extend(list.matches.clone());
        let mut changed = Vec::new();
        for post in list.ordered() {
            if self
                .posts
                .get(&post.id)
                .is_none_or(|old| old.update_at < post.update_at)
            {
                self.posts.insert(post.id.clone(), Arc::new(post.clone()));
                // Posts of chats I'm not in (public channels) stay in memory: reporting them
                // would write them into the cache, among my chats.
                if self.channels.contains_key(&post.channel_id) {
                    changed.push(post.id.clone());
                }
            }
        }
        let mut deltas = vec![StoreDelta::SearchChanged];
        if !changed.is_empty() {
            deltas.insert(0, StoreDelta::PostsChanged(changed));
        }
        deltas
    }

    /// Names of result chats the store doesn't know (I'm not a member).
    pub fn set_search_chat_names(&mut self, names: HashMap<ChannelId, String>) -> Vec<StoreDelta> {
        match &mut self.search {
            Some(search) if !names.is_empty() => {
                search.chat_names.extend(names);
                vec![StoreDelta::SearchChanged]
            }
            _ => Vec::new(),
        }
    }

    /// Starts the file search or asks for its next page, as `start_search`.
    pub fn start_file_search(&mut self, terms: &str, team: Option<&TeamId>) -> Vec<StoreDelta> {
        match &mut self.file_search {
            Some(search) if search.is_for(terms, team) => {
                search.loading = true;
                search.error = None;
            }
            _ => {
                self.file_search = Some(FileSearchResults {
                    terms: terms.to_owned(),
                    team: team.cloned(),
                    loading: true,
                    ..FileSearchResults::default()
                });
            }
        }
        vec![StoreDelta::SearchChanged]
    }

    /// A page of the file search (deleted files left out), as `set_search_page`.
    pub fn set_file_search_page(
        &mut self,
        terms: &str,
        team: Option<&TeamId>,
        page: u32,
        per_page: u32,
        result: Result<Vec<FileInfo>, String>,
    ) -> Vec<StoreDelta> {
        let Some(search) = self
            .file_search
            .as_mut()
            .filter(|search| search.is_for(terms, team))
        else {
            return Vec::new();
        };
        search.loading = false;
        let found = match result {
            Ok(found) => found,
            Err(error) => {
                search.error = Some(error);
                return vec![StoreDelta::SearchChanged];
            }
        };
        if page == 0 {
            search.files.clear();
        }
        search.pages = page + 1;
        search.end = found.len() < per_page as usize;
        for file in found {
            if file.delete_at == 0 && !search.files.iter().any(|known| known.id == file.id) {
                search.files.push(file);
            }
        }
        vec![StoreDelta::SearchChanged]
    }

    /// Forgets the searches (the query was cleared).
    pub fn clear_search(&mut self) -> Vec<StoreDelta> {
        let had = self.search.take().is_some() | self.file_search.take().is_some();
        if had {
            vec![StoreDelta::SearchChanged]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
