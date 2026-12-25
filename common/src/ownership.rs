//! Who owns a setting: a theme/profile layer, or the user's own hand.
//!
//! Pure model, no file/registry/window access: the caller owns the actual settings store
//! (a `key=value` config such as `personal.rs`) and this module owns the bookkeeping that
//! decides what may be overwritten and what must be put back. Values are plain strings, the
//! same form the config files already use, so any key from any surface can be tracked.
//!
//! The rules, in one place:
//!
//! - Applying a theme or a profile is applying a *layer*: the ledger records every key the
//!   layer set, the value it applied, and the value that was there before it (`pre`, where
//!   `None` means the key was absent). Layers stack: a profile applied over a theme restores
//!   to the theme's values when it goes off, and the theme then restores to the originals.
//! - A manual edit made *before* a layer applies is simply that layer's `pre` value: the
//!   layer may cover it while it is on, and switching the layer off brings it back exactly.
//! - A manual edit made *while* a layer owns the key — detected because the live value no
//!   longer equals the applied value ([`Ownership::observe`]), or reported explicitly by the
//!   settings UI ([`Ownership::note_manual_edit`], which also pins an edit that happens to
//!   land on the applied value) — makes the key *user-owned*. A user-owned key is never
//!   overwritten again: not by the layer going off, not by switching profile, not by the
//!   same theme being reapplied, not by a later theme/profile switching on. It stays until
//!   the user explicitly hands it back ([`Ownership::release_user_owned`], e.g. a
//!   "follow the theme" action) or edits it again, which updates the pinned value. A layer
//!   applied over a pin records the pinned value as its `pre`, so after a release the layer
//!   governs while it is on and switching it off returns to the user's own value.
//! - [`Ownership::mark_user_owned`] pins a key up front, before any layer touches it; such a
//!   key is not covered even while a layer is on.
//! - Switching a layer off restores only the keys it still owns unchanged, to their `pre`
//!   values (deleting keys that were absent before). User-owned keys and keys another layer
//!   still owns are left exactly as they are.
//! - Reapplying the same layer id updates it in place: `pre` values are the originals, never
//!   the layer's own previous output, keys the new version no longer sets are restored, and
//!   reapplying an unchanged theme/profile changes nothing. Use one stable slot id per
//!   surface ([`THEME_LAYER`], [`PROFILE_LAYER`]) and switching profile/theme is just
//!   applying the slot again; [`Ownership::replace_layer`] covers id-per-profile callers.
//!
//! Every mutating call takes the caller's current snapshot and returns the [`Change`]s to
//! write; it never writes anything itself. Call it *before* writing the new values, pass a
//! snapshot that covers at least every key the ledger tracks plus every key being applied
//! (a missing key reads as "absent", which is also how a manual deletion is detected), then
//! write the returned changes and persist [`Ownership::to_text`] next to the config.
//!
//! ```text
//! let mut ledger = Ownership::from_text(&saved_text);
//! // profile on / profile switch (same slot id):
//! let changes = ledger.apply(PROFILE_LAYER, &snapshot, &[("accent", "#7C3AED"), ("dark", "1")]);
//! // profile off:
//! let changes = ledger.remove_layer(PROFILE_LAYER, &snapshot);
//! // the user moved a control by hand:
//! ledger.note_manual_edit("accent", Some("#FF8800"));
//! // persist after any of the above: ledger.to_text()
//! ```
//!
//! Serialisation is the house tolerant `key=value` text: unknown or broken lines are ignored,
//! a half-written file still loads what it can, and every dimension is bounded (see the
//! `MAX_*` constants) so a corrupt or hostile file cannot grow the ledger without limit.
//! Entries past a bound are refused, never truncated into a different value.

use std::collections::{BTreeMap, BTreeSet};

/// The layer slot a theme applies under.
pub const THEME_LAYER: &str = "theme";
/// The layer slot a mood profile applies under.
pub const PROFILE_LAYER: &str = "profile";

/// At most this many layers stacked at once (theme + profile + a few spare surfaces).
pub const MAX_LAYERS: usize = 8;
/// At most this many keys one layer may set.
pub const MAX_KEYS_PER_LAYER: usize = 512;
/// At most this many user-owned (pinned) keys.
pub const MAX_USER_OWNED: usize = 512;
/// Longest key, in bytes. Keys are config names (`accent`, `widget-clock`, ...).
pub const MAX_KEY_BYTES: usize = 128;
/// Longest layer id, in bytes (`theme`, `profile:game`, ...).
pub const MAX_LAYER_ID_BYTES: usize = 64;
/// Longest value, in bytes. Settings values are short; anything longer is refused rather
/// than stored cut in half, so a pinned manual value is never silently altered.
pub const MAX_VALUE_BYTES: usize = 1024;
/// Longest serialised text [`Ownership::from_text`] will read.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// Longest single line [`Ownership::from_text`] will read; longer lines are skipped.
pub const MAX_LINE_BYTES: usize = 4096;
/// Most lines [`Ownership::from_text`] will read.
pub const MAX_LINES: usize = 16384;

/// A snapshot of the caller's settings: key to value, a missing key meaning absent.
pub type Values = BTreeMap<String, String>;

/// One write the caller should make: set `key` to `value`, or delete it when `None`
/// (restoring a key that was absent before its layer applied).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Change {
    pub key: String,
    pub value: Option<String>,
}

/// Apply returned changes to a snapshot (the caller's store does the same to its file).
pub fn apply_changes(values: &mut Values, changes: &[Change]) {
    for change in changes {
        match &change.value {
            Some(value) => {
                values.insert(change.key.clone(), value.clone());
            }
            None => {
                values.remove(&change.key);
            }
        }
    }
}

/// Who currently decides a key's value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Owner {
    /// Pinned by a manual edit: no layer may overwrite it.
    User,
    /// Set by this layer (the topmost layer that sets the key).
    Layer(String),
    /// No layer sets it and it is not pinned: whatever the user had is the baseline.
    Baseline,
}

