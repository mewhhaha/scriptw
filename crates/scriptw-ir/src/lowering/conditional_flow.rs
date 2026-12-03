//! Captured branch facts and their authoritative conservative join algebra.

use std::borrow::Borrow;
use std::collections::{btree_map, btree_set};
use std::iter::Peekable;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU64, Ordering};

use super::catalog_overlay::CatalogIter;
use super::*;

static NEXT_FACT_VERSION: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_fact_version() -> u64 {
    NEXT_FACT_VERSION.fetch_add(1, Ordering::Relaxed)
}

/// Copy-on-write wrapper for flow-sensitive sets and maps whose join is
/// unconditionally idempotent (`x join x == x`).
#[derive(Debug)]
pub(super) struct SharedFact<T> {
    inner: Arc<T>,
    version: u64,
}

impl<T> Clone for SharedFact<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            version: self.version,
        }
    }
}

impl<T: Default> Default for SharedFact<T> {
    fn default() -> Self {
        Self {
            inner: Arc::new(T::default()),
            version: next_fact_version(),
        }
    }
}

impl<T: PartialEq> PartialEq for SharedFact<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || *self.inner == *other.inner
    }
}

impl<T: Eq> Eq for SharedFact<T> {}

impl<T> SharedFact<T> {
    pub(super) fn new(value: T) -> Self {
        Self {
            inner: Arc::new(value),
            version: next_fact_version(),
        }
    }

    pub(super) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub(super) fn version(&self) -> u64 {
        self.version
    }
}

impl<T> Deref for SharedFact<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.inner
    }
}

impl<T: Clone> DerefMut for SharedFact<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner)
    }
}

impl<T: Ord + Clone> SharedFact<BTreeSet<T>> {
    pub(super) fn union_assign(&mut self, other: &Self) {
        if self.ptr_eq(other) || other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other.clone();
            return;
        }
        for item in other.iter() {
            if !self.contains(item) {
                self.insert(item.clone());
            }
        }
    }

    pub(super) fn insert(&mut self, value: T) -> bool {
        if self.inner.contains(&value) {
            return false;
        }
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).insert(value)
    }

    pub(super) fn remove<Q>(&mut self, value: &Q) -> bool
    where
        T: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        if !self.inner.contains(value) {
            return false;
        }
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).remove(value)
    }

    pub(super) fn clear(&mut self) {
        if self.inner.is_empty() {
            return;
        }
        self.inner = Arc::new(BTreeSet::new());
        self.version = next_fact_version();
    }
}

impl<T: Ord + Clone> Extend<T> for SharedFact<BTreeSet<T>> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        for item in iter {
            self.insert(item);
        }
    }
}

impl<T: Clone> IntoIterator for SharedFact<BTreeSet<T>> {
    type Item = T;
    type IntoIter = btree_set::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        Arc::unwrap_or_clone(self.inner).into_iter()
    }
}

impl<'a, T> IntoIterator for &'a SharedFact<BTreeSet<T>> {
    type Item = &'a T;
    type IntoIter = btree_set::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.iter()
    }
}

impl<K: Ord + Clone, V: Clone + PartialEq> SharedFact<BTreeMap<K, V>> {
    pub(super) fn insert(&mut self, key: K, value: V) -> Option<V> {
        if self.inner.get(&key) == Some(&value) {
            return Some(value);
        }
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).insert(key, value)
    }

    pub(super) fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        if !self.inner.contains_key(key) {
            return None;
        }
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).remove(key)
    }

    pub(super) fn clear(&mut self) {
        if self.inner.is_empty() {
            return;
        }
        self.inner = Arc::new(BTreeMap::new());
        self.version = next_fact_version();
    }
}

impl<'a, K, V> IntoIterator for &'a SharedFact<BTreeMap<K, V>> {
    type Item = (&'a K, &'a V);
    type IntoIter = btree_map::Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.iter()
    }
}

/// Copy-on-write wrapper around [`StaticStringBindingFacts`].
pub(super) struct SharedStaticStringBindingFacts {
    inner: Arc<StaticStringBindingFacts>,
    known_empty: bool,
    version: u64,
}

impl Clone for SharedStaticStringBindingFacts {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            known_empty: self.known_empty,
            version: self.version,
        }
    }
}

impl Default for SharedStaticStringBindingFacts {
    fn default() -> Self {
        Self {
            inner: Arc::new(StaticStringBindingFacts::default()),
            known_empty: true,
            version: next_fact_version(),
        }
    }
}

impl SharedStaticStringBindingFacts {
    pub(super) fn version(&self) -> u64 {
        self.version
    }

    pub(super) fn get(&self, binding: &BindingInfo) -> Option<&String> {
        if self.known_empty {
            return None;
        }
        self.inner.get(binding)
    }

    pub(super) fn contains_storage_name(&self, storage_name: &str) -> bool {
        !self.known_empty && self.inner.contains_storage_name(storage_name)
    }

    pub(super) fn insert(&mut self, binding: &BindingInfo, value: String) {
        if !self.known_empty && self.inner.get(binding) == Some(&value) {
            return;
        }
        Arc::make_mut(&mut self.inner).insert(binding, value);
        self.known_empty = false;
        self.version = next_fact_version();
    }

    pub(super) fn remove(&mut self, binding: &BindingInfo) {
        if self.known_empty || self.inner.get(binding).is_none() {
            return;
        }
        Arc::make_mut(&mut self.inner).remove(binding);
        self.version = next_fact_version();
    }

    pub(super) fn clear(&mut self) {
        if self.known_empty {
            return;
        }
        self.inner = Arc::new(StaticStringBindingFacts::default());
        self.known_empty = true;
        self.version = next_fact_version();
    }

    pub(super) fn equal_intersection(left: &Self, right: &Self) -> Self {
        if Arc::ptr_eq(&left.inner, &right.inner) {
            return left.clone();
        }
        if left.known_empty || right.known_empty {
            return Self::default();
        }
        Self {
            inner: Arc::new(StaticStringBindingFacts::equal_intersection(
                &left.inner,
                &right.inner,
            )),
            known_empty: false,
            version: next_fact_version(),
        }
    }
}

/// Copy-on-write map whose values are [`ValueInfo`] and therefore only admit
/// an O(1) self-join when every entry satisfies `value_info_joins_to_itself`.
#[derive(Debug)]
pub(super) struct SharedValueMap<K, V> {
    inner: Arc<BTreeMap<K, V>>,
    all_entries_self_idempotent: bool,
    version: u64,
}

impl<K, V> Clone for SharedValueMap<K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            all_entries_self_idempotent: self.all_entries_self_idempotent,
            version: self.version,
        }
    }
}

impl<K, V> Default for SharedValueMap<K, V> {
    fn default() -> Self {
        Self {
            inner: Arc::new(BTreeMap::new()),
            all_entries_self_idempotent: true,
            version: next_fact_version(),
        }
    }
}

impl<K, V> SharedValueMap<K, V> {
    pub(super) fn new_with_idempotent(
        map: BTreeMap<K, V>,
        all_entries_self_idempotent: bool,
    ) -> Self {
        Self {
            inner: Arc::new(map),
            all_entries_self_idempotent,
            version: next_fact_version(),
        }
    }

    pub(super) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub(super) fn all_entries_self_idempotent(&self) -> bool {
        self.all_entries_self_idempotent
    }

    pub(super) fn with_all_entries_self_idempotent(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            all_entries_self_idempotent: true,
            version: self.version,
        }
    }

    pub(super) fn version(&self) -> u64 {
        self.version
    }
}

impl<K, V> Deref for SharedValueMap<K, V> {
    type Target = BTreeMap<K, V>;

    fn deref(&self) -> &BTreeMap<K, V> {
        &self.inner
    }
}

impl<K: Clone, V: Clone> DerefMut for SharedValueMap<K, V> {
    fn deref_mut(&mut self) -> &mut BTreeMap<K, V> {
        self.all_entries_self_idempotent = false;
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner)
    }
}

