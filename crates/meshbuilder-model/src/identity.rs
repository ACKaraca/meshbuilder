//! Component identity derivation.
//!
//! Prototype of the rule in ADR-0002: every vertex, edge and face carries a 64-bit identifier that
//! is derived deterministically instead of assigned by position. An operation that creates
//! components derives each new identifier from
//!
//! - the node identifier of the operation that created the component,
//! - the identifiers of the input components the new component was created from,
//! - an ordinal that separates the results of one-to-many cases.
//!
//! Components that pass through an operation unchanged keep their identifier
//! ([`preserved`]); deriving again would make a downstream reference land on a different element.
//!
//! The derivation allocates nothing, reads no clock and no randomness, and mixes the fed values
//! byte by byte in a fixed order, so the same arguments produce the same identifier on every
//! thread and platform. [`MAX_PROBES`] bounds the work spent on a collision and
//! [`IdentityError::SpaceExhausted`] reports the exhaustion instead of looping.
//!
//! Measured memory and derivation cost are reported by `benches/identity.rs`.

use crate::ComponentId;

/// Identifier of the evaluation node that creates components.
///
/// Nodes live in the document and carry a 128-bit identifier, so the derivation consumes both
/// halves instead of narrowing the node identifier to 64 bits.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct OperationId(u128);

impl OperationId {
    pub const fn new(value: u128) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u128 {
        self.0
    }
}

/// The components an operation was applied to.
///
/// Creation from an ordered list (for example the vertices of a new face in winding order) and
/// creation from an unordered set (for example the vertices merged into one) are different rules,
/// so the two cases are separated in the derivation.
#[derive(Clone, Copy, Debug)]
pub enum Inputs<'a> {
    /// The order of the identifiers is part of the rule.
    Ordered(&'a [ComponentId]),
    /// The order of the identifiers is irrelevant; duplicates change the result.
    Set(&'a [ComponentId]),
}

impl Inputs<'_> {
    /// Inputs for a creation without a parent component, such as a primitive.
    pub const fn none() -> Self {
        Self::Ordered(&[])
    }
}

/// Number of identifiers a single derivation probes before it reports a collision as exhausted.
pub const MAX_PROBES: u32 = 1_024;

/// Reason a derivation produced no identifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityError {
    /// Every probed identifier was already taken by another component.
    SpaceExhausted {
        operation: OperationId,
        ordinal: u32,
        probes: u32,
    },
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SpaceExhausted {
                operation,
                ordinal,
                probes,
            } => write!(
                formatter,
                "no free component identifier after {probes} probes for operation {} ordinal {ordinal}",
                operation.get()
            ),
        }
    }
}

impl std::error::Error for IdentityError {}

/// Returns the identifier of a component that an operation carries over unchanged.
pub const fn preserved(component: ComponentId) -> ComponentId {
    component
}

/// Derives the identifier of a component created by `operation` from `inputs` and `ordinal`.
pub fn derive(operation: OperationId, inputs: Inputs<'_>, ordinal: u32) -> ComponentId {
    ComponentId::new(digest(operation, inputs, ordinal, 0))
}

/// Derives an identifier that the caller has not taken yet.
///
/// `is_taken` answers whether an identifier already belongs to a component of the same geometry;
/// the caller owns that answer because uniqueness is a property of the geometry, not of the hash.
/// The probe sequence depends only on the arguments, so two evaluations of the same operation with
/// the same occupancy produce the same identifier.
pub fn derive_unique<F>(
    operation: OperationId,
    inputs: Inputs<'_>,
    ordinal: u32,
    mut is_taken: F,
) -> Result<ComponentId, IdentityError>
where
    F: FnMut(ComponentId) -> bool,
{
    for attempt in 0..MAX_PROBES {
        let candidate = ComponentId::new(digest(operation, inputs, ordinal, attempt));
        if !is_taken(candidate) {
            return Ok(candidate);
        }
    }

    Err(IdentityError::SpaceExhausted {
        operation,
        ordinal,
        probes: MAX_PROBES,
    })
}

