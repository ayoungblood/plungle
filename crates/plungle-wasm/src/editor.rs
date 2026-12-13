//! The editing session as seen from JavaScript: [`EditorSession`] wraps `plungle_core`'s
//! `Session` and answers every call with a JSON string.
//!
//! The working copy never crosses the boundary: the page sends edits (JSON) and gets back the
//! changed view rows (an `EditorUpdate`), and export runs on the codeplug held here.

use plungle_core::bandplan::Bandplan;
use plungle_core::diagnostics::{Diagnostic, Diagnostics, ItemKind, Outcome};
use plungle_core::edit::{self, Edit, Session, ViewDelta};
use plungle_core::json;
use plungle_core::merge::{self, MergeOptions};
use plungle_core::model::{Codeplug, Id};
use plungle_core::select::Selection;
use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::{ExportResult, export_codeplug, internal, resolve_bandplan, to_json};

/// The kinds the editor shows, in display order.
const KINDS: [ItemKind; 6] = [
    ItemKind::Channel,
    ItemKind::Zone,
    ItemKind::ScanList,
    ItemKind::Talkgroup,
    ItemKind::TalkgroupList,
    ItemKind::RadioId,
];

/// What `select` returns: the matching ids in codeplug order, or why nothing was selected.
#[derive(Serialize)]
struct SelectResult {
    ids: Vec<Id>,
    diagnostics: Diagnostics,
}

/// What one command (or bandplan/target change) did, apart from the view changes.
#[derive(Serialize)]
struct AppliedJson {
    ok: bool,
    /// Ids created by add/duplicate.
    created: Vec<Id>,
    /// Side effects, or the reason the command was refused.
    diagnostics: Diagnostics,
}

impl AppliedJson {
    fn refused(diagnostic: Diagnostic) -> Self {
        let mut diagnostics = Diagnostics::new();
        diagnostics.push(diagnostic);
        AppliedJson {
            ok: false,
            created: Vec::new(),
            diagnostics,
        }
    }
}

/// The result of every call that can change the working copy.
#[derive(Serialize)]
struct EditorUpdate {
    /// Absent for undo, redo, and the first `update()` after opening.
    #[serde(skip_serializing_if = "Option::is_none")]
    applied: Option<AppliedJson>,
    delta: ViewDelta,
    /// The complete current validation (generic, bandplan, and check-target limits).
    validation: Diagnostics,
    can_undo: bool,
    can_redo: bool,
}

/// The codeplug being edited, held inside the wasm module.
#[wasm_bindgen]
pub struct EditorSession {
    session: Session,
}

/// Result of opening a session (import, new, or open from JSON): metadata as JSON, and the
/// session when it worked. wasm-bindgen can't return a tuple, hence this small object.
#[wasm_bindgen]
pub struct SessionResult {
    meta: String,
    session: Option<EditorSession>,
}

impl SessionResult {
    pub(crate) fn new(meta: String, session: Option<EditorSession>) -> Self {
        SessionResult { meta, session }
    }
}

#[wasm_bindgen]
impl SessionResult {
    /// JSON: an `ImportResponse` for imports, `{diagnostics}` otherwise.
    pub fn meta(&self) -> String {
        self.meta.clone()
    }

    /// The session (once; later calls return nothing). `undefined` when opening failed.
    pub fn take_session(&mut self) -> Option<EditorSession> {
        self.session.take()
    }
}

impl EditorSession {
    pub(crate) fn new(codeplug: Codeplug, bandplan: Bandplan) -> Self {
        EditorSession {
            session: Session::new(codeplug, bandplan),
        }
    }

    fn update_with(&mut self, applied: Option<AppliedJson>) -> String {
        to_json(&EditorUpdate {
            applied,
            delta: self.session.view_delta(),
            validation: self.session.validate(),
            can_undo: self.session.can_undo(),
            can_redo: self.session.can_redo(),
        })
    }
}