impl<K: Ord + Clone> SharedValueMap<K, ValueInfo> {
    pub(super) fn insert(&mut self, key: K, value: ValueInfo) -> Option<ValueInfo> {
        if self.inner.get(&key) == Some(&value) {
            return Some(value);
        }
        let idempotent = ScriptLowerer::value_info_joins_to_itself(&value);
        self.all_entries_self_idempotent &= idempotent;
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).insert(key, value)
    }

    pub(super) fn remove<Q>(&mut self, key: &Q) -> Option<ValueInfo>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        if !self.inner.contains_key(key) {
            return None;
        }
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).remove(key)
    }

    pub(super) fn clear(&mut self) {
        if self.inner.is_empty() {
            return;
        }
        self.inner = Arc::new(BTreeMap::new());
        self.all_entries_self_idempotent = true;
        self.version = next_fact_version();
    }

    pub(super) fn retain(&mut self, f: impl FnMut(&K, &mut ValueInfo) -> bool) {
        if self.inner.is_empty() {
            return;
        }
        self.all_entries_self_idempotent = false;
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).retain(f);
    }
}

impl<'a, K, V> IntoIterator for &'a SharedValueMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = btree_map::Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.iter()
    }
}

/// Copy-on-write lexical scope frame. Unchanged outer scopes share their map
/// across conditional branches via `Arc::ptr_eq`.
#[derive(Debug)]
pub(super) struct SharedScope {
    inner: Arc<BTreeMap<String, BindingInfo>>,
    all_entries_self_idempotent: bool,
    version: u64,
}

impl Clone for SharedScope {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            all_entries_self_idempotent: self.all_entries_self_idempotent,
            version: self.version,
        }
    }
}

impl Default for SharedScope {
    fn default() -> Self {
        Self {
            inner: Arc::new(BTreeMap::new()),
            all_entries_self_idempotent: true,
            version: next_fact_version(),
        }
    }
}

impl SharedScope {
    pub(super) fn new_with_idempotent(
        map: BTreeMap<String, BindingInfo>,
        all_entries_self_idempotent: bool,
    ) -> Self {
        Self {
            inner: Arc::new(map),
            all_entries_self_idempotent,
            version: next_fact_version(),
        }
    }

    pub(super) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub(super) fn all_entries_self_idempotent(&self) -> bool {
        self.all_entries_self_idempotent
    }

    pub(super) fn with_all_entries_self_idempotent(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            all_entries_self_idempotent: true,
            version: self.version,
        }
    }

    pub(super) fn version(&self) -> u64 {
        self.version
    }

    pub(super) fn get_mut(&mut self, key: &str) -> Option<&mut BindingInfo> {
        if !self.inner.contains_key(key) {
            return None;
        }
        self.all_entries_self_idempotent = false;
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).get_mut(key)
    }

    pub(super) fn insert(&mut self, key: String, value: BindingInfo) -> Option<BindingInfo> {
        if self.inner.get(&key) == Some(&value) {
            return Some(value);
        }
        let idempotent = ScriptLowerer::binding_joins_to_itself(&value);
        self.all_entries_self_idempotent &= idempotent;
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).insert(key, value)
    }
}

impl Deref for SharedScope {
    type Target = BTreeMap<String, BindingInfo>;

    fn deref(&self) -> &BTreeMap<String, BindingInfo> {
        &self.inner
    }
}

impl DerefMut for SharedScope {
    fn deref_mut(&mut self) -> &mut BTreeMap<String, BindingInfo> {
        self.all_entries_self_idempotent = false;
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner)
    }
}

impl<'a> IntoIterator for &'a SharedScope {
    type Item = (&'a String, &'a BindingInfo);
    type IntoIter = btree_map::Iter<'a, String, BindingInfo>;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.iter()
    }
}

impl<'a> IntoIterator for &'a mut SharedScope {
    type Item = (&'a String, &'a mut BindingInfo);
    type IntoIter = btree_map::IterMut<'a, String, BindingInfo>;

    fn into_iter(self) -> Self::IntoIter {
        self.all_entries_self_idempotent = false;
        self.version = next_fact_version();
        Arc::make_mut(&mut self.inner).iter_mut()
    }
}

/// Two-layer copy-on-write map for `var_bindings`.
///
/// Cloning is O(1) when no per-branch overrides are pending. Writing a single
/// key while shared records only that key in `delta`, so joining two branches
/// with `k` mutations out of `N` bindings visits `O(k)` keys and flushes back
/// into `base` in place once the branch snapshots drop.
#[derive(Debug)]
pub(super) struct VarBindings {
    base: Arc<BTreeMap<String, VarBindingInfo>>,
    delta: BTreeMap<String, VarBindingInfo>,
    base_self_idempotent: bool,
    delta_self_idempotent: bool,
    heap_shapes_discarded: bool,
    version: u64,
}

impl Clone for VarBindings {
    fn clone(&self) -> Self {
        Self {
            base: Arc::clone(&self.base),
            delta: self.delta.clone(),
            base_self_idempotent: self.base_self_idempotent,
            delta_self_idempotent: self.delta_self_idempotent,
            heap_shapes_discarded: self.heap_shapes_discarded,
            version: self.version,
        }
    }
}

impl Default for VarBindings {
    fn default() -> Self {
        Self {
            base: Arc::new(BTreeMap::new()),
            delta: BTreeMap::new(),
            base_self_idempotent: true,
            delta_self_idempotent: true,
            heap_shapes_discarded: true,
            version: next_fact_version(),
        }
    }
}

impl VarBindings {
    pub(super) fn version(&self) -> u64 {
        self.version
    }

    pub(super) fn get(&self, key: &str) -> Option<&VarBindingInfo> {
        self.delta.get(key).or_else(|| self.base.get(key))
    }

    pub(super) fn contains_key(&self, key: &str) -> bool {
        self.delta.contains_key(key) || self.base.contains_key(key)
    }

    pub(super) fn get_mut(&mut self, key: &str) -> Option<&mut VarBindingInfo> {
        if !self.contains_key(key) {
            return None;
        }
        self.version = next_fact_version();
        self.heap_shapes_discarded = false;
        if self.delta.is_empty()
            && Arc::strong_count(&self.base) == 1
            && Arc::weak_count(&self.base) == 0
        {
            self.base_self_idempotent = false;
            return Arc::get_mut(&mut self.base)
                .expect("unique var_bindings base")
                .get_mut(key);
        }
        self.delta_self_idempotent = false;
        if !self.delta.contains_key(key) {
            let existing = self.base.get(key)?.clone();
            self.delta.insert(key.to_string(), existing);
        }
        self.delta.get_mut(key)
    }

    pub(super) fn insert(&mut self, key: String, value: VarBindingInfo) {
        if self.get(&key) == Some(&value) {
            return;
        }
        let idempotent = ScriptLowerer::var_binding_joins_to_itself(&value);
        if value.heap_shape.is_some() {
            self.heap_shapes_discarded = false;
        }
        self.version = next_fact_version();
        if self.delta.is_empty() {
            if let Some(base) = Arc::get_mut(&mut self.base) {
                self.base_self_idempotent &= idempotent;
                base.insert(key, value);
                return;
            }
        }
        self.delta_self_idempotent &= idempotent;
        self.delta.insert(key, value);
    }

    pub(super) fn insert_if_absent(&mut self, key: String, value: impl FnOnce() -> VarBindingInfo) {
        if !self.contains_key(&key) {
            self.insert(key, value());
        }
    }

    pub(super) fn flush_if_unique(&mut self) {
        if self.delta.is_empty() {
            return;
        }
        if let Some(base) = Arc::get_mut(&mut self.base) {
            let delta = std::mem::take(&mut self.delta);
            for (key, value) in delta {
                base.insert(key, value);
            }
            self.base_self_idempotent &= self.delta_self_idempotent;
            self.delta_self_idempotent = true;
        }
    }

    pub(super) fn discard_heap_shapes(&mut self) {
        if self.heap_shapes_discarded {
            return;
        }
        let keys = self
            .iter()
            .filter_map(|(name, binding)| binding.heap_shape.is_some().then(|| name.clone()))
            .collect::<Vec<_>>();
        if keys.is_empty() {
            self.heap_shapes_discarded = true;
            return;
        }
        let was_base_idempotent = self.base_self_idempotent;
        let was_delta_idempotent = self.delta_self_idempotent;
        for name in keys {
            if let Some(binding) = self.get_mut(&name) {
                binding.heap_shape = None;
            }
        }
        // Clearing `heap_shape` cannot break `value_info_joins_to_itself`.
        self.base_self_idempotent = was_base_idempotent;
        self.delta_self_idempotent = was_delta_idempotent;
        self.heap_shapes_discarded = true;
    }