// Domain separators keep the fed values apart: an operation identifier must not be able to stand
// in for an input identifier, and a list must not be able to stand in for a set.
const TAG_NODE: u64 = 1;
const TAG_LIST: u64 = 2;
const TAG_SET: u64 = 3;
const TAG_INPUT: u64 = 4;
const TAG_ORDINAL: u64 = 5;
const TAG_ATTEMPT: u64 = 6;

// Basis and prime of a 64-bit FNV-1a step: cheap, specified by a published algorithm, and free of
// the runtime-seeded keys of the standard library hashers, which would break reproducibility.
const BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

/// Folds one 64-bit word into the state, most significant byte last, independent of the platform.
const fn absorb(state: u64, value: u64) -> u64 {
    let mut state = state;
    let mut shift = 0;
    while shift < 64 {
        state ^= (value >> shift) & 0xff;
        state = state.wrapping_mul(PRIME);
        shift += 8;
    }
    state
}

/// Spreads the state over all bits so that neighbouring inputs do not yield neighbouring results.
const fn finalize(state: u64) -> u64 {
    let mut mixed = state;
    mixed ^= mixed >> 30;
    mixed = mixed.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed ^= mixed >> 27;
    mixed = mixed.wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ (mixed >> 31)
}

fn digest(operation: OperationId, inputs: Inputs<'_>, ordinal: u32, attempt: u32) -> u64 {
    let node = operation.get();
    let mut state = absorb(absorb(BASIS, TAG_NODE), (node >> 64) as u64);
    state = absorb(state, node as u64);
    state = match inputs {
        Inputs::Ordered(list) => absorb_list(state, list),
        Inputs::Set(set) => absorb_set(state, set),
    };
    state = absorb(absorb(state, TAG_ORDINAL), u64::from(ordinal));
    state = absorb(absorb(state, TAG_ATTEMPT), u64::from(attempt));
    finalize(state)
}

fn absorb_list(state: u64, list: &[ComponentId]) -> u64 {
    let mut state = absorb(absorb(state, TAG_LIST), list.len() as u64);
    for component in list {
        state = absorb(absorb(state, TAG_INPUT), component.get());
    }
    state
}

