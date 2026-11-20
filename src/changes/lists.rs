use rustc_hash::{FxHashMap, FxHashSet};

use super::model::FileKey;
use crate::settings::{SavedChangelist, SavedFile};

/// The lists as kept in the settings; `folders` are the folders of the project's
/// repositories from the project's folder, by repository.
pub fn to_saved(lists: &Changelists, folders: &[String]) -> Vec<SavedChangelist> {
    lists
        .lists()
        .iter()
        .map(|list| SavedChangelist {
            id: list.id,
            name: list.name.clone(),
            active: list.id == lists.active(),
            files: lists
                .files_in(list.id)
                .into_iter()
                .map(|key| SavedFile {
                    repo: folders[key.repo].clone(),
                    path: key.path,
                })
                .collect(),
        })
        .collect()
}

/// The lists kept in the settings, when any were; files of repositories the project no
/// longer has are left out.
pub fn from_saved(saved: &[SavedChangelist], folders: &[String]) -> Option<Changelists> {
    if saved.is_empty() {
        return None;
    }
    let active = saved
        .iter()
        .find(|list| list.active)
        .expect("one kept changelist is active")
        .id;
    let mut files = FxHashMap::default();
    for list in saved {
        for file in &list.files {
            if let Some(repo) = folders.iter().position(|folder| *folder == file.repo) {
                files.insert(FileKey::new(repo, file.path.clone()), list.id);
            }
        }
    }
    let lists = saved
        .iter()
        .map(|list| Changelist {
            id: list.id,
            name: list.name.clone(),
        })
        .collect();
    Some(Changelists::restored(lists, active, files))
}

/// A named list the user sorts changed files into, to commit them apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changelist {
    pub id: u32,
    pub name: String,
}

/// Which changelist each changed file is in. New changes join the active list, which the
/// next commit takes; there is always at least one list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changelists {
    lists: Vec<Changelist>,
    active: u32,
    files: FxHashMap<FileKey, u32>,
}

