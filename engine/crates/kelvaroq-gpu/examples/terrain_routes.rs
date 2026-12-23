// SPDX-License-Identifier: GPL-3.0-or-later
//! Read-only comparison with the existing terrain translator using a local
//! created-shaders.bin store. No game data is included or modified.
use kelvaroq_gpu::pipeline::proof;
use kelvaroq_shader::{emit, wave_skip};
use std::{collections::HashSet, env, fs};

fn main() {
    std::thread::Builder::new()
        .stack_size(32 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

fn run() {
    proof::begin().unwrap();
    let data = fs::read(env::args_os().nth(1).expect("created-shaders.bin")).unwrap();
    let (raw, _) = kelvaroq_core::store::containers_in(&data, 0);
    let old_source = include_str!("../src/pipeline/translator/terrain.rs");
    let old_ids: HashSet<_> = old_source
        .lines()
        .filter_map(|line| {
            let hex = line.trim().strip_prefix("0x")?.strip_suffix(',')?;
            Some(hex.replace('_', ""))
        })
        .collect();
    assert_eq!(old_ids.len(), 24);
    let mut dedup = HashSet::new();
    let mut records = vec![];
    for r in raw {
        let digest = blake3::hash(r);
        if !dedup.insert(digest) {
            continue;
        }
        if emit::terrain::producer(r) {
            records.push((r, digest.to_hex()[..16].to_owned()));
        }
    }
    assert!(!records.is_empty());
    println!(
        "scanned {} distinct programs, {} candidate terrain passes",
        dedup.len(),
        records.len()
    );
    let mut validator =
        emit::validator::Validator::load(emit::validator::Validator::default_path().as_deref())
            .unwrap();
    let disabled = env::var("KELVAROQ_TERRAIN_GROUPS").as_deref() == Ok("0");
    for wave32 in [true, false] {
        for queries in [true, false] {
            proof::use_form(proof::Form {
                profile: emit::HostProfile {
                    vendor: emit::Vendor::Nvidia,
                    wave32,
                },
                queries,
            });
            let mut changed = [0, 0];
            for &(r, ref hash) in &records {
                let original = old_ids.contains(hash);
                let mode = if original {
                    wave_skip::Mode::Auto
                } else {
                    wave_skip::Mode::Off
                };
                let mut before = wave_skip::with_mode(mode, || emit::translate(r)).unwrap();
                emit::take_fired();
                let mut now = proof::translate("compute", r).pop().unwrap().1.unwrap();
                let tagged = emit::take_fired().contains(&"TERRAIN-LOAD-GROUPS");
                let changed_code = before.dxil != now.dxil;
                assert_eq!(changed_code, tagged, "unexpected difference {hash}");
                if changed_code {
                    assert!(wave32 && !disabled);
                    assert_ne!(emit::pinned_wave(&now.dxil), Some(64));
                    changed[usize::from(!original)] += 1;
                }
                before.dxil.clear();
                let mut bindings = now.clone();
                bindings.dxil.clear();
                assert_eq!(before, bindings, "resource interface {hash}");
                validator.validate(&mut now.dxil).unwrap();
            }
            if wave32 && !disabled {
                assert!(changed[0] > 0);
            }
            println!(
                "wave32={wave32} queries={queries} changed={changed:?} verified={}",
                records.len()
            );
        }
    }
}