/// Combines the members so that any order gives the same state.
fn absorb_set(state: u64, set: &[ComponentId]) -> u64 {
    let mut exclusive = 0u64;
    let mut sum = 0u64;
    for component in set {
        let member = finalize(absorb(absorb(BASIS, TAG_INPUT), component.get()));
        exclusive ^= member;
        sum = sum.wrapping_add(member);
    }
    let state = absorb(absorb(state, TAG_SET), set.len() as u64);
    let state = absorb(state, exclusive);
    absorb(state, sum)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const OP: OperationId = OperationId::new(0x0f1e_2d3c_4b5a_6978_8796_a5b4_c3d2_e1f0);

    fn component(value: u64) -> ComponentId {
        ComponentId::new(value)
    }

    #[test]
    fn identical_inputs_give_identical_identifiers() {
        let inputs = [component(11), component(22), component(33)];
        let first = derive(OP, Inputs::Ordered(&inputs), 4);
        let second = derive(OP, Inputs::Ordered(&inputs), 4);
        assert_eq!(first, second);
        assert_eq!(
            derive(OP, Inputs::Set(&inputs), 4),
            derive(OP, Inputs::Set(&inputs), 4)
        );
    }

    #[test]
    fn pinned_identifiers_guard_the_algorithm() {
        // Reproducibility across threads, platforms and releases rests on these values. A change
        // here is a change of the identity rule and needs a decision, not a test update.
        assert_eq!(
            derive(OP, Inputs::Ordered(&[component(11), component(22)]), 0).get(),
            GOLDEN_ORDERED
        );
        assert_eq!(
            derive(OperationId::new(0x1234), Inputs::none(), 7).get(),
            GOLDEN_PRIMITIVE
        );
        assert_eq!(
            derive(OP, Inputs::Set(&[component(11), component(22)]), 3).get(),
            GOLDEN_SET
        );
    }

    const GOLDEN_ORDERED: u64 = 12_606_283_204_334_671_447;
    const GOLDEN_PRIMITIVE: u64 = 15_108_706_881_720_702_180;
    const GOLDEN_SET: u64 = 1_829_060_701_732_115_134;

    #[test]
    fn distinct_operations_separate_identifiers() {
        let inputs = [component(11)];
        let first = derive(OperationId::new(1), Inputs::Ordered(&inputs), 0);
        let second = derive(OperationId::new(2), Inputs::Ordered(&inputs), 0);
        let third = derive(OperationId::new(1 << 64), Inputs::Ordered(&inputs), 0);
        assert_ne!(first, second);
        assert_ne!(first, third);
        assert_ne!(second, third);
    }

    #[test]
    fn distinct_inputs_separate_identifiers() {
        let first = derive(OP, Inputs::Ordered(&[component(11), component(22)]), 0);
        let second = derive(OP, Inputs::Ordered(&[component(11), component(23)]), 0);
        let third = derive(OP, Inputs::Ordered(&[component(11)]), 0);
        assert_ne!(first, second);
        assert_ne!(first, third);
        assert_ne!(second, third);
    }

    #[test]
    fn input_order_matters_for_ordered_creation() {
        let forward = derive(
            OP,
            Inputs::Ordered(&[component(1), component(2), component(3)]),
            0,
        );
        let backward = derive(
            OP,
            Inputs::Ordered(&[component(3), component(2), component(1)]),
            0,
        );
        assert_ne!(forward, backward);
    }

    #[test]
    fn set_inputs_ignore_order() {
        let forward = derive(
            OP,
            Inputs::Set(&[component(1), component(2), component(3)]),
            0,
        );
        let shuffled = derive(
            OP,
            Inputs::Set(&[component(2), component(3), component(1)]),
            0,
        );
        assert_eq!(forward, shuffled);
    }

    #[test]
    fn set_inputs_differ_from_ordered_creation() {
        let inputs = [component(1), component(2)];
        assert_ne!(
            derive(OP, Inputs::Ordered(&inputs), 0),
            derive(OP, Inputs::Set(&inputs), 0)
        );
    }

    #[test]
    fn ordinal_separates_one_to_many_results() {
        let inputs = [component(5)];
        let identifiers: BTreeSet<u64> = (0..64)
            .map(|ordinal| derive(OP, Inputs::Ordered(&inputs), ordinal).get())
            .collect();
        assert_eq!(identifiers.len(), 64);
    }

    #[test]
    fn unchanged_components_keep_their_identifier() {
        let identifier = component(0x0123_4567_89ab_cdef);
        assert_eq!(preserved(identifier), identifier);
    }

    #[test]
    fn bulk_derivation_produces_no_duplicates() {
        let inputs = [component(7), component(9), component(13)];
        let mut seen = BTreeSet::new();
        for ordinal in 0..100_000u32 {
            let identifier = derive(OP, Inputs::Ordered(&inputs), ordinal);
            assert!(
                seen.insert(identifier.get()),
                "duplicate at ordinal {ordinal}"
            );
        }
        assert_eq!(seen.len(), 100_000);
    }

    #[test]
    fn taken_identifiers_are_probed_deterministically() {
        let inputs = [component(3)];
        let free = derive(OP, Inputs::Ordered(&inputs), 2);
        let taken = BTreeSet::from([free]);

        let first = derive_unique(OP, Inputs::Ordered(&inputs), 2, |candidate| {
            taken.contains(&candidate)
        })
        .expect("a probe should find a free identifier");
        let second = derive_unique(OP, Inputs::Ordered(&inputs), 2, |candidate| {
            taken.contains(&candidate)
        })
        .expect("the same probe should find the same identifier");

        assert_ne!(first, free);
        assert_eq!(first, second);
    }

    #[test]
    fn exhausted_probe_space_reports_an_error() {
        let inputs = [component(3)];
        let error = derive_unique(OP, Inputs::Ordered(&inputs), 0, |_| true)
            .expect_err("every probe is taken");
        assert_eq!(
            error,
            IdentityError::SpaceExhausted {
                operation: OP,
                ordinal: 0,
                probes: MAX_PROBES,
            }
        );
    }
}
