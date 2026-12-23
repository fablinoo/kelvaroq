// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep the terrain point calculations together with their constant reads.
//! Based on the failure isolated by isitrunningonounce in LarpCity #2978
//! and the related terrain shadow pass described in its follow-up.
use super::{HostShader, by_hash, fired, host_uses_wave32, io, ir, lower, resource, structure};
use crate::{Container, FourCC, HwStage, gfx10::Fields, ir::Reg, spill, wave_skip};

// Read the PSVRuntimeInfo3 entry-point name from the bounded string table.
// The shader ID can change across permutations of the same material.
fn name(data: &[u8]) -> Option<&[u8]> {
    use crate::dxbc::u32_at;
    let header = u32_at(data, 0).ok()? as usize;
    if header < 52 {
        return None;
    }
    let entry = u32_at(data, 52).ok()? as usize;
    let table = data.get(4..)?.get(header..)?;
    let count = u32_at(table, 0).ok()? as usize;
    let strings = if count == 0 {
        table.get(4..)?
    } else {
        let stride = u32_at(table, 4).ok()? as usize;
        if stride < 16 {
            return None;
        }
        table.get(8..)?.get(count.checked_mul(stride)?..)?
    };
    let bytes = u32_at(strings, 0).ok()? as usize;
    let tail = strings.get(4..)?.get(..bytes)?.get(entry..)?;
    tail.get(..tail.iter().position(|&b| b == 0)?)
}

fn family(entry: &[u8]) -> bool {
    entry.starts_with(b"MSTS_VS_TerrainTransformPassthrough_")
        || entry.starts_with(b"MSTS_VS_CascadeShadows_draw_PNTriTexture_")
}

pub fn producer(raw: &[u8]) -> bool {
    Container::parse(raw)
        .ok()
        .and_then(|c| name(c.part(FourCC::PSV0)?.data))
        .is_some_and(family)
}

fn sites(p: &ir::Program) -> Vec<usize> {
    // Kelvaroq's census already proves single-entry flow, EXEC restoration,
    // no escaping live scalar and absence of side effects. Require a direct
    // saved-mask restore and vector-only arithmetic; no mask-changing ALU.
    wave_skip::find(p)
        .into_iter()
        .filter_map(|site| {
            let merge = &p.blocks[site.join];
            if merge.exit == ir::Exit::End || merge.insts.first()?.name() != "s_mov_b64" {
                return None;
            }
            let body = &p.blocks[site.region];
            let pure = body.insts.iter().all(|op| match op.fields {
                Fields::Smem { .. } => {
                    op.name().starts_with("s_buffer_load_dword")
                        || op.name().starts_with("s_load_dword")
                }
                Fields::Valu(_) => {
                    !op.writes.is_empty() && op.writes.iter().all(|(r, _)| matches!(r, Reg::V(_)))
                }
                _ => false,
            });
            pure.then_some(site.block)
        })
        .collect()
}

/// Try only the ordinary compute path and keep all existing fallbacks intact.
/// The caller owns the shader selection and the cache key.
pub fn translate(raw: &[u8]) -> Option<HostShader> {
    if !host_uses_wave32() || !producer(raw) || by_hash::rules_for(raw) != by_hash::NO_RULES {
        return None;
    }
    let c = Container::parse(raw).ok()?;
    let native = super::translated_program(&c).ok()?;
    if !native.wave64 || native.stage != HwStage::Cs {
        return None;
    }
    // Obtain the intact branches before the old single-load hoist.
    let original = wave_skip::with_mode(wave_skip::Mode::Off, || spill::build(&native)).ok()?;
    let selected = sites(&original);
    if selected.is_empty() {
        return None;
    }
    let notes = super::FIRED.with_borrow(Vec::clone);
    let result = structure::without_live_quads(|| {
        ir::with_gone(true, || {
            // Strip the per-lane jump but retain its EXEC marker. The normal
            // gone_site path votes for the loads, while the vector writes
            // remain guarded by the original lane mask.
            let grouped = ir::strip(&original, selected.clone())?;
            let regions = ir::left(&grouped);
            if regions.len() != selected.len() || regions.iter().any(|r| r.ends || r.to.is_none()) {
                return None;
            }
            let st = structure::structure(&grouped).ok()?;
            let io = io::raise(&grouped, &native).ok()?;
            let res = resource::track(&grouped, &native.layout, native.stage, Some(&st)).ok()?;
            lower::take_needs();
            lower::take_live_quads();
            lower::forget_rounds();
            lower::take_first_refused();
            lower::take_first_forced();
            let _rules = by_hash::enter(by_hash::rules(&c));
            let _hash = by_hash::enter_hash(by_hash::hash(&c));
            let _lowering = by_hash::enter_lowering(by_hash::lowering(&c));
            let (shader, wave) = super::emit_program(&c, &native, &grouped, &st, &io, &res).ok()?;
            (wave != Some(64)).then_some(shader)
        })
    });
    lower::take_needs();
    if result.is_none() {
        super::FIRED.set(notes);
    } else {
        fired("TERRAIN-LOAD-GROUPS");
    }
    result
}
