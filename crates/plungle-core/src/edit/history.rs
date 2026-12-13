//! Undo and redo steps.
//!
//! A [`Step`] holds what must be put back to undo an edit, and only that: if the edit changed
//! some items in place, those items; if it added, removed, or reordered items of a kind, that
//! kind's whole list. A large Anytone codeplug is tens of megabytes, so keeping a full copy
//! for each of 100 undo steps would not fit in a browser tab, but a typical edit touches a few
//! items.
//!
//! Applying a step to the codeplug returns the inverse step, so undo and redo are the same
//! operation ([`Step::swap`]).

use super::items::Item;
use crate::model::{Channel, Codeplug, RadioId, ScanList, Talkgroup, TalkgroupList, Zone};

/// How to restore one list.
#[derive(Debug)]
enum ListStep<T> {
    /// The list is the same.
    Same,
    /// Same length and ids in the same order: put these items back at these positions.
    Items(Vec<(usize, T)>),
    /// Anything else: put the whole list back.
    Whole(Vec<T>),
}

impl<T: Item> ListStep<T> {
    /// The step that turns `new` back into `old`. Takes `old` by value so nothing is copied.
    fn between(old: Vec<T>, new: &[T]) -> Self {
        if old.as_slice() == new {
            return ListStep::Same;
        }
        let same_shape =
            old.len() == new.len() && old.iter().zip(new).all(|(a, b)| a.id() == b.id());
        if !same_shape {
            return ListStep::Whole(old);
        }
        let changed = old
            .into_iter()
            .zip(new)
            .enumerate()
            .filter(|(_, (a, b))| a != *b)
            .map(|(i, (a, _))| (i, a))
            .collect();
        ListStep::Items(changed)
    }

    /// Applies the step to `current`; returns the step that undoes it.
    fn swap(self, current: &mut Vec<T>) -> ListStep<T> {
        match self {
            ListStep::Same => ListStep::Same,
            ListStep::Items(items) => {
                let mut displaced = Vec::with_capacity(items.len());
                for (i, item) in items {
                    if let Some(slot) = current.get_mut(i) {
                        displaced.push((i, std::mem::replace(slot, item)));
                    }
                }
                ListStep::Items(displaced)
            }
            ListStep::Whole(list) => ListStep::Whole(std::mem::replace(current, list)),
        }
    }

    fn is_same(&self) -> bool {
        matches!(self, ListStep::Same)
    }
}

/// One undo or redo step: how to restore each list.
#[derive(Debug)]
pub(crate) struct Step {
    channels: ListStep<Channel>,
    zones: ListStep<Zone>,
    scan_lists: ListStep<ScanList>,
    talkgroups: ListStep<Talkgroup>,
    talkgroup_lists: ListStep<TalkgroupList>,
    radio_ids: ListStep<RadioId>,
}

impl Step {
    /// The step that turns `new` back into `old`, or `None` if they are the same.
    pub fn between(old: Codeplug, new: &Codeplug) -> Option<Step> {
        let step = Step {
            channels: ListStep::between(old.channels, &new.channels),
            zones: ListStep::between(old.zones, &new.zones),
            scan_lists: ListStep::between(old.scan_lists, &new.scan_lists),
            talkgroups: ListStep::between(old.talkgroups, &new.talkgroups),
            talkgroup_lists: ListStep::between(old.talkgroup_lists, &new.talkgroup_lists),
            radio_ids: ListStep::between(old.radio_ids, &new.radio_ids),
        };
        let empty = step.channels.is_same()
            && step.zones.is_same()
            && step.scan_lists.is_same()
            && step.talkgroups.is_same()
            && step.talkgroup_lists.is_same()
            && step.radio_ids.is_same();
        (!empty).then_some(step)
    }

    /// Applies the step to `codeplug`; returns the inverse step.
    pub fn swap(self, codeplug: &mut Codeplug) -> Step {
        Step {
            channels: self.channels.swap(&mut codeplug.channels),
            zones: self.zones.swap(&mut codeplug.zones),
            scan_lists: self.scan_lists.swap(&mut codeplug.scan_lists),
            talkgroups: self.talkgroups.swap(&mut codeplug.talkgroups),
            talkgroup_lists: self.talkgroup_lists.swap(&mut codeplug.talkgroup_lists),
            radio_ids: self.radio_ids.swap(&mut codeplug.radio_ids),
        }
    }
}
