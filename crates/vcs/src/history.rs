use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result};
use bstr::ByteSlice;
use gix::ObjectId;
use gix::objs::Find as _;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::Repo;
use crate::graph::Dag;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Person {
    pub name: String,
    pub email: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// Referenced by a loaded commit but not read yet.
    Pending,
    /// Parents and commit time are known, the rest is still to be read.
    Linked,
    Loaded,
    /// Not in the object database, as at the edge of a shallow clone.
    Missing,
}

/// Details of one commit read by a worker thread, with names local to the worker.
struct Details {
    index: u32,
    author: u32,
    committer: u32,
    author_time: i64,
    subject: (u32, u32),
}

#[derive(Default)]
struct DetailsBatch {
    details: Vec<Details>,
    people: Vec<Person>,
    lookup: FxHashMap<Person, u32>,
    subjects: String,
}

impl DetailsBatch {
    fn person(&mut self, name: &[u8], email: &[u8]) -> u32 {
        let person = Person {
            name: name.trim().to_str_lossy().into_owned(),
            email: email.trim().to_str_lossy().into_owned(),
        };
        if let Some(index) = self.lookup.get(&person) {
            return *index;
        }
        let index = self.people.len() as u32;
        self.people.push(person.clone());
        self.lookup.insert(person, index);
        index
    }
}

/// Every commit read from one repository, stored compactly by dense index. Commits are only
/// ever added, so a store can be extended after new commits appear.
#[derive(Clone, Default)]
pub struct CommitStore {
    ids: Vec<ObjectId>,
    lookup: FxHashMap<ObjectId, u32>,
    slots: Vec<Slot>,
    parents: Vec<SmallVec<[u32; 2]>>,
    commit_time: Vec<i64>,
    author_time: Vec<i64>,
    author: Vec<u32>,
    committer: Vec<u32>,
    subject_spans: Vec<(u32, u32)>,
    subjects: String,
    people: Vec<Person>,
    people_lookup: FxHashMap<Person, u32>,
}

/// A commit as shown in a list of history.
#[derive(Clone, Copy, Debug)]
pub struct CommitRow<'a> {
    pub id: ObjectId,
    pub subject: &'a str,
    pub author: &'a Person,
    pub committer: &'a Person,
    pub author_time: i64,
    pub commit_time: i64,
    pub parents: &'a [u32],
}

impl CommitStore {
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn index_of(&self, id: &ObjectId) -> Option<u32> {
        self.lookup
            .get(id)
            .copied()
            .filter(|index| matches!(self.slots[*index as usize], Slot::Loaded | Slot::Linked))
    }

    pub fn id(&self, index: u32) -> ObjectId {
        self.ids[index as usize]
    }

    pub fn is_loaded(&self, index: u32) -> bool {
        self.slots[index as usize] == Slot::Loaded
    }

