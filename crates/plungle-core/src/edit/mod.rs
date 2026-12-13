//! The codeplug editor's core: typed edit commands applied to a working copy, with undo/redo,
//! a column schema, formatted view rows, and sorting by typed values.
//!
//! The web page (or any front-end) never changes the codeplug itself. It sends an [`Edit`] to a
//! [`Session`] and renders the rows the session formats ([`ViewRow`], [`ViewDelta`]). Parsing what
//! the user typed, keeping references intact, and validating all live here, so they are tested
//! without a browser.
//!
//! * [`fields`]: the column schema per item kind ([`FieldInfo`]).
//! * `value`: [`FieldValue`], the typed value of one field, with parsing and formatting.
//! * `access`: reading and writing one field of one item.
//! * `commands`: the [`Edit`] enum and what each command does.
//! * `history`: undo steps (only the items that changed are kept).
//! * `view`: view rows and the diff between two sets of rows.
//! * [`session`]: [`Session`] ties it together.

mod access;
mod commands;
mod fields;
mod history;
mod items;
mod mode;
mod session;
mod value;
mod view;

pub use commands::{Applied, Edit};
pub use fields::{EnumOption, FieldInfo, FieldType, fields};
pub use session::Session;
pub use view::{FieldMap, KindDelta, ViewDelta, ViewRow};

// The selection and merge modules build on the editor's typed field values and item helpers.
pub(crate) use access::{channel_value, radio_id_value, talkgroup_value};
pub(crate) use commands::apply_edit;
pub(crate) use fields::{field_infos, find_field};
pub(crate) use items::{Item, list, name_list};
pub(crate) use value::{FieldValue, mhz_text, parse_value};
pub(crate) use view::{Context, item_values};