#[wasm_bindgen]
impl EditorSession {
    /// A session with an empty codeplug. A bandplan that can't be used gives no session.
    pub fn new_empty(bandplan_json: &str) -> SessionResult {
        let mut diags = Diagnostics::new();
        let session = usable_bandplan(bandplan_json, &mut diags)
            .map(|plan| EditorSession::new(Codeplug::default(), plan));
        SessionResult::new(to_json(&OpenMeta { diagnostics: diags }), session)
    }

    /// Opens plungle JSON text (an autosaved or downloaded copy). Problems come back as
    /// diagnostics in `meta()`.
    pub fn open_json(text: &str, bandplan_json: &str) -> SessionResult {
        let mut diags = Diagnostics::new();
        let session = open_json_inner(text, bandplan_json, &mut diags);
        SessionResult::new(
            to_json(&OpenMeta { diagnostics: diags }),
            // The reason for a failure is already in `diags`.
            session.ok(),
        )
    }

    /// The current view: everything on the first call, then what changed since the previous
    /// call of `update`, `apply`, `undo`, `redo`, `set_check_target`, or `set_bandplan`.
    pub fn update(&mut self) -> String {
        self.update_with(None)
    }

    /// Applies one edit (`Edit` as JSON). Returns an `EditorUpdate`; a refused or unreadable
    /// edit leaves the codeplug unchanged and says why in `applied.diagnostics`.
    pub fn apply(&mut self, edit_json: &str) -> String {
        let applied = match serde_json::from_str::<Edit>(edit_json) {
            Ok(edit) => {
                let outcome = self.session.apply(&edit);
                AppliedJson {
                    ok: outcome.value.is_some(),
                    created: outcome.value.map(|a| a.created).unwrap_or_default(),
                    diagnostics: outcome.diagnostics,
                }
            }
            Err(e) => {
                AppliedJson::refused(*internal(format!("the page sent an unreadable edit: {e}")).0)
            }
        };
        self.update_with(Some(applied))
    }

    /// Undoes the last edit (nothing happens if there is none). Returns an `EditorUpdate`.
    pub fn undo(&mut self) -> String {
        self.session.undo();
        self.update_with(None)
    }

    /// Redoes the last undone edit. Returns an `EditorUpdate`.
    pub fn redo(&mut self) -> String {
        self.session.redo();
        self.update_with(None)
    }

    /// The columns of every kind: `{"channel": FieldInfo[], ...}`.
    pub fn fields(&self) -> String {
        let all: std::collections::BTreeMap<ItemKind, Vec<edit::FieldInfo>> =
            KINDS.into_iter().map(|k| (k, edit::fields(k))).collect();
        to_json(&all)
    }

    /// Item ids of a kind ordered by a field's typed value, as a JSON array. An unknown kind
    /// gives `[]`; an unknown field gives the current order.
    pub fn sorted_ids(&self, kind: &str, field: &str, descending: bool) -> String {
        let ids = parse_kind(kind)
            .map(|k| self.session.sorted_ids(k, field, descending))
            .unwrap_or_default();
        to_json(&ids)
    }

    /// The ids a selection (`Selection` as JSON) matches, as `{ids, diagnostics}`. Unreadable or
    /// invalid selections select nothing and say why; this never throws.
    pub fn select(&self, selection_json: &str) -> String {
        let outcome = match serde_json::from_str::<Selection>(selection_json) {
            Ok(selection) => self.session.select(&selection),
            Err(e) => {
                let mut diagnostics = Diagnostics::new();
                diagnostics
                    .push(*internal(format!("the page sent an unreadable selection: {e}")).0);
                Outcome {
                    value: None,
                    diagnostics,
                }
            }
        };
        to_json(&SelectResult {
            ids: outcome.value.unwrap_or_default(),
            diagnostics: outcome.diagnostics,
        })
    }

    /// The names of the bandplan's bands (for the `band` criterion), as a JSON array.
    pub fn bands(&self) -> String {
        let names: Vec<&str> = self
            .session
            .bandplan()
            .bands
            .iter()
            .map(|b| b.name.as_str())
            .collect();
        to_json(&names)
    }

    /// The items of `incoming` (another session, normally a staged import) that clash with this
    /// working copy by kind and name, as a JSON array of `Conflict`. Changes nothing.
    pub fn conflicts(&self, incoming: &EditorSession) -> String {
        to_json(&merge::conflicts(
            self.session.codeplug(),
            incoming.session.codeplug(),
        ))
    }