    pub(super) fn edit_matching(
        &mut self,
        mut select: impl FnMut(&String, &VarBindingInfo) -> bool,
        mut edit: impl FnMut(&String, &mut VarBindingInfo),
    ) {
        let keys = self
            .iter()
            .filter_map(|(name, binding)| select(name, binding).then(|| name.clone()))
            .collect::<Vec<_>>();
        for name in keys {
            if let Some(binding) = self.get_mut(&name) {
                edit(&name, binding);
            }
        }
    }

    pub(super) fn iter(&self) -> VarBindingsIter<'_> {
        VarBindingsIter {
            base: self.base.iter().peekable(),
            delta: self.delta.iter().peekable(),
        }
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &String> {
        self.iter().map(|(key, _)| key)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &VarBindingInfo> {
        self.iter().map(|(_, value)| value)
    }
}

pub(super) struct VarBindingsIter<'a> {
    base: Peekable<btree_map::Iter<'a, String, VarBindingInfo>>,
    delta: Peekable<btree_map::Iter<'a, String, VarBindingInfo>>,
}

impl<'a> Iterator for VarBindingsIter<'a> {
    type Item = (&'a String, &'a VarBindingInfo);

    fn next(&mut self) -> Option<Self::Item> {
        let base = self.base.peek();
        let delta = self.delta.peek();
        let take_base = match (base, delta) {
            (Some((left, _)), Some((right, _))) => left < right,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => return None,
        };
        if take_base {
            return self.base.next();
        }
        if let (Some((left, _)), Some((right, _))) = (base, delta) {
            if left == right {
                let _ = self.base.next();
            }
        }
        self.delta.next()
    }
}

impl<'a> IntoIterator for &'a VarBindings {
    type Item = (&'a String, &'a VarBindingInfo);
    type IntoIter = VarBindingsIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[derive(Debug, Clone)]
enum GlobalDeltaEntry {
    Present(Arc<GlobalPropertyInfo>),
    Absent,
    /// Restored to the baseline recipe (shadows an entry in `base.changes`).
    Baseline,
}

/// Two-layer copy-on-write wrapper around `CatalogOverlay<GlobalPropertyInfo>`.
///
/// Cloning is O(1) when no per-branch overrides are pending. Mutating a single
/// key while shared with a branch snapshot inserts only that key into `delta`,
/// so `merge_global_properties` visits only the dirty keys when both branches
/// share `base`, and `flush_if_unique` folds `delta` back into `base` in place
/// once branch snapshots drop.
#[derive(Debug)]
pub(super) struct GlobalProperties {
    baseline: Option<&'static BTreeMap<String, GlobalPropertyInfo>>,
    base: Arc<CatalogOverlay<GlobalPropertyInfo>>,
    delta: BTreeMap<String, GlobalDeltaEntry>,
    base_self_idempotent: bool,
    delta_self_idempotent: bool,
    heap_shapes_discarded: bool,
    configurable_presence_forgotten: bool,
    version: u64,
}

impl Clone for GlobalProperties {
    fn clone(&self) -> Self {
        Self {
            baseline: self.baseline,
            base: Arc::clone(&self.base),
            delta: self.delta.clone(),
            base_self_idempotent: self.base_self_idempotent,
            delta_self_idempotent: self.delta_self_idempotent,
            heap_shapes_discarded: self.heap_shapes_discarded,
            configurable_presence_forgotten: self.configurable_presence_forgotten,
            version: self.version,
        }
    }
}

impl Default for GlobalProperties {
    fn default() -> Self {
        Self {
            baseline: None,
            base: Arc::new(CatalogOverlay::default()),
            delta: BTreeMap::new(),
            base_self_idempotent: true,
            delta_self_idempotent: true,
            heap_shapes_discarded: true,
            configurable_presence_forgotten: true,
            version: next_fact_version(),
        }
    }
}

impl PartialEq for GlobalProperties {
    fn eq(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.base, &other.base) && self.delta.is_empty() && other.delta.is_empty() {
            return true;
        }
        if self.same_baseline(other) {
            self.changed_keys()
                .chain(other.changed_keys())
                .all(|key| self.get(key) == other.get(key))
        } else {
            self.iter().eq(other.iter())
        }
    }
}

impl Eq for GlobalProperties {}

impl GlobalProperties {
    pub(super) fn new(baseline: &'static BTreeMap<String, GlobalPropertyInfo>) -> Self {
        Self {
            baseline: Some(baseline),
            base: Arc::new(CatalogOverlay::new(baseline)),
            delta: BTreeMap::new(),
            // Baseline catalog rows are verified self-idempotent by
            // `builtin_catalog::flow_tests`.
            base_self_idempotent: true,
            delta_self_idempotent: true,
            heap_shapes_discarded: false,
            configurable_presence_forgotten: false,
            version: next_fact_version(),
        }
    }

    pub(super) fn version(&self) -> u64 {
        self.version
    }

    /// Apply a row-wise transformation whose result on the original builtin
    /// catalog is already available. Only overrides need the same work again.
    pub(super) fn map_onto_baseline(
        &mut self,
        original: &'static BTreeMap<String, GlobalPropertyInfo>,
        mapped: &'static BTreeMap<String, GlobalPropertyInfo>,
        transform: impl Fn(&str, &GlobalPropertyInfo) -> Option<GlobalPropertyInfo>,
    ) {
        let changed_keys = if self
            .baseline
            .is_some_and(|base| std::ptr::eq(base, original))
        {
            self.changed_keys().collect::<Vec<_>>()
        } else {
            // A join can materialize all rows when its inputs have different
            // baselines. Include mapped keys so absent facts stay absent.
            self.keys().chain(mapped.keys()).collect()
        };
        let mut result = Self::new(mapped);
        for name in changed_keys {
            let current = self.get(name);
            let transformed = current.and_then(|property| transform(name, property));
            let value = transformed.as_ref().or(current);
            if mapped.get(name) != value {
                result.set_effective(name.clone(), value.cloned());
            }
        }
        *self = result;
    }

