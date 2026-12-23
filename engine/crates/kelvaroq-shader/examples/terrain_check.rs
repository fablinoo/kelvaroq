// SPDX-License-Identifier: GPL-3.0-or-later
//! Input: path to created-shaders.bin. Read-only offline terrain survey.
#[cfg(feature = "host")]
use kelvaroq_shader::{
    Container, FourCC, HwStage, emit, native::StageIo, native_programs, spill, wave_skip,
};
#[cfg(feature = "host")]
use std::{collections::HashSet, env, fs};

#[cfg(not(feature = "host"))]
fn main() {
    eprintln!("Use --features host to run the D3D12 test.");
}

#[cfg(feature = "host")]
fn main() {
    std::thread::Builder::new()
        .stack_size(32 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

#[cfg(feature = "host")]
fn run() {
    let buf = fs::read(env::args_os().nth(1).unwrap()).unwrap();
    let mut s = &buf[8..];
    assert_eq!(&buf[..8], b"VICPSHD1");
    let mut seen = HashSet::new();
    emit::set_host_vendor(emit::Vendor::Nvidia);
    emit::set_host_queries(true);
    emit::set_host_max_wave(32);
    let mut n = 0;
    let mut affected = 0;
    let gpu = emit::host::Host::new().unwrap();
    let mut valid =
        emit::validator::Validator::load(emit::validator::Validator::default_path().as_deref())
            .unwrap();
    while let Some((bytes, t)) = s.split_first_chunk::<4>() {
        let Some((raw, rest)) = t.split_at_checked(u32::from_le_bytes(*bytes) as usize) else {
            break;
        };
        s = rest;
        let dig = blake3::hash(raw);
        if !seen.insert(dig) {
            continue;
        }
        let Ok(c) = Container::parse(raw) else {
            continue;
        };
        let Some(psv) = c.part(FourCC::PSV0) else {
            continue;
        };
        let Some(name) = psv.data.split(|&b| b == 0).find(|v| {
            v.starts_with(b"MSTS_VS_TerrainTransformPassthrough_")
                || v.starts_with(b"MSTS_VS_CascadeShadows_draw_PNTriTexture_")
        }) else {
            continue;
        };
        let hash = dig.to_hex()[..16].to_owned();
        let code = native_programs(c.part(FourCC::DXIL).unwrap().data).unwrap();
        let cs = code.iter().find(|p| p.stage == HwStage::Cs).unwrap();
        let StageIo::Cs(ctx) = &cs.io else {
            unreachable!()
        };
        let p = wave_skip::with_mode(wave_skip::Mode::Off, || spill::build(cs)).unwrap();
        let (skips, refused) = wave_skip::census(&p);
        let cnt = skips.iter().map(|s| s.loads).collect::<Vec<_>>();
        let rej = refused
            .iter()
            .filter(|(_, why)| *why != wave_skip::Refusal::NoLoad)
            .map(|(b, r)| format!("{}@{:x}", r.name(), p.blocks[*b].offset))
            .collect::<Vec<_>>();
        if hash == "d4138679ab986ea5" {
            for skip in &skips {
                let block = &p.blocks[skip.region];
                println!(
                    "block {} -> {}, join {} {:?} @{:x} {:?}",
                    skip.block,
                    skip.region,
                    skip.join,
                    p.blocks[skip.join].exit,
                    block.offset,
                    block.insts.iter().map(|i| i.name()).collect::<Vec<_>>()
                );
            }
        }
        let mut out = vec![];
        for mode in [wave_skip::Mode::Off, wave_skip::Mode::Auto] {
            emit::take_fired();
            let mut shader = wave_skip::with_mode(mode, || emit::translate(raw)).unwrap();
            let tags = emit::take_fired();
            valid.validate(&mut shader.dxil).unwrap();
            out.push(format!(
                "{}:{}:{:?}",
                shader.dxil.len(),
                &blake3::hash(&shader.dxil).to_hex()[..8],
                emit::pinned_wave(&shader.dxil)
            ));
            if hash == "d4138679ab986ea5" {
                println!("{mode:?} tags {tags:?}")
            }
        }
        if let Some(mut changed) = emit::terrain::translate(raw) {
            valid.validate(&mut changed.dxil).unwrap();
            let mut table = emit::with_lists_only(|| emit::terrain::translate(raw))
                .expect("descriptor table form");
            valid.validate(&mut table.dxil).unwrap();
            let _pipeline = gpu.compute_pipeline(&table).unwrap();
            out.push(format!(
                "{}:{}:{:?}",
                changed.dxil.len(),
                &blake3::hash(&changed.dxil).to_hex()[..8],
                emit::pinned_wave(&changed.dxil)
            ));
            affected += 1;
        }
        if out.len() == 2 {
            out.push("-".to_string());
        }
        println!(
            "CHECK {hash} {} {} {}",
            String::from_utf8_lossy(name),
            emit::terrain::producer(raw),
            out[2]
        );
        n += 1;
        println!(
            "{} {} {} {:?} {:?} {:?} {} {}",
            hash,
            String::from_utf8_lossy(name),
            cs.wave64,
            ctx.threads,
            cnt,
            rej,
            out[0],
            out[1]
        );
    }
    println!("Validated {n} unique programs. Grouped {affected}");
}