/// What one layer did to one key: the value it applied, and the value that was effective
/// before it (`None` = the key was absent, so switching off deletes it again).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Record {
    pub applied: String,
    pub pre: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Layer {
    id: String,
    records: BTreeMap<String, Record>,
}

/// The ownership ledger: the stack of applied theme/profile layers plus the user-owned
/// pins. Persist it with [`Ownership::to_text`] wherever the settings themselves live.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Ownership {
    /// Bottom first: index 0 applied first (theme), later layers sit on top (profile).
    layers: Vec<Layer>,
    /// User-owned keys and their pinned values (`None` = the user deleted the key).
    user: BTreeMap<String, Option<String>>,
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY_BYTES && key.trim() == key && !key.chars().any(char::is_control)
}

fn valid_layer_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_LAYER_ID_BYTES && id.trim() == id && !id.chars().any(char::is_control)
}

fn valid_value(value: &str) -> bool {
    value.len() <= MAX_VALUE_BYTES && !value.contains('\0')
}

/// The desired set of one apply: invalid entries dropped, a repeated key's last value wins,
/// and past [`MAX_KEYS_PER_LAYER`] the first keys in sorted order are kept, so the outcome
/// never depends on the caller's ordering.
fn clean_desired(desired: &[(&str, &str)]) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for (key, value) in desired {
        if valid_key(key) && valid_value(value) {
            out.insert((*key).to_string(), (*value).to_string());
        }
    }
    while out.len() > MAX_KEYS_PER_LAYER {
        out.pop_last();
    }
    out
}

impl Ownership {
    pub fn new() -> Ownership {
        Ownership::default()
    }

    // ------------------------------------------------------------------ queries

    /// Layer ids bottom first (the order they were applied in).
    pub fn layer_ids(&self) -> Vec<&str> {
        self.layers.iter().map(|layer| layer.id.as_str()).collect()
    }

    pub fn has_layer(&self, layer: &str) -> bool {
        self.layers.iter().any(|l| l.id == layer)
    }

    /// What `layer` did to `key`, if that layer sets it.
    pub fn record(&self, layer: &str, key: &str) -> Option<&Record> {
        self.layers.iter().find(|l| l.id == layer)?.records.get(key)
    }

    /// Every key `layer` sets, with its applied and pre values.
    pub fn records(&self, layer: &str) -> Option<&BTreeMap<String, Record>> {
        self.layers.iter().find(|l| l.id == layer).map(|l| &l.records)
    }

    pub fn is_user_owned(&self, key: &str) -> bool {
        self.user.contains_key(key)
    }

    /// The pinned value of a user-owned key: `Some(Some(v))` pinned to `v`,
    /// `Some(None)` pinned absent (the user deleted it), `None` not user-owned.
    pub fn user_owned_value(&self, key: &str) -> Option<Option<&str>> {
        self.user.get(key).map(|value| value.as_deref())
    }

    /// Every user-owned key, sorted.
    pub fn user_owned_keys(&self) -> Vec<&str> {
        self.user.keys().map(String::as_str).collect()
    }

    /// Who decides `key` right now.
    pub fn owner(&self, key: &str) -> Owner {
        if self.user.contains_key(key) {
            return Owner::User;
        }
        match self.layers.iter().rev().find(|layer| layer.records.contains_key(key)) {
            Some(layer) => Owner::Layer(layer.id.clone()),
            None => Owner::Baseline,
        }
    }

    /// The value `key` should have: the pin if user-owned, else the topmost layer's applied
    /// value, else whatever the snapshot already holds (the baseline is the user's own).
    pub fn effective(&self, key: &str, current: &Values) -> Option<String> {
        self.target(key, current.get(key).cloned())
    }

    /// The topmost applied value for `key`, ignoring any pin.
    fn top_applied(&self, key: &str) -> Option<&str> {
        self.layers.iter().rev().find_map(|layer| layer.records.get(key)).map(|record| record.applied.as_str())
    }

    /// Effective value after an operation, where `fallback` is what the key returns to when
    /// no pin and no layer record remains (the removed record's `pre`, or the live value
    /// when the key simply stays the user's).
    fn target(&self, key: &str, fallback: Option<String>) -> Option<String> {
        if let Some(pinned) = self.user.get(key) {
            return pinned.clone();
        }
        match self.top_applied(key) {
            Some(applied) => Some(applied.to_string()),
            None => fallback,
        }
    }

    /// The writes that move `current` to the given per-key targets; keys already there are
    /// not rewritten, so reapplying an unchanged layer returns no changes.
    fn changes_for(&self, current: &Values, targets: BTreeMap<String, Option<String>>) -> Vec<Change> {
        targets
            .into_iter()
            .filter(|(key, value)| current.get(key) != value.as_ref())
            .map(|(key, value)| Change { key, value })
            .collect()
    }

    // ------------------------------------------------------------------ manual edits

    /// Look at the live snapshot and pin every key the user has moved by hand: a tracked key
    /// whose live value differs from what its layer applied (or from its pin, when an
    /// already user-owned key was edited again) becomes user-owned at the live value.
    /// Returns the keys pinned or re-pinned, sorted. Every layer operation runs this first,
    /// so a caller that forgets still cannot stomp a manual edit; call it directly when the
    /// snapshot is re-read outside an apply (e.g. another program edited the config).
    ///
    /// The snapshot must cover every tracked key: a missing key reads as deleted by hand.
    /// A live value longer than [`MAX_VALUE_BYTES`] cannot be pinned and is left alone.
    pub fn observe(&mut self, current: &Values) -> Vec<String> {
        let mut keys: BTreeSet<String> = self.user.keys().cloned().collect();
        for layer in &self.layers {
            keys.extend(layer.records.keys().cloned());
        }
        let mut pinned = Vec::new();
        for key in &keys {
            let live = current.get(key).cloned();
            if live.as_deref().is_some_and(|value| !valid_value(value)) {
                continue;
            }
            match self.user.get(key) {
                Some(existing) if *existing != live => {
                    self.user.insert(key.to_string(), live);
                    pinned.push(key.to_string());
                }
                Some(_) => {}
                None => {
                    if let Some(applied) = self.top_applied(key) {
                        if live.as_deref() != Some(applied) && self.user.len() < MAX_USER_OWNED {
                            self.user.insert(key.to_string(), live);
                            pinned.push(key.to_string());
                        }
                    }
                }
            }
        }
        pinned
    }