    pub(super) fn shares_base(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.base, &other.base)
    }

    pub(super) fn same_baseline(&self, other: &Self) -> bool {
        match (self.baseline, other.baseline) {
            (Some(left), Some(right)) => std::ptr::eq(left, right),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        }
    }

    pub(super) fn empty_changes(&self) -> Self {
        Self {
            baseline: self.baseline,
            base: Arc::new(self.base.empty_changes()),
            delta: BTreeMap::new(),
            base_self_idempotent: true,
            delta_self_idempotent: true,
            heap_shapes_discarded: self.baseline.is_none(),
            configurable_presence_forgotten: self.baseline.is_none(),
            version: next_fact_version(),
        }
    }

    fn base_has_change(&self, key: &str) -> bool {
        self.base.owned_change(key).is_some()
            || (self.baseline.is_some_and(|b| b.contains_key(key)) && self.base.get(key).is_none())
    }

    pub(super) fn get(&self, key: &str) -> Option<&GlobalPropertyInfo> {
        match self.delta.get(key) {
            Some(GlobalDeltaEntry::Present(value)) => Some(value.as_ref()),
            Some(GlobalDeltaEntry::Absent) => None,
            Some(GlobalDeltaEntry::Baseline) => self.baseline.and_then(|b| b.get(key)),
            None => self.base.get(key),
        }
    }

    pub(super) fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub(super) fn owned_change(&self, key: &str) -> Option<&GlobalPropertyInfo> {
        match self.delta.get(key) {
            Some(GlobalDeltaEntry::Present(value)) => Some(value.as_ref()),
            Some(GlobalDeltaEntry::Absent | GlobalDeltaEntry::Baseline) => None,
            None => self.base.owned_change(key),
        }
    }

    pub(super) fn shared_change(&self, key: &str) -> Option<&Arc<GlobalPropertyInfo>> {
        match self.delta.get(key) {
            Some(GlobalDeltaEntry::Present(value)) => Some(value),
            Some(GlobalDeltaEntry::Absent | GlobalDeltaEntry::Baseline) => None,
            None => self.base.shared_change(key),
        }
    }

    pub(super) fn get_mut(&mut self, key: &str) -> Option<&mut GlobalPropertyInfo> {
        if self.get(key).is_none() {
            return None;
        }
        self.version = next_fact_version();
        self.heap_shapes_discarded = false;
        self.configurable_presence_forgotten = false;
        if self.delta.is_empty()
            && Arc::strong_count(&self.base) == 1
            && Arc::weak_count(&self.base) == 0
        {
            self.base_self_idempotent = false;
            return Arc::get_mut(&mut self.base)
                .expect("unique var_bindings base")
                .get_mut(key);
        }
        self.delta_self_idempotent = false;
        match self.delta.get(key) {
            Some(GlobalDeltaEntry::Present(_)) => {}
            Some(GlobalDeltaEntry::Baseline) => {
                let current = self.baseline.and_then(|b| b.get(key))?.clone();
                self.delta.insert(
                    key.to_string(),
                    GlobalDeltaEntry::Present(Arc::new(current)),
                );
            }
            Some(GlobalDeltaEntry::Absent) => return None,
            None => {
                let current = self.base.get(key)?.clone();
                self.delta.insert(
                    key.to_string(),
                    GlobalDeltaEntry::Present(Arc::new(current)),
                );
            }
        }
        match self.delta.get_mut(key) {
            Some(GlobalDeltaEntry::Present(value)) => Some(Arc::make_mut(value)),
            _ => None,
        }
    }

    pub(super) fn insert(&mut self, key: String, value: GlobalPropertyInfo) {
        if self.owned_change(&key) == Some(&value) {
            return;
        }
        let idempotent = ScriptLowerer::value_info_joins_to_itself(&value.value_info);
        if value.value_info.heap_shape.is_some() {
            self.heap_shapes_discarded = false;
        }
        if value.configurable && value.proven_present {
            self.configurable_presence_forgotten = false;
        }
        self.version = next_fact_version();
        if self.delta.is_empty() {
            if let Some(base) = Arc::get_mut(&mut self.base) {
                self.base_self_idempotent &= idempotent;
                base.insert(key, value);
                return;
            }
        }
        self.delta_self_idempotent &= idempotent;
        self.delta
            .insert(key, GlobalDeltaEntry::Present(Arc::new(value)));
    }

    #[cfg(test)]
    pub(super) fn remove(&mut self, key: &str) -> Option<GlobalPropertyInfo> {
        let previous = self.get(key).cloned();
        self.version = next_fact_version();
        if self.delta.is_empty() {
            if let Some(base) = Arc::get_mut(&mut self.base) {
                return base.remove(key);
            }
        }
        if self.baseline.is_some_and(|b| b.contains_key(key)) {
            self.delta.insert(key.to_string(), GlobalDeltaEntry::Absent);
        } else if self.base_has_change(key) {
            self.delta
                .insert(key.to_string(), GlobalDeltaEntry::Baseline);
        } else {
            self.delta.remove(key);
        }
        previous
    }

    pub(super) fn set_effective_shared(&mut self, key: String, value: Arc<GlobalPropertyInfo>) {
        let idempotent = ScriptLowerer::value_info_joins_to_itself(&value.value_info);
        if value.value_info.heap_shape.is_some() {
            self.heap_shapes_discarded = false;
        }
        if value.configurable && value.proven_present {
            self.configurable_presence_forgotten = false;
        }
        self.version = next_fact_version();
        if self.delta.is_empty() {
            if let Some(base) = Arc::get_mut(&mut self.base) {
                self.base_self_idempotent &= idempotent;
                base.set_effective_shared(key, value);
                return;
            }
        }
        if self.baseline.and_then(|b| b.get(&key)) == Some(&*value) {
            if self.base_has_change(&key) {
                self.delta.insert(key, GlobalDeltaEntry::Baseline);
            } else {
                self.delta.remove(&key);
            }
        } else {
            self.delta_self_idempotent &= idempotent;
            self.delta.insert(key, GlobalDeltaEntry::Present(value));
        }
    }

    pub(super) fn set_effective(&mut self, key: String, value: Option<GlobalPropertyInfo>) {
        let idempotent = value
            .as_ref()
            .is_none_or(|info| ScriptLowerer::value_info_joins_to_itself(&info.value_info));
        if let Some(info) = &value {
            if info.value_info.heap_shape.is_some() {
                self.heap_shapes_discarded = false;
            }
            if info.configurable && info.proven_present {
                self.configurable_presence_forgotten = false;
            }
        }
        self.version = next_fact_version();
        if self.delta.is_empty() {
            if let Some(base) = Arc::get_mut(&mut self.base) {
                self.base_self_idempotent &= idempotent;
                base.set_effective(key, value);
                return;
            }
        }
        if self.baseline.and_then(|b| b.get(&key)) == value.as_ref() {
            if self.base_has_change(&key) {
                self.delta.insert(key, GlobalDeltaEntry::Baseline);
            } else {
                self.delta.remove(&key);
            }
        } else {
            self.delta_self_idempotent &= idempotent;
            match value {
                Some(info) => {
                    self.delta
                        .insert(key, GlobalDeltaEntry::Present(Arc::new(info)));
                }
                None => {
                    self.delta.insert(key, GlobalDeltaEntry::Absent);
                }
            }
        }
    }

    pub(super) fn flush_if_unique(&mut self) {
        if self.delta.is_empty() {
            return;
        }
        if let Some(base) = Arc::get_mut(&mut self.base) {
            let delta = std::mem::take(&mut self.delta);
            for (key, entry) in delta {
                match entry {
                    GlobalDeltaEntry::Present(value) => base.set_effective_shared(key, value),
                    GlobalDeltaEntry::Absent => base.set_effective(key, None),
                    GlobalDeltaEntry::Baseline => {
                        let orig = self.baseline.and_then(|b| b.get(&key)).cloned();
                        base.set_effective(key, orig);
                    }
                }
            }
            self.base_self_idempotent &= self.delta_self_idempotent;
            self.delta_self_idempotent = true;
        }
    }

    fn materialize_base_mut(&mut self) -> &mut CatalogOverlay<GlobalPropertyInfo> {
        let base = Arc::make_mut(&mut self.base);
        let delta = std::mem::take(&mut self.delta);
        for (key, entry) in delta {
            match entry {
                GlobalDeltaEntry::Present(value) => base.set_effective_shared(key, value),
                GlobalDeltaEntry::Absent => base.set_effective(key, None),
                GlobalDeltaEntry::Baseline => {
                    let orig = self.baseline.and_then(|b| b.get(&key)).cloned();
                    base.set_effective(key, orig);
                }
            }
        }
        self.base_self_idempotent &= self.delta_self_idempotent;
        self.delta_self_idempotent = true;
        base
    }

    pub(super) fn discard_heap_shapes(&mut self) {
        if self.heap_shapes_discarded {
            return;
        }
        if !self
            .iter()
            .any(|(_, property)| property.value_info.heap_shape.is_some())
        {
            self.heap_shapes_discarded = true;
            return;
        }
        self.version = next_fact_version();
        let was_idempotent = self.base_self_idempotent && self.delta_self_idempotent;
        let base = self.materialize_base_mut();
        base.replace_selected(
            IdempotentEdit::DiscardHeapShape,
            |_, property| property.value_info.heap_shape.is_some(),
            |_, property| property.without_heap_shape(),
        );
        // Clearing `heap_shape` cannot break `value_info_joins_to_itself`.
        self.base_self_idempotent = was_idempotent;
        self.delta_self_idempotent = true;
        self.heap_shapes_discarded = true;
    }

    pub(super) fn forget_configurable_presence(&mut self) {
        if self.configurable_presence_forgotten {
            return;
        }
        if !self
            .iter()
            .any(|(_, property)| property.configurable && property.proven_present)
        {
            self.configurable_presence_forgotten = true;
            return;
        }
        self.version = next_fact_version();
        let was_idempotent = self.base_self_idempotent && self.delta_self_idempotent;
        let base = self.materialize_base_mut();
        base.edit_selected(
            IdempotentEdit::ForgetConfigurablePresence,
            |_, property| property.configurable && property.proven_present,
            |_, property| property.proven_present = false,
        );
        self.base_self_idempotent = was_idempotent;
        self.delta_self_idempotent = true;
        self.configurable_presence_forgotten = true;
    }

    pub(super) fn edit_matching(
        &mut self,
        mut select: impl FnMut(&String, &GlobalPropertyInfo) -> bool,
        mut edit: impl FnMut(&String, &mut GlobalPropertyInfo),
    ) {
        let keys = self
            .iter()
            .filter_map(|(key, value)| select(key, value).then(|| key.clone()))
            .collect::<Vec<_>>();
        for key in keys {
            if let Some(property) = self.get_mut(&key) {
                edit(&key, property);
            }
        }
    }

    pub(super) fn iter(&self) -> GlobalPropertiesIter<'_> {
        GlobalPropertiesIter {
            baseline: self.baseline,
            base: self.base.iter().peekable(),
            delta: self.delta.iter().peekable(),
        }
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &String> {
        self.iter().map(|(key, _)| key)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &GlobalPropertyInfo> {
        self.iter().map(|(_, value)| value)
    }

    pub(super) fn changed_keys(&self) -> impl Iterator<Item = &String> {
        GlobalChangedKeysIter {
            base: self.base.changed_keys().peekable(),
            delta: self.delta.iter().peekable(),
        }
    }
}

