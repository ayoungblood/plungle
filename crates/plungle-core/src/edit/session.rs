//! [`Session`]: the working copy being edited, with undo/redo, validation, and the views the
//! grid shows.

use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};

use super::commands::{Applied, Edit, apply_edit};
use super::fields::field_infos;
use super::history::Step;
use super::view::{
    Context, KINDS, SentRows, ViewDelta, ViewRow, build_rows, diff_rows, item_values,
};
use crate::bandplan::Bandplan;
use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal, ItemKind, Outcome};
use crate::drivers::{self, Driver};
use crate::merge::{self, MergeOptions};
use crate::model::{Codeplug, Id};
use crate::ops::PLUNGLE_JSON;
use crate::select::{self, Selection};
use crate::validate;

/// How many edits can be undone.
const MAX_UNDO: usize = 100;

/// A codeplug being edited.
pub struct Session {
    codeplug: Codeplug,
    bandplan: Bandplan,
    /// The driver whose limits `validate` checks against, if the user chose one.
    check_target: Option<&'static dyn Driver>,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    /// The rows last returned by `view_delta`, per kind.
    sent: HashMap<ItemKind, SentRows>,
}

impl Session {
    pub fn new(codeplug: Codeplug, bandplan: Bandplan) -> Session {
        Session {
            codeplug,
            bandplan,
            check_target: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            sent: HashMap::new(),
        }
    }

    /// The working copy (for export, save, and autosave).
    pub fn codeplug(&self) -> &Codeplug {
        &self.codeplug
    }

    /// The bandplan in use (its band names are what the `band` selection criterion accepts).
    pub fn bandplan(&self) -> &Bandplan {
        &self.bandplan
    }

    pub fn set_bandplan(&mut self, bandplan: Bandplan) {
        self.bandplan = bandplan;
    }

    /// Chooses the driver whose limits validation checks (`None`, or plungle JSON, for none).
    pub fn set_check_target(&mut self, target: Option<String>) -> Result<(), Fatal> {
        self.check_target = match target.as_deref() {
            None | Some(PLUNGLE_JSON) => None,
            Some(id) => Some(drivers::find(id).ok_or_else(|| {
                Diagnostic::new(
                    Code::UnknownTarget,
                    format!("\"{id}\" is not a known radio format."),
                )
                .help("Choose one of the formats listed on the Export tab.")
            })?),
        };
        Ok(())
    }

    /// Applies an edit. All or nothing: on error the codeplug is unchanged, no undo step is
    /// recorded, and the outcome's only diagnostic is the error. On success the diagnostics
    /// report side effects. An edit that changes nothing records no undo step.
    pub fn apply(&mut self, edit: &Edit) -> Outcome<Applied> {
        // Apply to a copy, so a failure halfway leaves the working copy untouched.
        let mut work = self.codeplug.clone();
        let mut diags = Diagnostics::new();
        match apply_edit(&mut work, edit, &mut diags) {
            Ok(applied) => {
                self.commit(work);
                Outcome {
                    value: Some(applied),
                    diagnostics: diags,
                }
            }
            Err(fatal) => Outcome::from_result(Err(fatal), Diagnostics::new()),
        }
    }

    /// Makes `work` the working copy, as one undo step (none if nothing changed).
    fn commit(&mut self, work: Codeplug) {
        let old = std::mem::replace(&mut self.codeplug, work);
        if let Some(step) = Step::between(old, &self.codeplug) {
            if self.undo.len() >= MAX_UNDO {
                self.undo.pop_front();
            }
            self.undo.push_back(step);
            self.redo.clear();
        }
    }

    /// Merges another codeplug into the working copy (see [`merge`]) as one undo step. The
    /// outcome's `created` lists the ids of the items that were added.
    pub fn merge(&mut self, incoming: &Codeplug, options: &MergeOptions) -> Outcome<Applied> {
        let merged = merge::run(&self.codeplug, incoming, options);
        self.commit(merged.codeplug);
        Outcome {
            value: Some(Applied {
                created: merged.created,
            }),
            diagnostics: merged.diagnostics,
        }
    }

    /// The ids of the items a selection matches (see [`select`]), using the session's bandplan.
    pub fn select(&self, selection: &Selection) -> Outcome<Vec<Id>> {
        select::evaluate(&self.codeplug, &self.bandplan, selection)
    }

    /// Undoes the last edit; false if there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        match self.undo.pop_back() {
            Some(step) => {
                self.redo.push(step.swap(&mut self.codeplug));
                true
            }
            None => false,
        }
    }

    /// Redoes the last undone edit; false if there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(step) => {
                self.undo.push_back(step.swap(&mut self.codeplug));
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Generic and bandplan checks, plus the check target's limits if one is chosen.
    pub fn validate(&self) -> Diagnostics {
        let limits = self.check_target.map(|d| {
            let info = d.info();
            (&info.limits, info.name)
        });
        validate::validate(&self.codeplug, &self.bandplan, limits)
    }

    /// What changed in the rows since the previous call (the first call returns everything).
    pub fn view_delta(&mut self) -> ViewDelta {
        let ctx = Context::new(&self.codeplug);
        let mut kinds = std::collections::BTreeMap::new();
        for kind in KINDS {
            let rows = build_rows(&self.codeplug, &ctx, kind);
            if let Some(delta) = diff_rows(self.sent.entry(kind).or_default(), rows) {
                kinds.insert(kind, delta);
            }
        }
        ViewDelta {
            kinds,
            counts: self.codeplug.counts(),
        }
    }

    /// All rows of a kind, in codeplug order.
    pub fn rows(&self, kind: ItemKind) -> Vec<ViewRow> {
        build_rows(&self.codeplug, &Context::new(&self.codeplug), kind)
    }

    /// The ids of a kind sorted by a field's typed value (frequencies numerically, tones by
    /// value, names ignoring case). Stable; blanks last either way. An unknown field gives the
    /// current order.
    pub fn sorted_ids(&self, kind: ItemKind, field: &str, descending: bool) -> Vec<Id> {
        let ctx = Context::new(&self.codeplug);
        let infos = field_infos(kind);
        let Some(column) = infos.iter().position(|f| f.key == field) else {
            return item_values(&self.codeplug, &ctx, kind)
                .into_iter()
                .map(|(id, _)| id)
                .collect();
        };
        let mut keyed: Vec<_> = item_values(&self.codeplug, &ctx, kind)
            .into_iter()
            .map(|(id, values)| {
                let key = infos
                    .get(column)
                    .zip(values.into_iter().nth(column).flatten())
                    .and_then(|(info, value)| value.sort_key(info, &ctx));
                (id, key)
            })
            .collect();
        keyed.sort_by(|(_, a), (_, b)| match (a, b) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) if descending => b.cmp(a),
            (Some(a), Some(b)) => a.cmp(b),
        });
        keyed.into_iter().map(|(id, _)| id).collect()
    }
}