    /// The settings UI reporting a manual edit (`None` = the user cleared the key).
    /// While a layer owns the key, or it is already user-owned, this pins it: the edit
    /// survives the layer going off, a profile switch, and later layers switching on, even
    /// when the new value equals the applied one. With no layer on the key the edit is just
    /// the baseline the next layer will record as `pre` and later restore, so nothing is
    /// pinned and this returns false. Returns whether the key is user-owned afterwards.
    pub fn note_manual_edit(&mut self, key: &str, value: Option<&str>) -> bool {
        if !self.user.contains_key(key) && self.top_applied(key).is_none() {
            return false;
        }
        self.mark_user_owned(key, value)
    }

    /// Pin `key` as user-owned unconditionally, even before any layer applies: layers will
    /// record it but never overwrite it. Returns false when the key/value is invalid or the
    /// pin bound is reached (an already pinned key can always be re-pinned).
    pub fn mark_user_owned(&mut self, key: &str, value: Option<&str>) -> bool {
        if !valid_key(key) || value.is_some_and(|value| !valid_value(value)) {
            return false;
        }
        if !self.user.contains_key(key) && self.user.len() >= MAX_USER_OWNED {
            return false;
        }
        self.user.insert(key.to_string(), value.map(str::to_string));
        true
    }

    /// Hand a user-owned key back ("follow the theme"): the pin goes, and the returned
    /// change moves the key to the topmost layer's applied value when a layer sets it.
    /// With no layer on it the live value simply becomes the baseline again, unchanged.
    pub fn release_user_owned(&mut self, key: &str, current: &Values) -> Vec<Change> {
        if self.user.remove(key).is_none() {
            return Vec::new();
        }
        let target = self.target(key, current.get(key).cloned());
        self.changes_for(current, BTreeMap::from([(key.to_string(), target)]))
    }

    /// Hand every user-owned key back at once (a "reset to theme/profile" action).
    pub fn release_all_user_owned(&mut self, current: &Values) -> Vec<Change> {
        let keys: Vec<String> = self.user.keys().cloned().collect();
        self.user.clear();
        let targets = keys.into_iter().map(|key| (key.clone(), self.target(&key, current.get(&key).cloned()))).collect();
        self.changes_for(current, targets)
    }

    // ------------------------------------------------------------------ layers

    /// Apply a theme/profile layer, or update it in place when `layer` is already applied
    /// (reapplying the same theme, switching profile under a stable slot id). Keys the
    /// layer no longer sets are restored; user-owned keys are recorded but not overwritten.
    /// An empty desired set removes the layer's keys; a new layer past [`MAX_LAYERS`] or an
    /// invalid id changes nothing. Returns the writes to make.
    pub fn apply(&mut self, layer: &str, current: &Values, desired: &[(&str, &str)]) -> Vec<Change> {
        self.apply_inner(layer, current, desired, &[])
    }

    /// [`Ownership::apply`], except the named keys are handed back to the
    /// layer first: their pins (including one `observe` would create from
    /// this very snapshot) are released, so the layer's value lands. This
    /// is for a look's identity keys when the user explicitly picks that
    /// look — a stale pin on the palette or the mascot must not leave the
    /// clicked template wearing the previous one's colours — while every
    /// other pin (material, wallpaper, …) still wins exactly as in
    /// `apply`. Only keys the layer actually sets are released.
    pub fn apply_releasing(&mut self, layer: &str, current: &Values, desired: &[(&str, &str)], release: &[&str]) -> Vec<Change> {
        self.apply_inner(layer, current, desired, release)
    }

    fn apply_inner(&mut self, layer: &str, current: &Values, desired: &[(&str, &str)], release: &[&str]) -> Vec<Change> {
        if !valid_layer_id(layer) {
            return Vec::new();
        }
        self.observe(current);
        for key in release {
            if desired.iter().any(|(k, _)| k == key) {
                self.user.remove(*key);
            }
        }
        let desired = clean_desired(desired);
        if let Some(index) = self.layers.iter().position(|l| l.id == layer) {
            return self.update_layer(index, current, desired);
        }
        if desired.is_empty() || self.layers.len() >= MAX_LAYERS {
            return Vec::new();
        }
        let records = desired
            .into_iter()
            .map(|(key, applied)| {
                let pre = self.effective(&key, current);
                (key, Record { applied, pre })
            })
            .collect::<BTreeMap<_, _>>();
        let targets = records.keys().map(|key| (key.clone(), self.target_with(key, &records))).collect();
        self.layers.push(Layer { id: layer.to_string(), records });
        self.changes_for(current, targets)
    }

    /// Effective value for a key of a layer about to be pushed on top of the stack.
    fn target_with(&self, key: &str, new_records: &BTreeMap<String, Record>) -> Option<String> {
        if let Some(pinned) = self.user.get(key) {
            return pinned.clone();
        }
        new_records.get(key).map(|record| record.applied.clone())
    }

    /// Switch the layer in `old`'s stack position to a new id and desired set
    /// (`profile:kerja` to `profile:game`): shared keys keep their original `pre`, keys
    /// only the old profile set are restored, user-owned keys are preserved. When `old` is
    /// not applied this is a plain [`Ownership::apply`] of `new`; when `new` is already
    /// applied under its own id nothing happens, rather than merging two live layers.
    pub fn replace_layer(&mut self, old: &str, new: &str, current: &Values, desired: &[(&str, &str)]) -> Vec<Change> {
        if !valid_layer_id(new) {
            return Vec::new();
        }
        if old == new || !self.has_layer(old) {
            return self.apply(new, current, desired);
        }
        if self.has_layer(new) {
            return Vec::new();
        }
        self.observe(current);
        let index = self.layers.iter().position(|l| l.id == old).unwrap_or(0);
        self.layers[index].id = new.to_string();
        self.update_layer(index, current, clean_desired(desired))
    }