pub(super) struct GlobalPropertiesIter<'a> {
    baseline: Option<&'static BTreeMap<String, GlobalPropertyInfo>>,
    base: Peekable<CatalogIter<'a, GlobalPropertyInfo>>,
    delta: Peekable<btree_map::Iter<'a, String, GlobalDeltaEntry>>,
}

impl<'a> Iterator for GlobalPropertiesIter<'a> {
    type Item = (&'a String, &'a GlobalPropertyInfo);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let base = self.base.peek();
            let delta = self.delta.peek();
            let take_base = match (base, delta) {
                (Some((left, _)), Some((right, _))) => left < right,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => return None,
            };
            if take_base {
                return self.base.next();
            }
            if let (Some((left, _)), Some((right, _))) = (base, delta) {
                if left == right {
                    let _ = self.base.next();
                }
            }
            let (key, entry) = self.delta.next().expect("peeked delta entry must exist");
            match entry {
                GlobalDeltaEntry::Present(value) => return Some((key, value.as_ref())),
                GlobalDeltaEntry::Absent => continue,
                GlobalDeltaEntry::Baseline => {
                    if let Some(value) = self.baseline.and_then(|b| b.get(key)) {
                        return Some((key, value));
                    }
                }
            }
        }
    }
}

impl<'a> IntoIterator for &'a GlobalProperties {
    type Item = (&'a String, &'a GlobalPropertyInfo);
    type IntoIter = GlobalPropertiesIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

struct GlobalChangedKeysIter<'a, I: Iterator<Item = &'a String>> {
    base: Peekable<I>,
    delta: Peekable<btree_map::Iter<'a, String, GlobalDeltaEntry>>,
}

impl<'a, I: Iterator<Item = &'a String>> Iterator for GlobalChangedKeysIter<'a, I> {
    type Item = &'a String;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let base = self.base.peek().copied();
            let delta = self.delta.peek();
            let take_base = match (base, delta) {
                (Some(left), Some((right, _))) => left < *right,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => return None,
            };
            if take_base {
                return self.base.next();
            }
            if let (Some(left), Some((right, _))) = (base, delta) {
                if left == *right {
                    let _ = self.base.next();
                }
            }
            let (key, entry) = self.delta.next().expect("peeked delta entry must exist");
            match entry {
                GlobalDeltaEntry::Present(_) | GlobalDeltaEntry::Absent => return Some(key),
                GlobalDeltaEntry::Baseline => continue,
            }
        }
    }
}

/// Flow-sensitive facts whose post-expression value depends on whether a
/// short-circuit or conditional branch executes.
#[derive(Clone)]
pub(super) struct ConditionalFlowFacts {
    scopes: Vec<SharedScope>,
    var_bindings: VarBindings,
    current_this_binding: CurrentThisBinding,
    current_construct_this_info: Option<ValueInfo>,
    global_properties: GlobalProperties,
    well_known_symbol_prototype_properties: SharedValueMap<(String, WellKnownSymbol), ValueInfo>,
    nested_script_global_value_infos: SharedValueMap<String, ValueInfo>,
    array_prototype_mutated: bool,
    number_prototype_to_string_state: PrototypeToStringState,
    boolean_prototype_to_string_state: PrototypeToStringState,
    dynamically_installed_getters: SharedFact<BTreeSet<FunctionId>>,
    dynamically_installed_setters: SharedFact<BTreeSet<FunctionId>>,
    unknown_user_code_effects_observed: bool,
    function_signature_shape_evidence: FunctionSignatureShapeEvidence,
    static_boolean_bindings: SharedFact<BTreeMap<String, bool>>,
    static_string_bindings: SharedStaticStringBindingFacts,
    static_to_string_regexp_object_bindings: SharedFact<BTreeSet<String>>,
    invalidated_static_binding_names: SharedFact<BTreeSet<String>>,
    boolean_alias_shapes_invalidated: bool,
}

pub(super) fn equal_map_intersection<K, V>(
    left: &BTreeMap<K, V>,
    right: &BTreeMap<K, V>,
) -> BTreeMap<K, V>
where
    K: Ord + Clone,
    V: Clone + PartialEq,
{
    left.iter()
        .filter_map(|(key, left_value)| {
            right
                .get(key)
                .filter(|right_value| *right_value == left_value)
                .map(|_| (key.clone(), left_value.clone()))
        })
        .collect()
}

impl<'a> ScriptLowerer<'a> {
    pub(super) fn capture_conditional_flow_facts(&self) -> ConditionalFlowFacts {
        ConditionalFlowFacts {
            scopes: self.scopes.clone(),
            var_bindings: self.var_bindings.clone(),
            current_this_binding: self.current_this_binding.clone(),
            current_construct_this_info: self.current_construct_this_info.clone(),
            global_properties: self.global_properties.clone(),
            well_known_symbol_prototype_properties: self
                .well_known_symbol_prototype_properties
                .clone(),
            nested_script_global_value_infos: self.nested_script_global_value_infos.clone(),
            array_prototype_mutated: self.array_prototype_mutated,
            number_prototype_to_string_state: self.number_prototype_to_string_state,
            boolean_prototype_to_string_state: self.boolean_prototype_to_string_state,
            dynamically_installed_getters: self.dynamically_installed_getters.clone(),
            dynamically_installed_setters: self.dynamically_installed_setters.clone(),
            unknown_user_code_effects_observed: self.unknown_user_code_effects_observed,
            function_signature_shape_evidence: self.function_signature_shape_evidence,
            static_boolean_bindings: self.static_boolean_bindings.clone(),
            static_string_bindings: self.static_string_bindings.clone(),
            static_to_string_regexp_object_bindings: self
                .static_to_string_regexp_object_bindings
                .clone(),
            invalidated_static_binding_names: self.invalidated_static_binding_names.clone(),
            boolean_alias_shapes_invalidated: self.boolean_alias_shapes_invalidated,
        }
    }

