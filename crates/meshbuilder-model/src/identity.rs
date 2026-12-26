//! Component identity (ADR-0002).
//!
//! Every vertex and face carries a 64-bit identifier that is derived, not assigned by position.
//! An operation that creates components derives each new identifier from its own 128-bit
//! identifier, from the identifiers of the components the new one was created from and from an
//! ordinal that separates the results of one-to-many cases. Components an operation leaves
//! unchanged keep their identifier.
//!
//! The derivation reads no clock and no randomness and mixes the values byte by byte in a fixed
//! order, so equal arguments give equal identifiers on every thread and platform.

use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

use arc_base::{Error, Result};

use crate::error::codes;

/// The identifier of a vertex or face, unique within one mesh. Its text form is 16 lowercase
/// hexadecimal digits: a JSON number cannot hold every 64-bit value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ComponentId(pub u64);

impl fmt::Display for ComponentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl FromStr for ComponentId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let invalid = || Error::new(codes::COMPONENT_ID_INVALID);
        if text.len() != 16 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        u64::from_str_radix(text, 16)
            .map(Self)
            .map_err(|e| invalid().with_source(e))
    }
}

/// The components a new component was created from.
#[derive(Debug, Clone, Copy)]
pub enum Inputs<'a> {
    /// The order of the identifiers is part of the rule.
    Ordered(&'a [ComponentId]),
    /// The order of the identifiers is irrelevant.
    Set(&'a [ComponentId]),
}

/// The identifiers one derivation tries before it gives up.
pub const MAX_PROBES: u32 = 1024;

/// The identifiers in use in one mesh; new ones are derived so that none repeats.
#[derive(Debug, Default)]
pub struct IdSpace(HashSet<u64>);

impl IdSpace {
    /// A space in which `ids` are taken.
    pub fn new(ids: impl IntoIterator<Item = ComponentId>) -> Self {
        Self(ids.into_iter().map(|id| id.0).collect())
    }

    /// Derives and takes the identifier of the component `operation` creates from `inputs`.
    ///
    /// # Errors
    /// `mb.model.ids_exhausted` after [`MAX_PROBES`] taken identifiers.
    pub fn derive(
        &mut self,
        operation: u128,
        inputs: Inputs<'_>,
        ordinal: u32,
    ) -> Result<ComponentId> {
        (0..MAX_PROBES)
            .map(|attempt| digest(operation, inputs, ordinal, attempt))
            .find(|id| self.0.insert(*id))
            .map(ComponentId)
            .ok_or_else(|| Error::new(codes::IDS_EXHAUSTED))
    }
}

// Domain separators: an operation identifier cannot stand in for an input, nor a list for a set.
const TAG_NODE: u64 = 1;
const TAG_LIST: u64 = 2;
const TAG_SET: u64 = 3;
const TAG_INPUT: u64 = 4;
const TAG_ORDINAL: u64 = 5;
const TAG_ATTEMPT: u64 = 6;

// The basis and prime of 64-bit FNV-1a. The hashers of the standard library are seeded per run.
const BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

/// Folds one word into the state, least significant byte first on every platform.
fn absorb(state: u64, value: u64) -> u64 {
    value.to_le_bytes().iter().fold(state, |state, byte| {
        (state ^ u64::from(*byte)).wrapping_mul(PRIME)
    })
}

/// Spreads the state over all bits.
fn finalize(state: u64) -> u64 {
    let mut mixed = state;
    mixed ^= mixed >> 30;
    mixed = mixed.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed ^= mixed >> 27;
    mixed = mixed.wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ (mixed >> 31)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "both halves of the operation identifier are absorbed"
)]
fn digest(operation: u128, inputs: Inputs<'_>, ordinal: u32, attempt: u32) -> u64 {
    let mut state = absorb(absorb(BASIS, TAG_NODE), (operation >> 64) as u64);
    state = absorb(state, operation as u64);
    state = match inputs {
        Inputs::Ordered(list) => list.iter().fold(
            absorb(absorb(state, TAG_LIST), list.len() as u64),
            |state, id| absorb(absorb(state, TAG_INPUT), id.0),
        ),
        Inputs::Set(set) => {
            let members = set
                .iter()
                .map(|id| finalize(absorb(absorb(BASIS, TAG_INPUT), id.0)));
            let (xor, sum) = members.fold((0_u64, 0_u64), |(xor, sum), member| {
                (xor ^ member, sum.wrapping_add(member))
            });
            let state = absorb(absorb(state, TAG_SET), set.len() as u64);
            absorb(absorb(state, xor), sum)
        }
    };
    state = absorb(absorb(state, TAG_ORDINAL), u64::from(ordinal));
    state = absorb(absorb(state, TAG_ATTEMPT), u64::from(attempt));
    finalize(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OP: u128 = 0x0f1e_2d3c_4b5a_6978_8796_a5b4_c3d2_e1f0;
    const A: ComponentId = ComponentId(11);
    const B: ComponentId = ComponentId(22);

    /// Saved documents rest on these values: a change here is a change of the identity rule.
    #[test]
    fn derived_identifiers_are_pinned() {
        assert_eq!(
            digest(OP, Inputs::Ordered(&[A, B]), 0, 0),
            12_606_283_204_334_671_447
        );
        assert_eq!(
            digest(0x1234, Inputs::Ordered(&[]), 7, 0),
            15_108_706_881_720_702_180
        );
        assert_eq!(
            digest(OP, Inputs::Set(&[A, B]), 3, 0),
            1_829_060_701_732_115_134
        );
        assert_eq!(
            digest(OP, Inputs::Set(&[B, A]), 3, 0),
            1_829_060_701_732_115_134
        );
    }

    #[test]
    fn a_taken_identifier_is_never_given_twice() {
        let mut space = IdSpace::default();
        let first = space.derive(OP, Inputs::Ordered(&[A]), 0).unwrap();
        let second = space.derive(OP, Inputs::Ordered(&[A]), 0).unwrap();
        assert_ne!(first, second);
        let mut again = IdSpace::new([first]);
        assert_eq!(again.derive(OP, Inputs::Ordered(&[A]), 0).unwrap(), second);
        let all = (0..MAX_PROBES).map(|n| ComponentId(digest(OP, Inputs::Ordered(&[A]), 0, n)));
        let error = IdSpace::new(all)
            .derive(OP, Inputs::Ordered(&[A]), 0)
            .unwrap_err();
        assert_eq!(error.code(), "mb.model.ids_exhausted");
    }

    #[test]
    fn text_form_round_trips_and_rejects_everything_else() {
        let id = ComponentId(0x0123_4567_89ab_cdef);
        assert_eq!(id.to_string(), "0123456789abcdef");
        assert_eq!(id.to_string().parse::<ComponentId>().unwrap(), id);
        for text in ["", "12", "+123456789abcdef", "0123456789abcdeg", "é"] {
            assert!(text.parse::<ComponentId>().is_err(), "{text}");
        }
    }
}