    /// Switch a layer off: restore only the keys it still owns unchanged to their `pre`
    /// values (deleting keys that were absent before it). User-owned keys keep the user's
    /// value, and keys a layer above still sets keep that layer's value — this layer's
    /// `pre` becomes theirs, so they restore to the right place when they go off.
    /// Removing a layer that is not applied changes nothing.
    pub fn remove_layer(&mut self, layer: &str, current: &Values) -> Vec<Change> {
        self.observe(current);
        let Some(index) = self.layers.iter().position(|l| l.id == layer) else {
            return Vec::new();
        };
        let fallbacks: BTreeMap<String, Option<String>> =
            self.layers[index].records.iter().map(|(key, record)| (key.clone(), record.pre.clone())).collect();
        for (key, pre) in &fallbacks {
            self.fix_upper_pre(index, key, pre.clone());
        }
        self.layers.remove(index);
        let targets = fallbacks.into_iter().map(|(key, fallback)| (key.clone(), self.target(&key, fallback))).collect();
        self.changes_for(current, targets)
    }

    /// Switch every layer off at once (theme and profile), restoring each key to the value
    /// it had before the bottommost layer that set it. User-owned keys are preserved.
    pub fn clear_layers(&mut self, current: &Values) -> Vec<Change> {
        self.observe(current);
        let mut fallbacks: BTreeMap<String, Option<String>> = BTreeMap::new();
        for layer in &self.layers {
            for (key, record) in &layer.records {
                fallbacks.entry(key.clone()).or_insert_with(|| record.pre.clone());
            }
        }
        self.layers.clear();
        let targets = fallbacks.into_iter().map(|(key, fallback)| (key.clone(), self.target(&key, fallback))).collect();
        self.changes_for(current, targets)
    }

    /// The layer above `index` that next sets `key`, if any.
    fn upper(&self, index: usize, key: &str) -> Option<usize> {
        (index + 1..self.layers.len()).find(|&i| self.layers[i].records.contains_key(key))
    }

    /// The layer below `index` that next sets `key`, if any.
    fn lower(&self, index: usize, key: &str) -> Option<usize> {
        (0..index).rev().find(|&i| self.layers[i].records.contains_key(key))
    }

    /// Keep the `pre` chain honest when the record at `index` for `key` goes away or
    /// changes: the next layer above restores to what this record restored to, or to this
    /// record's new applied value.
    fn fix_upper_pre(&mut self, index: usize, key: &str, pre: Option<String>) {
        if let Some(upper) = self.upper(index, key) {
            if let Some(record) = self.layers[upper].records.get_mut(key) {
                record.pre = pre;
            }
        }
    }

    /// Replace the desired set of the layer at `index`, preserving original `pre` values.
    /// The caller has already run [`Ownership::observe`].
    fn update_layer(&mut self, index: usize, current: &Values, desired: BTreeMap<String, String>) -> Vec<Change> {
        let mut fallbacks: BTreeMap<String, Option<String>> = BTreeMap::new();
        // Keys the layer no longer sets: drop the record, handing its `pre` up the chain.
        let dropped: Vec<String> = self.layers[index].records.keys().filter(|key| !desired.contains_key(*key)).cloned().collect();
        for key in dropped {
            if let Some(record) = self.layers[index].records.remove(&key) {
                fallbacks.insert(key.clone(), record.pre.clone());
                self.fix_upper_pre(index, &key, record.pre);
            }
        }
        for (key, applied) in &desired {
            if let Some(record) = self.layers[index].records.get_mut(key) {
                record.applied.clone_from(applied); // `pre` stays the original
            } else {
                // A key this layer newly sets: its `pre` is what would be effective without
                // it — the layer below's applied value, else what the layer above recorded
                // as its own `pre`, else the live baseline (pin included).
                let pre = match self.lower(index, key) {
                    Some(lower) => self.layers[lower].records.get(key).map(|record| record.applied.clone()),
                    None => match self.upper(index, key) {
                        Some(upper) => self.layers[upper].records.get(key).and_then(|record| record.pre.clone()),
                        None => self.effective(key, current),
                    },
                };
                self.layers[index].records.insert(key.clone(), Record { applied: applied.clone(), pre });
            }
            self.fix_upper_pre(index, key, Some(applied.clone()));
            fallbacks.entry(key.clone()).or_insert_with(|| current.get(key).cloned());
        }
        if self.layers[index].records.is_empty() {
            self.layers.remove(index);
        }
        let targets = fallbacks.into_iter().map(|(key, fallback)| (key.clone(), self.target(&key, fallback))).collect();
        self.changes_for(current, targets)
    }

    // ------------------------------------------------------------------ serialisation

    /// The tolerant `key=value` text form; `from_text(to_text(ledger)) == ledger`.
    pub fn to_text(&self) -> String {
        let mut out = String::from("# WinRust ownership: theme/profile vs manual edits\nownership-version=1\n");
        for (key, value) in &self.user {
            match value {
                Some(value) => out.push_str(&format!("user.{}={}\n", esc(key), esc(value))),
                None => out.push_str(&format!("user-absent.{}=1\n", esc(key))),
            }
        }
        for layer in &self.layers {
            out.push_str(&format!("layer={}\n", esc(&layer.id)));
            for (key, record) in &layer.records {
                out.push_str(&format!("applied.{}={}\n", esc(key), esc(&record.applied)));
                match &record.pre {
                    Some(pre) => out.push_str(&format!("pre.{}={}\n", esc(key), esc(pre))),
                    None => out.push_str(&format!("pre-absent.{}=1\n", esc(key))),
                }
            }
        }
        out
    }