    pub(super) fn install_conditional_flow_facts(&mut self, facts: ConditionalFlowFacts) {
        self.scopes = facts.scopes;
        self.var_bindings = facts.var_bindings;
        self.current_this_binding = facts.current_this_binding;
        self.current_construct_this_info = facts.current_construct_this_info;
        self.global_properties = facts.global_properties;
        self.well_known_symbol_prototype_properties = facts.well_known_symbol_prototype_properties;
        self.nested_script_global_value_infos = facts.nested_script_global_value_infos;
        self.array_prototype_mutated = facts.array_prototype_mutated;
        self.number_prototype_to_string_state = facts.number_prototype_to_string_state;
        self.boolean_prototype_to_string_state = facts.boolean_prototype_to_string_state;
        self.dynamically_installed_getters = facts.dynamically_installed_getters;
        self.dynamically_installed_setters = facts.dynamically_installed_setters;
        self.unknown_user_code_effects_observed = facts.unknown_user_code_effects_observed;
        self.function_signature_shape_evidence = facts.function_signature_shape_evidence;
        self.static_boolean_bindings = facts.static_boolean_bindings;
        self.static_string_bindings = facts.static_string_bindings;
        self.static_to_string_regexp_object_bindings =
            facts.static_to_string_regexp_object_bindings;
        self.invalidated_static_binding_names = facts.invalidated_static_binding_names;
        self.boolean_alias_shapes_invalidated = facts.boolean_alias_shapes_invalidated;
    }

    pub(super) fn merge_conditional_flow_facts(
        &mut self,
        left: ConditionalFlowFacts,
        right: ConditionalFlowFacts,
    ) {
        let scopes = self.merge_scope_facts(&left.scopes, &right.scopes);
        let var_bindings = self.merge_var_bindings(&left.var_bindings, &right.var_bindings);
        let current_this_binding = match (&left.current_this_binding, &right.current_this_binding) {
            (CurrentThisBinding::Root(left), CurrentThisBinding::Root(right)) => {
                debug_assert_eq!(left, right);
                CurrentThisBinding::Root(*left)
            }
            // A branch that left the binding as it was shares it.
            (CurrentThisBinding::Activation(left), CurrentThisBinding::Activation(right))
                if std::sync::Arc::ptr_eq(left, right) =>
            {
                CurrentThisBinding::Activation(std::sync::Arc::clone(left))
            }
            (CurrentThisBinding::Activation(left), CurrentThisBinding::Activation(right)) => {
                CurrentThisBinding::activation(
                    self.merge_value_infos(ValueInfo::clone(left), ValueInfo::clone(right)),
                )
            }
            (CurrentThisBinding::Root(_), CurrentThisBinding::Activation(_))
            | (CurrentThisBinding::Activation(_), CurrentThisBinding::Root(_)) => {
                unreachable!("conditional branches cannot change this-binding ownership")
            }
        };
        let current_construct_this_info = match (
            &left.current_construct_this_info,
            &right.current_construct_this_info,
        ) {
            (Some(left), Some(right)) => Some(self.merge_value_infos(left.clone(), right.clone())),
            (None, None) => None,
            (Some(_), None) | (None, Some(_)) => None,
        };
        let global_properties =
            self.merge_global_properties(&left.global_properties, &right.global_properties);
        let well_known_symbol_prototype_properties = self.merge_shared_value_map_intersection(
            &left.well_known_symbol_prototype_properties,
            &right.well_known_symbol_prototype_properties,
        );
        let nested_script_global_value_infos = self.merge_shared_value_map_union(
            &left.nested_script_global_value_infos,
            &right.nested_script_global_value_infos,
        );
        let static_boolean_bindings = if left
            .static_boolean_bindings
            .ptr_eq(&right.static_boolean_bindings)
        {
            left.static_boolean_bindings.clone()
        } else if left.static_boolean_bindings.is_empty()
            || right.static_boolean_bindings.is_empty()
        {
            SharedFact::default()
        } else {
            SharedFact::new(equal_map_intersection(
                &left.static_boolean_bindings,
                &right.static_boolean_bindings,
            ))
        };
        let static_string_bindings = SharedStaticStringBindingFacts::equal_intersection(
            &left.static_string_bindings,
            &right.static_string_bindings,
        );
        let static_to_string_regexp_object_bindings = if left
            .static_to_string_regexp_object_bindings
            .ptr_eq(&right.static_to_string_regexp_object_bindings)
        {
            left.static_to_string_regexp_object_bindings.clone()
        } else if left.static_to_string_regexp_object_bindings.is_empty()
            || right.static_to_string_regexp_object_bindings.is_empty()
        {
            SharedFact::default()
        } else {
            SharedFact::new(
                left.static_to_string_regexp_object_bindings
                    .intersection(&right.static_to_string_regexp_object_bindings)
                    .cloned()
                    .collect(),
            )
        };
        let dynamically_installed_getters = if left
            .dynamically_installed_getters
            .ptr_eq(&right.dynamically_installed_getters)
        {
            left.dynamically_installed_getters.clone()
        } else if left.dynamically_installed_getters.is_empty() {
            right.dynamically_installed_getters.clone()
        } else if right.dynamically_installed_getters.is_empty() {
            left.dynamically_installed_getters.clone()
        } else {
            SharedFact::new(
                left.dynamically_installed_getters
                    .union(&right.dynamically_installed_getters)
                    .cloned()
                    .collect(),
            )
        };
        let dynamically_installed_setters = if left
            .dynamically_installed_setters
            .ptr_eq(&right.dynamically_installed_setters)
        {
            left.dynamically_installed_setters.clone()
        } else if left.dynamically_installed_setters.is_empty() {
            right.dynamically_installed_setters.clone()
        } else if right.dynamically_installed_setters.is_empty() {
            left.dynamically_installed_setters.clone()
        } else {
            SharedFact::new(
                left.dynamically_installed_setters
                    .union(&right.dynamically_installed_setters)
                    .cloned()
                    .collect(),
            )
        };
        let invalidated_static_binding_names = if left
            .invalidated_static_binding_names
            .ptr_eq(&right.invalidated_static_binding_names)
        {
            left.invalidated_static_binding_names.clone()
        } else if left.invalidated_static_binding_names.is_empty() {
            right.invalidated_static_binding_names.clone()
        } else if right.invalidated_static_binding_names.is_empty() {
            left.invalidated_static_binding_names.clone()
        } else {
            SharedFact::new(
                left.invalidated_static_binding_names
                    .union(&right.invalidated_static_binding_names)
                    .cloned()
                    .collect(),
            )
        };

        let merged = ConditionalFlowFacts {
            scopes,
            var_bindings,
            current_this_binding,
            current_construct_this_info,
            global_properties,
            well_known_symbol_prototype_properties,
            nested_script_global_value_infos,
            array_prototype_mutated: left.array_prototype_mutated || right.array_prototype_mutated,
            number_prototype_to_string_state: left
                .number_prototype_to_string_state
                .join(right.number_prototype_to_string_state),
            boolean_prototype_to_string_state: left
                .boolean_prototype_to_string_state
                .join(right.boolean_prototype_to_string_state),
            dynamically_installed_getters,
            dynamically_installed_setters,
            unknown_user_code_effects_observed: left.unknown_user_code_effects_observed
                || right.unknown_user_code_effects_observed,
            function_signature_shape_evidence: left
                .function_signature_shape_evidence
                .join(right.function_signature_shape_evidence),
            static_boolean_bindings,
            static_string_bindings,
            static_to_string_regexp_object_bindings,
            invalidated_static_binding_names,
            boolean_alias_shapes_invalidated: left.boolean_alias_shapes_invalidated
                || right.boolean_alias_shapes_invalidated,
        };
        drop(left);
        drop(right);
        self.install_conditional_flow_facts(merged);
        self.global_properties.flush_if_unique();
        self.var_bindings.flush_if_unique();
    }

    fn merge_shared_value_map_intersection<K: Ord + Clone>(
        &self,
        left: &SharedValueMap<K, ValueInfo>,
        right: &SharedValueMap<K, ValueInfo>,
    ) -> SharedValueMap<K, ValueInfo> {
        if left.ptr_eq(right) {
            if left.all_entries_self_idempotent() {
                return left.clone();
            }
            if left.values().all(Self::value_info_joins_to_itself) {
                return left.with_all_entries_self_idempotent();
            }
        }
        if left.is_empty() || right.is_empty() {
            return SharedValueMap::default();
        }
        let mut merged = BTreeMap::new();
        let mut all_idempotent = true;
        for (key, left_info) in left {
            if let Some(right_info) = right.get(key) {
                let info = if left_info == right_info && Self::value_info_joins_to_itself(left_info)
                {
                    left_info.clone()
                } else {
                    let info = self.merge_value_infos(left_info.clone(), right_info.clone());
                    all_idempotent &= Self::value_info_joins_to_itself(&info);
                    info
                };
                merged.insert(key.clone(), info);
            }
        }
        SharedValueMap::new_with_idempotent(merged, all_idempotent)
    }

