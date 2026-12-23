// SPDX-License-Identifier: GPL-3.0-or-later
//! Test the production visibility and completion code with an isolated
//! readback allocation. Only the block registry is replaced by a test slot.
#[path = "../src/memory/copy_back/item.rs"]
mod item;
#[path = "../src/memory/copy_back/photo.rs"]
mod photo;

use photo::Capture;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const PHOTO: usize = 1;
const SIZE: usize = 3840 * 536;
mod buffers {
    use super::*;
    pub(super) static ENTRY: Mutex<Option<Arc<item::Visibility>>> = Mutex::new(None);
    pub(super) fn item_visibility(address: usize) -> Option<(Arc<item::Visibility>, u64)> {
        (address == PHOTO).then(|| (ENTRY.lock().unwrap().clone().unwrap(), SIZE as u64))
    }
}

fn main() -> windows::core::Result<()> {
    assert!(!item::enabled(), "start without a global readback override");
    let capture = Capture::select([960, 536], 28, 1, true);
    if std::env::var("KELVAROQ_PHONE_CAPTURE").as_deref() == Ok("0") {
        assert!(!capture.enabled());
        println!("PASS opt-out");
        return Ok(());
    }
    assert!(capture.enabled());
    assert!(!Capture::Other.enabled());
    assert!(capture.drawn_here(Some(4), false));
    let mut device: Option<ID3D12Device> = None;
    unsafe {
        D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device)?;
    }
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_READBACK,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: SIZE as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut output: Option<ID3D12Resource> = None;
    unsafe {
        device.unwrap().CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
            &mut output,
        )?;
    }
    let buffer = output.unwrap();
    let mut mapped = std::ptr::null_mut();
    unsafe {
        buffer.Map(0, None, Some(&mut mapped))?;
        assert!(!mapped.is_null());
        std::ptr::write_bytes(mapped as *mut u8, 0x5a, SIZE);
    }
    let footprint = D3D12_SUBRESOURCE_FOOTPRINT {
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Width: 960,
        Height: 536,
        Depth: 1,
        RowPitch: 3840,
    };
    assert!(item::Visibility::new(&buffer, footprint, 536, 3840, Capture::Other).is_none());
    let v = item::Visibility::new(&buffer, footprint, 536, 3840, capture).unwrap();
    *buffers::ENTRY.lock().unwrap() = Some(v.clone());
    let a = v.clone().record();
    let b = v.clone().record();
    assert_eq!(a.capture(), capture);
    assert_eq!(a.id(), b.id());
    assert_eq!(item::with_item_read(2, SIZE, || 42), Some(42));
    assert!(item::with_item_read(PHOTO, SIZE + 1, || panic!("overflow")).is_none());
    let (tx, rx) = mpsc::channel();
    let (started, ready) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        started.send(()).unwrap();
        tx.send(item::with_item_read(PHOTO, SIZE, || 42)).unwrap();
    });
    ready.recv().unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(30)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    b.complete();
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(30)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    a.complete();
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), Some(42));
    reader.join().unwrap();
    let c = v.clone().record();
    drop(c);
    assert!(item::with_item_read(PHOTO, SIZE, || panic!("cancelled")).is_none());
    v.clone().record().complete();
    assert_eq!(item::with_item_read(PHOTO, SIZE, || 24), Some(24));
    *buffers::ENTRY.lock().unwrap() = None;
    drop(v);
    assert_eq!(item::with_item_read(PHOTO, SIZE, || 7), Some(7));
    unsafe {
        buffer.Unmap(0, None);
    }
    println!(
        "PASS early reader, multiple pending copies, cancellation, reuse, unrelated pointers, bounds and cleanup"
    );
    Ok(())
}