    /// Merges the codeplug of `incoming` into this working copy as one undo step
    /// (`options_json` is a `MergeOptions`; "" = defaults). Returns an `EditorUpdate` whose
    /// `applied.diagnostics` has the merge report; unreadable options change nothing.
    pub fn merge(&mut self, incoming: &EditorSession, options_json: &str) -> String {
        let options = if options_json.trim().is_empty() {
            Ok(MergeOptions::default())
        } else {
            serde_json::from_str::<MergeOptions>(options_json)
        };
        let applied = match options {
            Ok(options) => {
                let outcome = self.session.merge(incoming.session.codeplug(), &options);
                AppliedJson {
                    ok: outcome.value.is_some(),
                    created: outcome.value.map(|a| a.created).unwrap_or_default(),
                    diagnostics: outcome.diagnostics,
                }
            }
            Err(e) => AppliedJson::refused(
                *internal(format!("the page sent unreadable merge options: {e}")).0,
            ),
        };
        self.update_with(Some(applied))
    }

    /// Chooses the radio format whose limits validation checks ("" or `plungle_json` for
    /// none). An unknown id is refused (`applied.ok` false). Returns an `EditorUpdate`.
    pub fn set_check_target(&mut self, target: &str) -> String {
        let target = (!target.is_empty()).then(|| target.to_string());
        let applied = match self.session.set_check_target(target) {
            Ok(()) => AppliedJson {
                ok: true,
                created: Vec::new(),
                diagnostics: Diagnostics::new(),
            },
            Err(fatal) => AppliedJson::refused(*fatal.0),
        };
        self.update_with(Some(applied))
    }

    /// Switches the bandplan ("" = built-in). A plan with errors is refused and the previous
    /// one stays (`applied.ok` false). Returns an `EditorUpdate`.
    pub fn set_bandplan(&mut self, bandplan_json: &str) -> String {
        let mut diags = Diagnostics::new();
        let ok = match usable_bandplan(bandplan_json, &mut diags) {
            Some(plan) => {
                self.session.set_bandplan(plan);
                true
            }
            None => false,
        };
        self.update_with(Some(AppliedJson {
            ok,
            created: Vec::new(),
            diagnostics: diags,
        }))
    }

    /// The working copy as plungle JSON text (for Save and autosave); empty only if
    /// serialization failed.
    pub fn save_json(&self) -> String {
        json::write(self.session.codeplug())
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    }

    /// Writes the working copy in the format `target`; see `ExportResult`.
    pub fn export(&self, target: &str) -> ExportResult {
        export_codeplug(self.session.codeplug(), target)
    }
}

/// `{diagnostics}`: the `meta()` of sessions that are not imports.
#[derive(Serialize)]
struct OpenMeta {
    diagnostics: Diagnostics,
}

fn open_json_inner(
    text: &str,
    bandplan_json: &str,
    diags: &mut Diagnostics,
) -> Result<EditorSession, ()> {
    let plan = usable_bandplan(bandplan_json, diags).ok_or(())?;
    match json::read("codeplug.json", text.as_bytes(), diags) {
        Ok(codeplug) => Ok(EditorSession::new(codeplug, plan)),
        Err(fatal) => {
            diags.push(*fatal.0);
            Err(())
        }
    }
}

/// The bandplan to use ("" = built-in), or `None` with the reasons in `diags`. Warnings are
/// acceptable; any error rejects the plan (as in `check_bandplan`).
fn usable_bandplan(bandplan_json: &str, diags: &mut Diagnostics) -> Option<Bandplan> {
    match resolve_bandplan(bandplan_json, diags) {
        Ok(plan) if !diags.has_errors() => Some(plan),
        Ok(_) => None,
        Err(fatal) => {
            diags.push(*fatal.0);
            None
        }
    }
}

fn parse_kind(kind: &str) -> Option<ItemKind> {
    serde_json::from_value(serde_json::Value::String(kind.to_string())).ok()
}