    fn merge_shared_value_map_union<K: Ord + Clone>(
        &self,
        left: &SharedValueMap<K, ValueInfo>,
        right: &SharedValueMap<K, ValueInfo>,
    ) -> SharedValueMap<K, ValueInfo> {
        if left.ptr_eq(right) {
            if left.all_entries_self_idempotent() {
                return left.clone();
            }
            if left.values().all(Self::value_info_joins_to_itself) {
                return left.with_all_entries_self_idempotent();
            }
        }
        if left.is_empty() {
            return right.clone();
        }
        if right.is_empty() {
            return left.clone();
        }
        let mut merged = BTreeMap::clone(left);
        let mut all_idempotent = left.all_entries_self_idempotent();
        for (name, right_info) in right {
            let next = match merged.remove(name) {
                Some(left_info) => {
                    if &left_info == right_info && Self::value_info_joins_to_itself(&left_info) {
                        left_info
                    } else {
                        let info = self.merge_value_infos(left_info, right_info.clone());
                        all_idempotent &= Self::value_info_joins_to_itself(&info);
                        info
                    }
                }
                None => {
                    all_idempotent &= Self::value_info_joins_to_itself(right_info);
                    right_info.clone()
                }
            };
            merged.insert(name.clone(), next);
        }
        SharedValueMap::new_with_idempotent(merged, all_idempotent)
    }

    fn merge_scope_facts(&self, left: &[SharedScope], right: &[SharedScope]) -> Vec<SharedScope> {
        debug_assert_eq!(left.len(), right.len());
        left.iter()
            .enumerate()
            .map(|(index, left_scope)| {
                let Some(right_scope) = right.get(index) else {
                    return left_scope.clone();
                };
                debug_assert_eq!(left_scope.len(), right_scope.len());
                if left_scope.ptr_eq(right_scope) {
                    if left_scope.all_entries_self_idempotent() {
                        return left_scope.clone();
                    }
                    if left_scope.values().all(Self::binding_joins_to_itself) {
                        return left_scope.with_all_entries_self_idempotent();
                    }
                }
                let mut all_idempotent = true;
                let merged = left_scope
                    .iter()
                    .map(|(name, left_binding)| {
                        let Some(right_binding) = right_scope.get(name) else {
                            all_idempotent &= Self::binding_joins_to_itself(left_binding);
                            return (name.clone(), left_binding.clone());
                        };
                        debug_assert_eq!(left_binding.mode, right_binding.mode);
                        debug_assert_eq!(left_binding.storage_name, right_binding.storage_name);
                        debug_assert_eq!(left_binding.initialization, right_binding.initialization);
                        if left_binding == right_binding
                            && Self::binding_joins_to_itself(left_binding)
                        {
                            return (name.clone(), left_binding.clone());
                        }
                        let info = self.merge_value_infos(
                            ValueInfo {
                                kind: left_binding.kind,
                                possible_kinds: left_binding.possible_kinds,
                                heap_shape: left_binding.heap_shape.clone(),
                                function_targets: left_binding.function_targets.clone(),
                            },
                            ValueInfo {
                                kind: right_binding.kind,
                                possible_kinds: right_binding.possible_kinds,
                                heap_shape: right_binding.heap_shape.clone(),
                                function_targets: right_binding.function_targets.clone(),
                            },
                        );
                        all_idempotent &= Self::value_info_joins_to_itself(&info);
                        (
                            name.clone(),
                            BindingInfo {
                                mode: left_binding.mode,
                                storage_name: left_binding.storage_name.clone(),
                                kind: info.kind,
                                possible_kinds: info.possible_kinds,
                                heap_shape: info.heap_shape,
                                function_targets: info.function_targets,
                                initialization: left_binding.initialization,
                            },
                        )
                    })
                    .collect();
                SharedScope::new_with_idempotent(merged, all_idempotent)
            })
            .collect()
    }

    pub(super) fn lower_conditionally_reached_expression(
        &mut self,
        expression: &Expression,
    ) -> TypedExpr {
        let skipped = self.capture_conditional_flow_facts();
        let value = self.lower_expression(expression);
        let taken = self.capture_conditional_flow_facts();
        self.merge_conditional_flow_facts(skipped, taken);
        value
    }

    fn merge_var_binding_entry(
        &self,
        left: Option<&VarBindingInfo>,
        right: Option<&VarBindingInfo>,
    ) -> Option<VarBindingInfo> {
        if let (Some(lhs), Some(rhs)) = (left, right) {
            if lhs == rhs && Self::var_binding_joins_to_itself(lhs) {
                return Some(lhs.clone());
            }
        }
        let left_info = left.map(|binding| ValueInfo {
            kind: binding.kind,
            possible_kinds: binding.possible_kinds,
            heap_shape: binding.heap_shape.clone(),
            function_targets: binding.function_targets.clone(),
        });
        let right_info = right.map(|binding| ValueInfo {
            kind: binding.kind,
            possible_kinds: binding.possible_kinds,
            heap_shape: binding.heap_shape.clone(),
            function_targets: binding.function_targets.clone(),
        });
        let info = match (left_info, right_info) {
            (Some(lhs), Some(rhs)) => self.merge_value_infos(lhs, rhs),
            (Some(lhs), None) => lhs,
            (None, Some(rhs)) => rhs,
            (None, None) => return None,
        };
        Some(VarBindingInfo {
            kind: info.kind,
            possible_kinds: info.possible_kinds,
            heap_shape: info.heap_shape,
            function_targets: info.function_targets,
            is_script_global: left
                .map(|binding| binding.is_script_global)
                .or_else(|| right.map(|binding| binding.is_script_global))
                .unwrap_or(false),
            is_lexical_metadata: left
                .map(|binding| binding.is_lexical_metadata)
                .or_else(|| right.map(|binding| binding.is_lexical_metadata))
                .unwrap_or(false),
        })
    }

    pub(super) fn merge_var_bindings(
        &self,
        left: &VarBindings,
        right: &VarBindings,
    ) -> VarBindings {
        if Arc::ptr_eq(&left.base, &right.base) {
            if left.delta.is_empty() && right.delta.is_empty() {
                if left.base_self_idempotent {
                    return left.clone();
                }
                let mut fixes = BTreeMap::new();
                let mut delta_idempotent = true;
                for (name, binding) in left.base.iter() {
                    if !Self::var_binding_joins_to_itself(binding) {
                        if let Some(merged) =
                            self.merge_var_binding_entry(Some(binding), Some(binding))
                        {
                            delta_idempotent &= Self::var_binding_joins_to_itself(&merged);
                            fixes.insert(name.clone(), merged);
                        }
                    }
                }
                if fixes.is_empty() {
                    return VarBindings {
                        base_self_idempotent: true,
                        ..left.clone()
                    };
                }
                let heap_shapes_discarded = left.heap_shapes_discarded
                    && fixes.values().all(|binding| binding.heap_shape.is_none());
                return VarBindings {
                    base: Arc::clone(&left.base),
                    delta: fixes,
                    base_self_idempotent: false,
                    delta_self_idempotent: delta_idempotent,
                    heap_shapes_discarded,
                    version: next_fact_version(),
                };
            }
            if left.base_self_idempotent {
                let mut merged_delta = BTreeMap::new();
                let mut delta_idempotent = true;
                let mut heap_shapes_discarded =
                    left.heap_shapes_discarded && right.heap_shapes_discarded;
                for name in left.delta.keys().chain(right.delta.keys()) {
                    if merged_delta.contains_key(name) {
                        continue;
                    }
                    if let Some(merged) =
                        self.merge_var_binding_entry(left.get(name), right.get(name))
                    {
                        delta_idempotent &= Self::var_binding_joins_to_itself(&merged);
                        if merged.heap_shape.is_some() {
                            heap_shapes_discarded = false;
                        }
                        merged_delta.insert(name.clone(), merged);
                    }
                }
                return VarBindings {
                    base: Arc::clone(&left.base),
                    delta: merged_delta,
                    base_self_idempotent: true,
                    delta_self_idempotent: delta_idempotent,
                    heap_shapes_discarded,
                    version: next_fact_version(),
                };
            }
        }
        let mut merged = BTreeMap::new();
        let mut all_idempotent = true;
        let mut heap_shapes_discarded = true;
        for name in left.keys().chain(right.keys()) {
            if merged.contains_key(name) {
                continue;
            }
            if let Some(binding) = self.merge_var_binding_entry(left.get(name), right.get(name)) {
                all_idempotent &= Self::var_binding_joins_to_itself(&binding);
                if binding.heap_shape.is_some() {
                    heap_shapes_discarded = false;
                }
                merged.insert(name.clone(), binding);
            }
        }
        VarBindings {
            base: Arc::new(merged),
            delta: BTreeMap::new(),
            base_self_idempotent: all_idempotent,
            delta_self_idempotent: true,
            heap_shapes_discarded,
            version: next_fact_version(),
        }
    }

