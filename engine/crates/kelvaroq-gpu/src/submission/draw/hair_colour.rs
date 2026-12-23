// SPDX-License-Identifier: GPL-3.0-or-later

//! Track the textures used by the hair resolve so their next CPU upload can
//! capture the same frame as the indices into them. Thanks to pedrovl97-netizen
//! (larpcity/larp#3450) for the diagnosis and the resolve bindings, also
//! documented in https://github.com/skuza-oss/vodka/pull/1881.

use super::{Root, State};
use crate::submission::descriptor::{self, View};
use crate::textures::resource;

// CS_ResolveToGBufferTiled_0 .. _7. The shadow mask and tile classifier
// use different descriptors, so never use their tables here.
fn resolves_hair(hash: &str) -> bool {
    matches!(
        hash,
        "1c8165626a581de4"
            | "0ccc14877cbec21e"
            | "a83a0864ccef9b67"
            | "738350c1a01b713a"
            | "d240837d597ce9d1"
            | "f7fecc64e2b98ed5"
            | "0c0380d9ec648626"
            | "54bcc8478432ba15"
    )
}

// SRVs t79 and t80 in compute root table 0, at dwords 248 and 256.
fn colour_textures(base: u64, mut lookup: impl FnMut(u64) -> Option<View>) -> impl Iterator<Item = usize> {
    [248u64, 256].into_iter().filter_map(move |offset| {
        let view = lookup(base.checked_add(offset * 4)?)?;
        match descriptor::host::placed_texture(&view).unwrap_or(view) {
            View::Shader(id, _) if id != 0 => Some(id),
            _ => None,
        }
    })
}

impl State {
    pub(super) fn note_hair_colours(&self, hash: &str) {
        if !resolves_hair(hash) {
            return;
        }
        let Some(&Root::Table(base)) = self.roots_ref(true).first() else {
            return;
        };
        let Some(heap) = self.heap_of(base).filter(|h| !h.samplers()) else {
            return;
        };
        let textures = colour_textures(base, |at| {
            // index() rounds down. Reject misaligned and out-of-heap reads.
            if heap.handle(heap.index(at)?)? != at {
                return None;
            }
            descriptor::view(at)
        });
        for id in textures {
            resource::mark_hair_colour(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hair_resolve_requires_a_complete_program_id() {
        assert!(resolves_hair("1c8165626a581de4"));
        assert!(resolves_hair("54bcc8478432ba15"));
        assert!(!resolves_hair("54bcc8478432ba1"));
        assert!(!resolves_hair("0a5ecfee6b79e13b"));
        assert!(!resolves_hair("bfad8c6743ac5977"));
    }

    #[test]
    fn hair_reads_only_the_two_colour_srvs() {
        let ids: Vec<_> = colour_textures(0x1000, |at| match at - 0x1000 {
            992 => Some(View::Shader(7, None)),
            1024 => Some(View::Shader(9, None)),
            _ => panic!("unexpected table entry"),
        })
        .collect();
        assert_eq!(ids, [7, 9]);
        assert!(
            colour_textures(0, |at| Some(if at == 992 {
                View::Shader(0, None)
            } else {
                View::Unordered(9, 0, None)
            }))
            .next()
            .is_none()
        );
        assert!(colour_textures(0, |_| None).next().is_none());
        assert!(colour_textures(u64::MAX, |_| unreachable!()).next().is_none());
    }
}