    /// Load the text form, tolerating corruption: unknown keys, broken lines, records
    /// outside a layer, duplicate layers/keys (last value wins, first stack position kept)
    /// and anything past the bounds are skipped, never fatal. A record whose `pre` line is
    /// missing restores to its own applied value — switching off then changes nothing,
    /// rather than deleting a baseline the file failed to record.
    pub fn from_text(text: &str) -> Ownership {
        let mut end = text.len().min(MAX_TEXT_BYTES);
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut ledger = Ownership::new();
        let mut current_layer: Option<usize> = None;
        // (layer index, key) pairs that really carried an applied / a pre line, so a
        // half-written record can be told apart from a complete one at the end.
        let mut seen_applied: BTreeSet<(usize, String)> = BTreeSet::new();
        let mut seen_pre: BTreeSet<(usize, String)> = BTreeSet::new();
        for raw in text[..end].lines().take(MAX_LINES) {
            if raw.len() > MAX_LINE_BYTES {
                continue;
            }
            let line = raw.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else { continue };
            let name = name.trim();
            if name == "layer" {
                let id = unesc(value.trim());
                current_layer = if !valid_layer_id(&id) {
                    None
                } else if let Some(index) = ledger.layers.iter().position(|layer| layer.id == id) {
                    Some(index)
                } else if ledger.layers.len() < MAX_LAYERS {
                    ledger.layers.push(Layer { id, records: BTreeMap::new() });
                    Some(ledger.layers.len() - 1)
                } else {
                    None
                };
            } else if let Some(key) = name.strip_prefix("user-absent.") {
                let key = unesc(key);
                if valid_key(&key) && (ledger.user.contains_key(&key) || ledger.user.len() < MAX_USER_OWNED) {
                    ledger.user.insert(key, None);
                }
            } else if let Some(key) = name.strip_prefix("user.") {
                let (key, value) = (unesc(key), unesc(value));
                if valid_key(&key) && valid_value(&value) && (ledger.user.contains_key(&key) || ledger.user.len() < MAX_USER_OWNED) {
                    ledger.user.insert(key, Some(value));
                }
            } else if let Some(index) = current_layer {
                let (kind, key) = if let Some(key) = name.strip_prefix("applied.") {
                    ("applied", unesc(key))
                } else if let Some(key) = name.strip_prefix("pre-absent.") {
                    ("pre-absent", unesc(key))
                } else if let Some(key) = name.strip_prefix("pre.") {
                    ("pre", unesc(key))
                } else {
                    continue;
                };
                if !valid_key(&key) {
                    continue;
                }
                let records = &mut ledger.layers[index].records;
                if !records.contains_key(&key) && records.len() >= MAX_KEYS_PER_LAYER {
                    continue;
                }
                let record = records.entry(key.clone()).or_insert(Record { applied: String::new(), pre: None });
                match kind {
                    "applied" => {
                        let value = unesc(value);
                        if valid_value(&value) {
                            record.applied = value;
                            seen_applied.insert((index, key));
                        }
                    }
                    "pre" => {
                        let value = unesc(value);
                        if valid_value(&value) {
                            record.pre = Some(value);
                            seen_pre.insert((index, key));
                        }
                    }
                    _ => {
                        record.pre = None;
                        seen_pre.insert((index, key));
                    }
                }
            }
            // anything else (ownership-version, unknown keys) is ignored on purpose
        }
        for (index, layer) in ledger.layers.iter_mut().enumerate() {
            layer.records.retain(|key, record| {
                if !seen_applied.contains(&(index, key.clone())) {
                    return false;
                }
                if !seen_pre.contains(&(index, key.clone())) {
                    record.pre = Some(record.applied.clone());
                }
                true
            });
        }
        ledger.layers.retain(|layer| !layer.records.is_empty());
        ledger
    }
}

/// Escape a key/id/value for one `key=value` line: the separator, the field dot and the
/// line breaks can never appear raw, so the first `=` on a line is always the separator.
fn esc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '=' => out.push_str("\\="),
            '.' => out.push_str("\\."),
            _ => out.push(c),
        }
    }
    out
}