    pub fn row(&self, index: u32) -> CommitRow<'_> {
        let index = index as usize;
        debug_assert_eq!(self.slots[index], Slot::Loaded);
        let (start, len) = self.subject_spans[index];
        CommitRow {
            id: self.ids[index],
            subject: &self.subjects[start as usize..(start + len) as usize],
            author: &self.people[self.author[index] as usize],
            committer: &self.people[self.committer[index] as usize],
            author_time: self.author_time[index],
            commit_time: self.commit_time[index],
            parents: &self.parents[index],
        }
    }

    pub fn parents(&self, index: u32) -> &[u32] {
        &self.parents[index as usize]
    }

    pub fn people(&self) -> &[Person] {
        &self.people
    }

    pub fn author_of(&self, index: u32) -> u32 {
        self.author[index as usize]
    }

    pub fn commit_time(&self, index: u32) -> i64 {
        self.commit_time[index as usize]
    }

    fn slot_for(&mut self, id: ObjectId) -> u32 {
        if let Some(index) = self.lookup.get(&id) {
            return *index;
        }
        let index = self.ids.len() as u32;
        self.ids.push(id);
        self.lookup.insert(id, index);
        self.slots.push(Slot::Pending);
        self.parents.push(SmallVec::new());
        self.commit_time.push(0);
        self.author_time.push(0);
        self.author.push(0);
        self.committer.push(0);
        self.subject_spans.push((0, 0));
        index
    }

    fn person(&mut self, name: &[u8], email: &[u8]) -> u32 {
        let person = Person {
            name: name.trim().to_str_lossy().into_owned(),
            email: email.trim().to_str_lossy().into_owned(),
        };
        if let Some(index) = self.people_lookup.get(&person) {
            return *index;
        }
        let index = self.people.len() as u32;
        self.people.push(person.clone());
        self.people_lookup.insert(person, index);
        index
    }

    /// Reads every commit reachable from `tips` that is not in the store yet. The shape of
    /// history comes from the commit-graph file where Git keeps one; the details of those
    /// commits are then read in parallel. Returns the number of commits read, or `None` when
    /// `cancel` was raised first.
    pub fn load(
        &mut self,
        repo: &Repo,
        tips: &[ObjectId],
        cancel: &AtomicBool,
        mut progress: impl FnMut(usize),
    ) -> Result<Option<usize>> {
        let gix = repo.gix();
        let hash_kind = gix.object_hash();
        let graph = gix
            .commit_graph_if_enabled()
            .context("the commit-graph file can be read")?;
        let mut graph_slots: Vec<u32> = graph
            .as_ref()
            .map(|graph| vec![u32::MAX; graph.num_commits() as usize])
            .unwrap_or_default();
        let mut buffer = Vec::new();
        let mut stack: Vec<u32> = tips.iter().map(|tip| self.slot_for(*tip)).collect();
        let mut linked = Vec::new();
        let mut read = 0usize;
        while let Some(index) = stack.pop() {
            if self.slots[index as usize] != Slot::Pending {
                continue;
            }
            if read.is_multiple_of(4096) {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                progress(read);
            }
            read += 1;
            let slot = index as usize;
            let id = self.ids[slot];

            if let Some(graph) = &graph
                && let Some(position) = graph.lookup(id)
            {
                let commit = graph.commit_at(position);
                self.commit_time[slot] = commit.committer_timestamp() as i64;
                let mut parents = SmallVec::new();
                for parent in commit.iter_parents() {
                    let parent = parent.context("the commit-graph file is intact")?;
                    let known = graph_slots[parent.0 as usize];
                    let parent = if known != u32::MAX {
                        known
                    } else {
                        let parent_index = self.slot_for(graph.id_at(parent).to_owned());
                        graph_slots[parent.0 as usize] = parent_index;
                        parent_index
                    };
                    parents.push(parent);
                    if self.slots[parent as usize] == Slot::Pending {
                        stack.push(parent);
                    }
                }
                self.parents[slot] = parents;
                self.slots[slot] = Slot::Linked;
                linked.push(index);
                continue;
            }

            let Some(data) = gix
                .objects
                .try_find(&id, &mut buffer)
                .with_context(|| format!("commit {id} can be read"))?
            else {
                self.slots[slot] = Slot::Missing;
                continue;
            };
            if data.kind != gix::object::Kind::Commit {
                self.slots[slot] = Slot::Missing;
                continue;
            }
            let commit = gix::objs::CommitRef::from_bytes(data.data, hash_kind)
                .with_context(|| format!("commit {id} can be parsed"))?;
            let author = commit
                .author()
                .with_context(|| format!("the author of {id} can be parsed"))?;
            let committer = commit
                .committer()
                .with_context(|| format!("the committer of {id} can be parsed"))?;
            self.author_time[slot] = author.seconds();
            self.commit_time[slot] = committer.seconds();
            self.author[slot] = self.person(author.name, author.email);
            self.committer[slot] = self.person(committer.name, committer.email);
            let summary = commit.message().summary();
            let subject = summary.to_str_lossy();
            let start = self.subjects.len() as u32;
            self.subjects.push_str(&subject);
            self.subject_spans[slot] = (start, subject.len() as u32);
            let parent_ids: SmallVec<[ObjectId; 2]> = commit.parents().collect();
            let mut parents = SmallVec::new();
            for parent in parent_ids {
                let parent = self.slot_for(parent);
                parents.push(parent);
                if self.slots[parent as usize] == Slot::Pending {
                    stack.push(parent);
                }
            }
            self.parents[slot] = parents;
            self.slots[slot] = Slot::Loaded;
        }
        progress(read);
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        self.read_details(repo, &linked)?;
        Ok(Some(read))
    }

    /// Reads author, committer and subject of `indices` on all cores.
    fn read_details(&mut self, repo: &Repo, indices: &[u32]) -> Result<()> {
        use rayon::prelude::*;

        const CHUNK: usize = 8192;
        let ids = &self.ids;
        let batches: Vec<DetailsBatch> = indices
            .par_chunks(CHUNK)
            .map(|chunk| -> Result<DetailsBatch> {
                let gix = repo.gix();
                let hash_kind = gix.object_hash();
                let mut buffer = Vec::new();
                let mut batch = DetailsBatch::default();
                for &index in chunk {
                    let id = ids[index as usize];
                    let data = gix
                        .objects
                        .try_find(&id, &mut buffer)
                        .with_context(|| format!("commit {id} can be read"))?
                        .with_context(|| {
                            format!("commit {id} is listed in the commit-graph file but missing")
                        })?;
                    let commit = gix::objs::CommitRef::from_bytes(data.data, hash_kind)
                        .with_context(|| format!("commit {id} can be parsed"))?;
                    let author = commit
                        .author()
                        .with_context(|| format!("the author of {id} can be parsed"))?;
                    let committer = commit
                        .committer()
                        .with_context(|| format!("the committer of {id} can be parsed"))?;
                    let author_time = author.seconds();
                    let author = batch.person(author.name, author.email);
                    let committer = batch.person(committer.name, committer.email);
                    let summary = commit.message().summary();
                    let subject = summary.to_str_lossy();
                    let start = batch.subjects.len() as u32;
                    batch.subjects.push_str(&subject);
                    batch.details.push(Details {
                        index,
                        author,
                        committer,
                        author_time,
                        subject: (start, subject.len() as u32),
                    });
                }
                Ok(batch)
            })
            .collect::<Result<_>>()?;

        for batch in batches {
            let people: Vec<u32> = batch
                .people
                .iter()
                .map(|person| self.person(person.name.as_bytes(), person.email.as_bytes()))
                .collect();
            let offset = self.subjects.len() as u32;
            self.subjects.push_str(&batch.subjects);
            for details in batch.details {
                let slot = details.index as usize;
                self.author[slot] = people[details.author as usize];
                self.committer[slot] = people[details.committer as usize];
                self.author_time[slot] = details.author_time;
                self.subject_spans[slot] = (details.subject.0 + offset, details.subject.1);
                self.slots[slot] = Slot::Loaded;
            }
        }
        Ok(())
    }

    /// The history reachable from `tips` as a graph. Node `n` of the graph is commit
    /// `nodes[n]` of the store.
    pub fn dag(&self, tips: &[ObjectId]) -> (Dag, Vec<u32>) {
        let mut reachable = vec![false; self.len()];
        let mut stack: Vec<u32> = tips.iter().filter_map(|tip| self.index_of(tip)).collect();
        while let Some(index) = stack.pop() {
            if std::mem::replace(&mut reachable[index as usize], true) {
                continue;
            }
            for &parent in &self.parents[index as usize] {
                if self.slots[parent as usize] == Slot::Loaded && !reachable[parent as usize] {
                    stack.push(parent);
                }
            }
        }
        let mut node_of = vec![u32::MAX; self.len()];
        let mut nodes = Vec::new();
        for (index, keep) in reachable.iter().enumerate() {
            if *keep {
                node_of[index] = nodes.len() as u32;
                nodes.push(index as u32);
            }
        }
        let mut dag = Dag::with_capacity(nodes.len());
        for &index in &nodes {
            let id = self.ids[index as usize];
            let seed = u32::from_be_bytes(
                id.as_bytes()[..4]
                    .try_into()
                    .expect("ids are longer than 4 bytes"),
            );
            dag.push(
                self.commit_time[index as usize],
                seed,
                self.parents[index as usize]
                    .iter()
                    .map(|parent| node_of[*parent as usize])
                    .filter(|node| *node != u32::MAX),
            );
        }
        (dag, nodes)
    }
}