impl Changelists {
    /// One list named `name`, active.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            lists: vec![Changelist {
                id: 0,
                name: name.into(),
            }],
            active: 0,
            files: FxHashMap::default(),
        }
    }

    /// The lists as they were kept: `lists` in their order, `active` one of them, and the
    /// list of each file.
    pub fn restored(lists: Vec<Changelist>, active: u32, files: FxHashMap<FileKey, u32>) -> Self {
        assert!(
            lists.iter().any(|list| list.id == active),
            "the active changelist {active} is one of the kept lists"
        );
        for (key, list) in &files {
            assert!(
                lists.iter().any(|candidate| candidate.id == *list),
                "{} is kept in changelist {list}, which exists",
                key.path
            );
        }
        Self {
            lists,
            active,
            files,
        }
    }

    pub fn lists(&self) -> &[Changelist] {
        &self.lists
    }

    pub fn active(&self) -> u32 {
        self.active
    }

    pub fn get(&self, id: u32) -> Option<&Changelist> {
        self.lists.iter().find(|list| list.id == id)
    }

    /// The list called `name`, ignoring the spaces around it.
    pub fn named(&self, name: &str) -> Option<&Changelist> {
        let name = name.trim();
        self.lists.iter().find(|list| list.name == name)
    }

    /// A free name for a new list made from `text`, such as the subject of a commit: its
    /// first line with each run of spaces made one, then `-1`, `-2` and so on while a list
    /// has the name.
    pub fn unique_name(&self, text: &str) -> String {
        let base = text
            .lines()
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(!base.is_empty(), "a list is named after some text");
        if self.named(&base).is_none() {
            return base;
        }
        (1..)
            .map(|number| format!("{base}-{number}"))
            .find(|name| self.named(name).is_none())
            .expect("a numbered name is free")
    }

    /// The list file `key` is in; a file no list holds yet joins the active one.
    pub fn list_of(&self, key: &FileKey) -> u32 {
        self.files.get(key).copied().unwrap_or(self.active)
    }

    /// The list of each file a list holds.
    pub fn files(&self) -> &FxHashMap<FileKey, u32> {
        &self.files
    }

    /// The files in list `id`, in order.
    pub fn files_in(&self, id: u32) -> Vec<FileKey> {
        let mut files: Vec<FileKey> = self
            .files
            .iter()
            .filter(|(_, list)| **list == id)
            .map(|(key, _)| key.clone())
            .collect();
        files.sort();
        files
    }

    /// Puts each of the changed files `changed` that no list holds into the active list and
    /// forgets the files that have no changes left, telling whether anything moved.
    pub fn sync(&mut self, changed: &FxHashSet<FileKey>) -> bool {
        let before = self.files.len();
        self.files.retain(|key, _| changed.contains(key));
        let mut moved = self.files.len() != before;
        for key in changed {
            if !self.files.contains_key(key) {
                self.files.insert(key.clone(), self.active);
                moved = true;
            }
        }
        moved
    }

    /// Adds a list named `name` after the others and gives its id.
    pub fn create(&mut self, name: &str) -> u32 {
        assert!(self.named(name).is_none(), "the name {name} is free");
        let id = self
            .lists
            .iter()
            .map(|list| list.id)
            .max()
            .map_or(0, |id| id + 1);
        self.lists.push(Changelist {
            id,
            name: name.trim().to_owned(),
        });
        id
    }

    pub fn rename(&mut self, id: u32, name: &str) {
        assert!(
            self.named(name).is_none_or(|list| list.id == id),
            "the name {name} is free"
        );
        let list = self
            .lists
            .iter_mut()
            .find(|list| list.id == id)
            .expect("the renamed list exists");
        list.name = name.trim().to_owned();
    }

    /// Deletes list `id`, which is not the active one, moving its files to the active list;
    /// gives the files that moved.
    pub fn remove(&mut self, id: u32) -> Vec<FileKey> {
        assert_ne!(id, self.active, "the active list stays");
        let moved = self.files_in(id);
        for key in &moved {
            self.files.insert(key.clone(), self.active);
        }
        self.lists.retain(|list| list.id != id);
        moved
    }

    pub fn set_active(&mut self, id: u32) {
        assert!(self.get(id).is_some(), "the list {id} exists");
        self.active = id;
    }

    /// Moves files `keys` into list `id`.
    pub fn assign(&mut self, keys: &[FileKey], id: u32) {
        assert!(self.get(id).is_some(), "the list {id} exists");
        for key in keys {
            self.files.insert(key.clone(), id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(paths: &[&str]) -> FxHashSet<FileKey> {
        paths.iter().map(|path| FileKey::new(0, *path)).collect()
    }

    #[test]
    fn new_changes_join_the_active_list_and_leave_when_done() {
        let mut lists = Changelists::new("Changes");
        assert!(lists.sync(&keys(&["a.txt", "b.txt"])));
        let feature = lists.create("Feature");
        lists.assign(&[FileKey::new(0, "b.txt")], feature);
        lists.set_active(feature);
        assert!(lists.sync(&keys(&["a.txt", "b.txt", "c.txt"])));
        assert_eq!(lists.list_of(&FileKey::new(0, "a.txt")), 0);
        assert_eq!(
            lists.files_in(feature),
            [FileKey::new(0, "b.txt"), FileKey::new(0, "c.txt")]
        );
        assert!(
            !lists.sync(&keys(&["a.txt", "b.txt", "c.txt"])),
            "nothing moved"
        );
        assert!(lists.sync(&keys(&["a.txt"])));
        assert!(lists.files_in(feature).is_empty(), "committed files leave");
    }

    #[test]
    fn deleting_a_list_moves_its_files_to_the_active_one() {
        let mut lists = Changelists::new("Changes");
        lists.sync(&keys(&["a.txt", "b.txt"]));
        let feature = lists.create(" Feature ");
        assert_eq!(lists.get(feature).unwrap().name, "Feature");
        assert_eq!(lists.named("Feature").map(|list| list.id), Some(feature));
        lists.assign(&[FileKey::new(0, "b.txt")], feature);
        lists.rename(feature, "Login");
        assert_eq!(lists.remove(feature), [FileKey::new(0, "b.txt")]);
        assert_eq!(lists.lists().len(), 1);
        assert_eq!(lists.list_of(&FileKey::new(0, "b.txt")), 0);
        assert_eq!(lists.create("Next"), 1, "ids follow the highest one");
    }

    #[test]
    fn names_made_from_text_are_free() {
        let mut lists = Changelists::new("Changes");
        assert_eq!(
            lists.unique_name("fix:  keep   the exit code\n\nbody"),
            "fix: keep the exit code"
        );
        lists.create("fix: keep the exit code");
        lists.create("fix: keep the exit code-1");
        assert_eq!(
            lists.unique_name("fix: keep the exit code"),
            "fix: keep the exit code-2"
        );
    }
}