    fn merge_global_property_key(
        &self,
        left: &GlobalProperties,
        right: &GlobalProperties,
        name: String,
        merged: &mut GlobalProperties,
    ) {
        // Both branches kept the row they forked with; the join below
        // would rebuild that same row.
        if let (Some(left_row), Some(right_row)) =
            (left.shared_change(&name), right.shared_change(&name))
        {
            if std::sync::Arc::ptr_eq(left_row, right_row)
                && Self::value_info_joins_to_itself(&left_row.value_info)
            {
                merged.set_effective_shared(name, std::sync::Arc::clone(left_row));
                return;
            }
        }
        let (Some(left_info), Some(right_info)) = (left.get(&name), right.get(&name)) else {
            merged.set_effective(name, None);
            return;
        };
        merged.set_effective(
            name,
            Some(GlobalPropertyInfo {
                value_info: self
                    .merge_value_infos(left_info.value_info.clone(), right_info.value_info.clone()),
                proven_present: left_info.proven_present && right_info.proven_present,
                configurable: left_info.configurable && right_info.configurable,
                source: if left_info.source == right_info.source {
                    left_info.source
                } else {
                    GlobalPropertySource::Merged
                },
            }),
        );
    }

    pub(super) fn merge_global_properties(
        &self,
        left: &GlobalProperties,
        right: &GlobalProperties,
    ) -> GlobalProperties {
        if Arc::ptr_eq(&left.base, &right.base) {
            if left.delta.is_empty() && right.delta.is_empty() {
                if left.base_self_idempotent {
                    return left.clone();
                }
                let mut non_idempotent = Vec::new();
                for name in left.base.changed_keys() {
                    if let Some(row) = left.base.shared_change(name) {
                        if !Self::value_info_joins_to_itself(&row.value_info) {
                            non_idempotent.push(name.clone());
                        }
                    }
                }
                if non_idempotent.is_empty() {
                    return GlobalProperties {
                        base_self_idempotent: true,
                        ..left.clone()
                    };
                }
                let mut merged = GlobalProperties {
                    baseline: left.baseline,
                    base: Arc::clone(&left.base),
                    delta: BTreeMap::new(),
                    base_self_idempotent: false,
                    delta_self_idempotent: true,
                    heap_shapes_discarded: left.heap_shapes_discarded,
                    configurable_presence_forgotten: left.configurable_presence_forgotten,
                    version: next_fact_version(),
                };
                for name in non_idempotent {
                    self.merge_global_property_key(left, right, name, &mut merged);
                }
                return merged;
            }
            if left.base_self_idempotent {
                let mut merged = GlobalProperties {
                    baseline: left.baseline,
                    base: Arc::clone(&left.base),
                    delta: BTreeMap::new(),
                    base_self_idempotent: true,
                    delta_self_idempotent: true,
                    heap_shapes_discarded: left.heap_shapes_discarded
                        && right.heap_shapes_discarded,
                    configurable_presence_forgotten: left.configurable_presence_forgotten
                        && right.configurable_presence_forgotten,
                    version: next_fact_version(),
                };
                let mut visited = BTreeSet::new();
                for name in left.delta.keys().chain(right.delta.keys()) {
                    if visited.insert(name.as_str()) {
                        self.merge_global_property_key(left, right, name.clone(), &mut merged);
                    }
                }
                return merged;
            }
        }
        // An unchanged baseline fact joins with itself. Visit only deviations
        // when both branches share that immutable recipe catalog.
        let shared = left.same_baseline(right);
        let mut merged = if shared {
            left.empty_changes()
        } else {
            GlobalProperties::default()
        };
        let names = if shared {
            left.changed_keys()
                .chain(right.changed_keys())
                .cloned()
                .collect::<BTreeSet<_>>()
        } else {
            left.keys()
                .chain(right.keys())
                .cloned()
                .collect::<BTreeSet<_>>()
        };
        for name in names {
            self.merge_global_property_key(left, right, name, &mut merged);
        }
        merged
    }

    pub(super) fn merge_value_kinds(&self, left: ValueKind, right: ValueKind) -> ValueKind {
        KindSet::from_kind(left)
            .union(KindSet::from_kind(right))
            .as_value_kind()
    }

    fn merge_heap_shapes(
        &self,
        kind: ValueKind,
        left: &Option<Arc<HeapShape>>,
        right: &Option<Arc<HeapShape>>,
    ) -> Option<Arc<HeapShape>> {
        match kind {
            ValueKind::Object | ValueKind::Array | ValueKind::Function if left == right => {
                left.clone()
            }
            ValueKind::Object | ValueKind::Array | ValueKind::Function => None,
            _ => None,
        }
    }

    /// Whether `merge_value_infos(info, info)` is `info`: its kind is the
    /// one its possible kinds name, and it keeps a heap shape only for a kind
    /// whose shapes survive a join.
    pub(super) fn value_info_joins_to_itself(info: &ValueInfo) -> bool {
        match info.kind {
            ValueKind::Function => info.possible_kinds == KindSet::from_kind(ValueKind::Function),
            kind => {
                kind == info.possible_kinds.as_value_kind()
                    && (info.heap_shape.is_none()
                        || matches!(kind, ValueKind::Object | ValueKind::Array))
            }
        }
    }

    fn binding_joins_to_itself(binding: &BindingInfo) -> bool {
        match binding.kind {
            ValueKind::Function => {
                binding.possible_kinds == KindSet::from_kind(ValueKind::Function)
            }
            kind => {
                kind == binding.possible_kinds.as_value_kind()
                    && (binding.heap_shape.is_none()
                        || matches!(kind, ValueKind::Object | ValueKind::Array))
            }
        }
    }

    fn var_binding_joins_to_itself(binding: &VarBindingInfo) -> bool {
        match binding.kind {
            ValueKind::Function => {
                binding.possible_kinds == KindSet::from_kind(ValueKind::Function)
            }
            kind => {
                kind == binding.possible_kinds.as_value_kind()
                    && (binding.heap_shape.is_none()
                        || matches!(kind, ValueKind::Object | ValueKind::Array))
            }
        }
    }

    pub(super) fn merge_value_infos(&self, left: ValueInfo, right: ValueInfo) -> ValueInfo {
        let function_targets = left.function_targets.join(right.function_targets);
        if left.kind == ValueKind::Function && right.kind == ValueKind::Function {
            let heap_shape =
                self.merge_heap_shapes(ValueKind::Function, &left.heap_shape, &right.heap_shape);
            return ValueInfo {
                kind: ValueKind::Function,
                possible_kinds: KindSet::from_kind(ValueKind::Function),
                heap_shape,
                function_targets,
            };
        }
        let possible_kinds = left.possible_kinds.union(right.possible_kinds);
        if left.kind == right.kind {
            return ValueInfo {
                kind: possible_kinds.as_value_kind(),
                possible_kinds,
                heap_shape: self.merge_heap_shapes(left.kind, &left.heap_shape, &right.heap_shape),
                function_targets,
            };
        }
        ValueInfo {
            kind: possible_kinds.as_value_kind(),
            possible_kinds,
            heap_shape: None,
            function_targets,
        }
    }
}