/// Who made a commit, when, and in which time zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub name: String,
    pub email: String,
    pub time: i64,
    /// Offset from UTC in seconds.
    pub offset: i32,
}

/// Everything about one commit that its details show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetails {
    pub id: ObjectId,
    pub parents: Vec<ObjectId>,
    pub tree: ObjectId,
    pub message: String,
    pub author: Signature,
    pub committer: Signature,
    pub signed: bool,
}

impl CommitDetails {
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or_default()
    }

    /// The message without its first line and the blank lines after it.
    pub fn body(&self) -> &str {
        match self.message.split_once('\n') {
            Some((_, body)) => body.trim_matches('\n').trim_end(),
            None => "",
        }
    }
}

/// Reads the whole of commit `id`.
pub fn details(repo: &gix::Repository, id: ObjectId) -> Result<CommitDetails> {
    let commit = repo
        .find_commit(id)
        .with_context(|| format!("commit {id} can be read"))?;
    let decoded = commit
        .decode()
        .with_context(|| format!("commit {id} can be parsed"))?;
    let signature = |raw: Result<gix::actor::SignatureRef<'_>, _>| -> Result<Signature> {
        let raw: gix::actor::SignatureRef<'_> =
            raw.with_context(|| format!("a signature of {id} can be parsed"))?;
        let time = raw
            .time()
            .with_context(|| format!("a time of {id} can be parsed"))?;
        Ok(Signature {
            name: raw.name.trim().to_str_lossy().into_owned(),
            email: raw.email.trim().to_str_lossy().into_owned(),
            time: time.seconds,
            offset: time.offset,
        })
    };
    Ok(CommitDetails {
        id,
        parents: decoded.parents().collect(),
        tree: decoded.tree(),
        message: decoded.message.to_str_lossy().trim_end().to_owned(),
        author: signature(decoded.author())?,
        committer: signature(decoded.committer())?,
        signed: decoded.extra_headers().pgp_signature().is_some(),
    })
}