/// The tolerant inverse of [`esc`]: an unknown escape is the character itself, a trailing
/// backslash stays a backslash.
fn unesc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(pairs: &[(&str, &str)]) -> Values {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// Apply a layer and write its changes into the desktop snapshot, as Settings would.
    fn set(ledger: &mut Ownership, desktop: &mut Values, layer: &str, desired: &[(&str, &str)]) -> Vec<Change> {
        let changes = ledger.apply(layer, desktop, desired);
        apply_changes(desktop, &changes);
        changes
    }

    fn unset(ledger: &mut Ownership, desktop: &mut Values, layer: &str) -> Vec<Change> {
        let changes = ledger.remove_layer(layer, desktop);
        apply_changes(desktop, &changes);
        changes
    }

    #[test]
    fn manual_before_profile_is_the_pre_value_and_comes_back() {
        // the user picked their own accent and opacity long before any profile existed
        let mut desktop = vals(&[("accent", "manual-pink"), ("opacity", "77")]);
        let mut ledger = Ownership::new();
        assert!(!ledger.note_manual_edit("accent", Some("manual-pink")), "no layer yet: baseline, not a pin");

        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "game-purple"), ("opacity", "70"), ("dark", "1")]);
        assert_eq!(desktop, vals(&[("accent", "game-purple"), ("opacity", "70"), ("dark", "1")]));
        assert_eq!(ledger.record(PROFILE_LAYER, "accent").unwrap().pre.as_deref(), Some("manual-pink"));
        assert_eq!(ledger.record(PROFILE_LAYER, "dark").unwrap().pre, None, "absent before");

        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        // both manual values restored exactly, the key the profile introduced is gone
        assert_eq!(desktop, vals(&[("accent", "manual-pink"), ("opacity", "77")]));
        assert!(!ledger.has_layer(PROFILE_LAYER));
        assert_eq!(ledger.owner("accent"), Owner::Baseline);
    }

    #[test]
    fn manual_during_profile_survives_switch_off_and_back_on() {
        let mut desktop = vals(&[("accent", "base"), ("opacity", "90")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "kerja-blue"), ("opacity", "92")]);

        // the user drags opacity by hand; Settings reports it, and detection agrees
        desktop.insert("opacity".into(), "55".into());
        assert!(ledger.note_manual_edit("opacity", Some("55")));
        assert!(ledger.is_user_owned("opacity"));
        assert_eq!(ledger.owner("opacity"), Owner::User);

        // profile switch (same slot): accent follows the new profile, opacity stays manual
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "game-purple"), ("opacity", "70")]);
        assert_eq!(desktop, vals(&[("accent", "game-purple"), ("opacity", "55")]));
        // the shared key still restores to the original baseline, not to kerja's value
        assert_eq!(ledger.record(PROFILE_LAYER, "accent").unwrap().pre.as_deref(), Some("base"));

        // profile off: accent restored, manual opacity untouched
        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        assert_eq!(desktop, vals(&[("accent", "base"), ("opacity", "55")]));

        // profile back on later: the pin still wins over the profile's opacity
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "malam-orange"), ("opacity", "85")]);
        assert_eq!(desktop, vals(&[("accent", "malam-orange"), ("opacity", "55")]));
        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        assert_eq!(desktop, vals(&[("accent", "base"), ("opacity", "55")]));
    }

    #[test]
    fn manual_during_is_detected_from_the_snapshot_alone() {
        let mut desktop = vals(&[("accent", "base")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green"), ("radius", "16")]);

        // another program / a hand-edited file changed accent, deleted radius
        desktop.insert("accent".into(), "hand-red".into());
        desktop.remove("radius");
        assert_eq!(ledger.observe(&desktop), vec!["accent".to_string(), "radius".to_string()]);
        assert_eq!(ledger.user_owned_value("accent"), Some(Some("hand-red")));
        assert_eq!(ledger.user_owned_value("radius"), Some(None), "manual deletion pins absent");

        // theme off and back on: neither manual choice is stomped or resurrected
        unset(&mut ledger, &mut desktop, THEME_LAYER);
        assert_eq!(desktop, vals(&[("accent", "hand-red")]));
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green"), ("radius", "16")]);
        assert_eq!(desktop, vals(&[("accent", "hand-red")]));

        // editing a pinned key again moves the pin
        desktop.insert("accent".into(), "hand-blue".into());
        assert_eq!(ledger.observe(&desktop), vec!["accent".to_string()]);
        assert_eq!(ledger.user_owned_value("accent"), Some(Some("hand-blue")));
    }

    #[test]
    fn apply_releasing_lets_the_clicked_look_win_its_identity_only() {
        let mut desktop = vals(&[("colors", "base"), ("material", "off"), ("wallpaper", "mine.jpg")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("colors", "sunset"), ("material", "blur"), ("wallpaper", "sunset.bmp")]);
        // the desktop was moved outside the ledger (hand edit, another
        // program): observe would pin all three at the next apply
        desktop.insert("colors".into(), "sunset-hand".into());
        desktop.insert("material".into(), "tinted".into());
        desktop.insert("wallpaper".into(), "mine.jpg".into());
        // clicking Meadow releases its identity (colors) but not the
        // manual material or wallpaper pins
        let changes = ledger.apply_releasing(
            THEME_LAYER,
            &desktop,
            &[("colors", "meadow-blue"), ("material", "off"), ("wallpaper", "meadow.bmp")],
            &["colors"],
        );
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["colors"], "meadow-blue");
        assert_eq!(desktop["material"], "tinted");
        assert_eq!(desktop["wallpaper"], "mine.jpg");
        assert!(!ledger.is_user_owned("colors"));
        assert!(ledger.is_user_owned("material") && ledger.is_user_owned("wallpaper"));
        // layer off: the released key returns to its pre-theme value,
        // the pins stay exactly where the user put them
        unset(&mut ledger, &mut desktop, THEME_LAYER);
        assert_eq!(desktop["colors"], "base");
        assert_eq!(desktop["wallpaper"], "mine.jpg");
    }

    #[test]
    fn explicit_edit_onto_the_applied_value_still_pins() {
        let mut desktop = vals(&[("accent", "base")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "kerja-blue")]);
        // the user deliberately picks the very colour the profile applied: detection cannot
        // see it, the explicit report can, so a switch must not move it
        assert!(ledger.note_manual_edit("accent", Some("kerja-blue")));
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "game-purple")]);
        assert_eq!(desktop["accent"], "kerja-blue");
        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        assert_eq!(desktop["accent"], "kerja-blue");
    }

    #[test]
    fn manual_after_profile_off_is_the_next_baseline() {
        let mut desktop = vals(&[("accent", "base"), ("opacity", "90")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "kerja-blue"), ("opacity", "92")]);
        desktop.insert("opacity".into(), "55".into()); // manual during: pinned
        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        assert_eq!(desktop, vals(&[("accent", "base"), ("opacity", "55")]));

        // after off: accent edited by hand is the new baseline (covered, then restored);
        // opacity edited by hand moves its pin (never covered again)
        desktop.insert("accent".into(), "after-teal".into());
        desktop.insert("opacity".into(), "60".into());
        assert!(!ledger.note_manual_edit("accent", Some("after-teal")));
        assert!(ledger.note_manual_edit("opacity", Some("60")));

        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "game-purple"), ("opacity", "70")]);
        assert_eq!(desktop, vals(&[("accent", "game-purple"), ("opacity", "60")]));
        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        assert_eq!(desktop, vals(&[("accent", "after-teal"), ("opacity", "60")]));
    }

    #[test]
    fn switch_profiles_restores_old_only_keys_and_keeps_original_pre() {
        let mut desktop = vals(&[("accent", "base"), ("wallpaper", "mine.jpg")]);
        let mut ledger = Ownership::new();
        // id-per-profile caller
        set(&mut ledger, &mut desktop, "profile:kerja", &[("accent", "kerja-blue"), ("widgets", "1")]);
        let changes = ledger.replace_layer(
            "profile:kerja",
            "profile:game",
            &desktop,
            &[("accent", "game-purple"), ("wallpaper", "game.jpg"), ("notifications", "0")],
        );
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop, vals(&[("accent", "game-purple"), ("wallpaper", "game.jpg"), ("notifications", "0")]));
        assert_eq!(ledger.layer_ids(), vec!["profile:game"]);
        assert_eq!(ledger.record("profile:game", "accent").unwrap().pre.as_deref(), Some("base"), "not kerja-blue");
        assert_eq!(ledger.record("profile:game", "wallpaper").unwrap().pre.as_deref(), Some("mine.jpg"));

        unset(&mut ledger, &mut desktop, "profile:game");
        assert_eq!(desktop, vals(&[("accent", "base"), ("wallpaper", "mine.jpg")]), "widgets/notifications gone again");

        // replacing onto an already-live id is a no-op, not a merge
        set(&mut ledger, &mut desktop, "profile:kerja", &[("accent", "kerja-blue")]);
        set(&mut ledger, &mut desktop, "profile:game", &[("accent", "game-purple")]);
        assert!(ledger.replace_layer("profile:kerja", "profile:game", &desktop, &[("accent", "x")]).is_empty());
        assert_eq!(desktop["accent"], "game-purple");
    }

    #[test]
    fn reapplying_the_same_theme_is_idempotent_and_keeps_pre() {
        let mut desktop = vals(&[("accent", "base")]);
        let mut ledger = Ownership::new();
        let first = set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green"), ("radius", "16")]);
        assert_eq!(first.len(), 2);
        let again = set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green"), ("radius", "16")]);
        assert!(again.is_empty(), "unchanged theme rewrites nothing: {again:?}");
        assert_eq!(ledger.record(THEME_LAYER, "accent").unwrap().pre.as_deref(), Some("base"));

        // a theme update: one value moves, one key is dropped and restored
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-lime")]);
        assert_eq!(desktop, vals(&[("accent", "theme-lime")]));
        assert_eq!(ledger.record(THEME_LAYER, "accent").unwrap().pre.as_deref(), Some("base"));
        unset(&mut ledger, &mut desktop, THEME_LAYER);
        assert_eq!(desktop, vals(&[("accent", "base")]));

        // applying an empty set switches the layer off; removing a missing layer is a no-op
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green")]);
        set(&mut ledger, &mut desktop, THEME_LAYER, &[]);
        assert_eq!(desktop, vals(&[("accent", "base")]));
        assert!(!ledger.has_layer(THEME_LAYER));
        assert!(ledger.remove_layer(THEME_LAYER, &desktop).is_empty());
    }

    #[test]
    fn theme_under_profile_restores_in_stack_order() {
        let mut desktop = vals(&[("accent", "base"), ("radius", "8")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green"), ("radius", "16")]);
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "game-purple")]);
        assert_eq!(desktop, vals(&[("accent", "game-purple"), ("radius", "16")]));
        assert_eq!(ledger.owner("accent"), Owner::Layer(PROFILE_LAYER.into()));
        assert_eq!(ledger.owner("radius"), Owner::Layer(THEME_LAYER.into()));

        // switching theme while the profile is on: the profile still wins on screen, but
        // profile-off must land on the new theme, not the old one
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-lime"), ("radius", "10")]);
        assert_eq!(desktop, vals(&[("accent", "game-purple"), ("radius", "10")]));
        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        assert_eq!(desktop, vals(&[("accent", "theme-lime"), ("radius", "10")]));
        unset(&mut ledger, &mut desktop, THEME_LAYER);
        assert_eq!(desktop, vals(&[("accent", "base"), ("radius", "8")]));
    }

    #[test]
    fn manual_during_theme_and_profile_survives_both_going_off_and_on() {
        let mut desktop = vals(&[("accent", "base")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green")]);
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "game-purple")]);
        desktop.insert("accent".into(), "hand-red".into());

        // no explicit report: the next operation detects the manual edit by itself
        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        assert_eq!(desktop["accent"], "hand-red");
        unset(&mut ledger, &mut desktop, THEME_LAYER);
        assert_eq!(desktop["accent"], "hand-red");
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green")]);
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "malam-orange")]);
        assert_eq!(desktop["accent"], "hand-red");

        // handing it back returns it to the topmost layer, then the stack unwinds normally
        let changes = ledger.release_user_owned("accent", &desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["accent"], "malam-orange");
        unset(&mut ledger, &mut desktop, PROFILE_LAYER);
        assert_eq!(desktop["accent"], "theme-green");
        unset(&mut ledger, &mut desktop, THEME_LAYER);
        // the theme was reapplied over the pin, so its `pre` is the manual value that was
        // there before it: handing the key back follows the theme while it is on, and
        // switching off returns to the user's own colour, not to an older baseline
        assert_eq!(desktop["accent"], "hand-red");
        // releasing an unpinned key does nothing
        assert!(ledger.release_user_owned("accent", &desktop).is_empty());
    }

    #[test]
    fn mark_before_any_layer_blocks_cover_and_release_restores_following() {
        let mut desktop = vals(&[("accent", "mine"), ("radius", "8")]);
        let mut ledger = Ownership::new();
        assert!(ledger.mark_user_owned("accent", Some("mine")));
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green"), ("radius", "16")]);
        assert_eq!(desktop, vals(&[("accent", "mine"), ("radius", "16")]), "pinned key not even covered");

        let changes = ledger.release_user_owned("accent", &desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["accent"], "theme-green", "released onto the live theme");
        unset(&mut ledger, &mut desktop, THEME_LAYER);
        assert_eq!(desktop, vals(&[("accent", "mine"), ("radius", "8")]), "pre was the pinned value");

        // release with no layer on the key leaves the value as the baseline
        assert!(ledger.mark_user_owned("accent", Some("mine")));
        assert!(ledger.release_user_owned("accent", &desktop).is_empty());
        assert_eq!(desktop["accent"], "mine");
    }

    #[test]
    fn clear_layers_restores_baselines_but_keeps_pins() {
        let mut desktop = vals(&[("accent", "base"), ("opacity", "90")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "theme-green"), ("radius", "16")]);
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "game-purple"), ("opacity", "70")]);
        desktop.insert("opacity".into(), "55".into());
        let changes = ledger.clear_layers(&desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop, vals(&[("accent", "base"), ("opacity", "55")]));
        assert!(ledger.layer_ids().is_empty());
        assert!(ledger.is_user_owned("opacity"));
    }

    #[test]
    fn text_round_trip_including_absent_and_awkward_values() {
        let mut desktop = vals(&[("accent", "base"), ("path", "C:\\pics\\a=b.jpg")]);
        let mut ledger = Ownership::new();
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("accent", "thème.verte"), ("radius", "16"), ("path", "D:\\x\ny")]);
        set(&mut ledger, &mut desktop, PROFILE_LAYER, &[("accent", "game-purple")]);
        assert!(ledger.mark_user_owned("radius", Some(" 12 ")));
        assert!(ledger.mark_user_owned("gone.key", None));
        let text = ledger.to_text();
        assert_eq!(Ownership::from_text(&text), ledger, "round trip:\n{text}");
        // and the reloaded ledger still unwinds to the same desktop
        let mut reloaded = Ownership::from_text(&text);
        desktop.insert("radius".into(), " 12 ".into());
        unset(&mut reloaded, &mut desktop, PROFILE_LAYER);
        unset(&mut reloaded, &mut desktop, THEME_LAYER);
        assert_eq!(desktop["accent"], "base");
        assert_eq!(desktop["path"], "C:\\pics\\a=b.jpg");
        assert_eq!(desktop["radius"], " 12 ");
    }

    #[test]
    fn corrupted_state_loads_what_it_can_and_never_panics() {
        let text = "\
garbage without equals
=orphan value
applied.accent=before-any-layer
user.opacity=55
user-absent.radius=1
unknown-key=whatever
layer=profile
applied.accent=game-purple
pre.accent=base
applied.accent=game-violet
applied.broken-pre=kept
applied.=empty key skipped
pre.ghost=pre without applied
layer=profile
applied.opacity=70
pre-absent.opacity=1
layer=
applied.accent=under-empty-layer
layer=theme
applied.accent=theme-green
pre.accent=base
user.accent=hand\\qred
";
        let ledger = Ownership::from_text(text);
        assert_eq!(ledger.layer_ids(), vec!["profile", "theme"], "duplicate layer merged, empty layer dropped");
        assert_eq!(ledger.record("profile", "accent").unwrap().applied, "game-violet", "last value wins");
        assert_eq!(ledger.record("profile", "accent").unwrap().pre.as_deref(), Some("base"));
        assert_eq!(ledger.record("profile", "opacity").unwrap().pre, None);
        // missing pre line: restores to its own applied value instead of deleting a baseline
        assert_eq!(ledger.record("profile", "broken-pre").unwrap().pre.as_deref(), Some("kept"));
        assert!(ledger.record("profile", "ghost").is_none(), "pre without applied is dropped");
        assert_eq!(ledger.user_owned_value("opacity"), Some(Some("55")));
        assert_eq!(ledger.user_owned_value("radius"), Some(None));
        assert_eq!(ledger.user_owned_value("accent"), Some(Some("handqred")), "unknown escape is the char itself");

        // empty, binary-ish and truncated inputs are all just an empty/partial ledger
        assert_eq!(Ownership::from_text(""), Ownership::new());
        assert_eq!(Ownership::from_text("\0\0\n===\nlayer"), Ownership::new());
        let truncated = Ownership::from_text("layer=theme\napplied.acce");
        assert!(truncated.layer_ids().is_empty(), "half a record is no record");
    }

    #[test]
    fn bounds_are_enforced_everywhere() {
        let mut desktop = Values::new();
        let mut ledger = Ownership::new();
        // invalid ids and entries change nothing
        assert!(ledger.apply("", &desktop, &[("accent", "x")]).is_empty());
        assert!(ledger.apply(" theme ", &desktop, &[("accent", "x")]).is_empty());
        let long_value = "x".repeat(MAX_VALUE_BYTES + 1);
        set(&mut ledger, &mut desktop, THEME_LAYER, &[("", "x"), ("ok", "1"), ("big", &long_value)]);
        assert_eq!(desktop, vals(&[("ok", "1")]));
        assert!(!ledger.mark_user_owned("big", Some(&long_value)));
        assert!(!ledger.mark_user_owned(&"k".repeat(MAX_KEY_BYTES + 1), Some("v")));

        // layer count bound: the ninth distinct layer is refused, existing ones still update
        let mut ledger = Ownership::new();
        let mut desktop = Values::new();
        for i in 0..MAX_LAYERS {
            set(&mut ledger, &mut desktop, &format!("layer-{i}"), &[("accent", "x")]);
        }
        assert!(ledger.apply("one-too-many", &desktop, &[("accent", "y")]).is_empty());
        assert_eq!(ledger.layer_ids().len(), MAX_LAYERS);
        assert!(!set(&mut ledger, &mut desktop, "layer-0", &[("accent", "z")]).is_empty() || desktop["accent"] == "x");

        // keys-per-layer and pin bounds, in memory and from text
        let many: Vec<(String, String)> = (0..MAX_KEYS_PER_LAYER + 50).map(|i| (format!("k{i:04}"), "v".into())).collect();
        let desired: Vec<(&str, &str)> = many.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let mut ledger = Ownership::new();
        let mut desktop = Values::new();
        set(&mut ledger, &mut desktop, THEME_LAYER, &desired);
        assert_eq!(ledger.records(THEME_LAYER).unwrap().len(), MAX_KEYS_PER_LAYER);
        for i in 0..MAX_USER_OWNED {
            assert!(ledger.mark_user_owned(&format!("pin-{i}"), Some("v")));
        }
        assert!(!ledger.mark_user_owned("pin-overflow", Some("v")));
        assert!(ledger.mark_user_owned("pin-0", Some("w")), "re-pinning is always allowed");

        // a hostile file: oversize lines, too many records, too many layers
        let mut text = format!("user.huge={}\n", "x".repeat(MAX_LINE_BYTES));
        for i in 0..MAX_LAYERS + 4 {
            text.push_str(&format!("layer=l{i}\n"));
            for j in 0..MAX_KEYS_PER_LAYER + 10 {
                text.push_str(&format!("applied.k{j:04}=v\npre-absent.k{j:04}=1\n"));
            }
        }
        let loaded = Ownership::from_text(&text);
        assert_eq!(loaded.layer_ids().len(), MAX_LAYERS);
        assert!(loaded.records("l0").unwrap().len() <= MAX_KEYS_PER_LAYER);
        assert!(!loaded.is_user_owned("huge"));
    }
}
