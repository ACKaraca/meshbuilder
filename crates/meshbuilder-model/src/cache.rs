//! The meshes that were read and evaluated last, so that every call that draws or picks an object
//! gets them at once while nothing changed.
//!
//! An entry is found by what it was made from: the stored mesh object, which never changes while
//! it lives, the text of the modifiers and the evaluations and places they refer to. Objects are
//! compared by their address; the entry holds a weak reference, so no other object can get the
//! address while the entry exists.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak};

use arc_base::{Limits, ObjectId, Result};
use arc_doc::Object;

use crate::mesh::PolyMesh;
use crate::modifier::Other;
use crate::scene::Evaluated;

/// The most bytes of meshes the cache keeps; the last one stays whatever its size.
const BUDGET: usize = 512 << 20;

/// What a modifier refers to: the address of an evaluation, the place and the material, or the
/// code of the reason why it cannot.
type Reference = std::result::Result<(usize, [u64; 12], Option<ObjectId>), &'static str>;

/// What an evaluation was made from.
#[derive(Debug)]
pub(crate) struct Key {
    object: Weak<Object>,
    shapes: Vec<Weak<Evaluated>>,
    others: Vec<Reference>,
    /// The JSON text of the modifiers; empty for the stored mesh.
    pub(crate) modifiers: String,
    limit: u64,
}

impl Key {
    pub(crate) fn new(object: &Arc<Object>, limits: &Limits) -> Self {
        Self {
            object: Arc::downgrade(object),
            shapes: Vec::new(),
            others: Vec::new(),
            modifiers: String::new(),
            limit: limits.array_length,
        }
    }

    /// Adds what the next modifier with a reference refers to.
    pub(crate) fn refer(
        &mut self,
        other: std::result::Result<(Option<&Arc<Evaluated>>, &Other), &'static str>,
    ) {
        self.others.push(other.map(|(shape, other)| {
            let shape = shape.map_or_else(Weak::new, Arc::downgrade);
            let address = shape.as_ptr() as usize;
            self.shapes.push(shape);
            (address, other.matrix.bits(), other.material)
        }));
    }

    fn parts(&self) -> (usize, &[Reference], &str, u64) {
        let object = self.object.as_ptr() as usize;
        (object, &self.others, &self.modifiers, self.limit)
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for Key {}

impl std::hash::Hash for Key {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

struct Entry {
    value: Arc<Evaluated>,
    bytes: usize,
    used: u64,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Key, Entry>,
    bytes: usize,
    clock: u64,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

fn lock() -> MutexGuard<'static, Cache> {
    // The cache has no state between two changes that a panic could leave behind.
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The evaluation for `key`, or what `make` gives. Errors are not kept. Two threads may make the
/// same one at the same time; both get the one that was ready first.
pub(crate) fn get_or(key: Key, make: impl FnOnce() -> Result<Evaluated>) -> Result<Arc<Evaluated>> {
    if let Some(found) = lock().get(&key) {
        return Ok(found);
    }
    let made = Arc::new(make()?);
    let mut cache = lock();
    if let Some(found) = cache.get(&key) {
        return Ok(found);
    }
    cache.insert(key, Arc::clone(&made), BUDGET);
    Ok(made)
}

/// About the bytes `mesh` takes.
fn size(mesh: &PolyMesh) -> usize {
    let corners: usize = mesh.faces().iter().map(|(_, c)| c.len()).sum();
    let attributes = mesh.attributes();
    let uv: usize = attributes.faces.values().map(|f| f.uv.len()).sum();
    1024 + mesh.vertices().len() * 32
        + mesh.faces().len() * 48
        + corners * 4
        + attributes.faces.len() * 80
        + uv * 24
        + attributes.edges.len() * 48
}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<Arc<Evaluated>> {
        self.clock += 1;
        let entry = self.entries.get_mut(key)?;
        entry.used = self.clock;
        Some(Arc::clone(&entry.value))
    }

    fn insert(&mut self, key: Key, value: Arc<Evaluated>, budget: usize) {
        let bytes = size(&value.mesh);
        self.clock += 1;
        let used = self.clock;
        let entry = Entry { value, bytes, used };
        self.bytes += bytes;
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes = self.bytes.saturating_sub(old.bytes);
        }
        if self.bytes <= budget {
            return;
        }
        // First what no document holds any more, then what was not used for the longest time, down
        // to three quarters, so that not every insertion comes here.
        self.entries
            .retain(|key, entry| key.object.strong_count() > 0 || entry.used == used);
        let mut all: Vec<(u64, usize)> = self.entries.values().map(|e| (e.used, e.bytes)).collect();
        all.sort_unstable();
        let mut left: usize = all.iter().map(|(_, bytes)| bytes).sum();
        let mut oldest = 0;
        for (time, bytes) in all {
            if left <= budget / 4 * 3 || time == used {
                break;
            }
            left -= bytes;
            oldest = time;
        }
        self.entries.retain(|_, entry| entry.used > oldest);
        self.bytes = left;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use arc_base::id::Identifier;
    use arc_doc::{Header, SchemaVersion};

    use super::*;
    use crate::tools::testing::cube;

    fn object(n: u128) -> Arc<Object> {
        let id = ObjectId::from_u128(n);
        let version = SchemaVersion::new(1, 0);
        Arc::new(Object::new(id, version, Header::default(), Vec::new()))
    }

    #[test]
    fn the_cache_stays_within_its_budget_and_drops_the_oldest() {
        let value = Arc::new(Evaluated {
            mesh: Arc::new(cube()),
            problems: Vec::new(),
        });
        let one = size(&value.mesh);
        let objects: Vec<_> = (0..20).map(object).collect();
        let mut cache = Cache::default();
        for held in &objects {
            cache.insert(
                Key::new(held, &Limits::DEFAULT),
                Arc::clone(&value),
                8 * one,
            );
            // The first one is used all the time.
            assert!(
                cache
                    .get(&Key::new(&objects[0], &Limits::DEFAULT))
                    .is_some()
            );
            assert!(cache.bytes <= 8 * one);
            assert_eq!(cache.bytes, cache.entries.len() * one);
        }
        let mut has = |n: usize| {
            cache
                .get(&Key::new(&objects[n], &Limits::DEFAULT))
                .is_some()
        };
        assert!(has(0) && has(19) && !has(1));
        // One that is larger than the whole budget stays until the next one.
        cache.insert(
            Key::new(&objects[1], &Limits::DEFAULT),
            Arc::clone(&value),
            1,
        );
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn a_new_object_never_finds_the_entry_of_a_dropped_one() {
        let made = |n: u64| {
            move || {
                let mesh = cube().moved(|_, p| p * n as f64).unwrap();
                Ok(Evaluated {
                    mesh: Arc::new(mesh),
                    problems: Vec::new(),
                })
            }
        };
        for n in 1..50 {
            let held = object(n.into());
            let key = || Key::new(&held, &Limits::DEFAULT);
            let first = get_or(key(), made(n)).unwrap();
            assert_eq!(first.mesh.vertices()[0].1.x.abs(), n as f64);
            assert!(Arc::ptr_eq(&first, &get_or(key(), made(99)).unwrap()));
        }
    }
}
