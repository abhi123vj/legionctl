//! Simulated device: proves that sending frames does not use the heap.
use legionctl::lighting::{hid::FeatureIo, lamparray::LampArray, Error};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local!(static COUNT: Cell<usize> = const { Cell::new(0) });

struct Counting;

// SAFETY: every call goes straight to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        COUNT.with(|c| c.set(c.get() + 1));
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The smallest device that enumerates: 24 lamps with full colour levels.
struct Fake(Cell<u8>);

impl FeatureIo for Fake {
    fn set_feature(&self, report: &[u8]) -> Result<(), Error> {
        if report[0] == 2 {
            self.0.set(report[1]);
        }
        Ok(())
    }
    fn get_feature(&self, report: &mut [u8]) -> Result<(), Error> {
        if report[0] == 1 {
            report[1] = 24;
        } else {
            report[1] = self.0.get();
            report[23..28].copy_from_slice(&[255, 255, 255, 1, 1]);
        }
        Ok(())
    }
    fn set_live(&self, _: bool) -> Result<(), Error> {
        Ok(())
    }
}

#[test]
fn frames_do_not_allocate() {
    let descriptor = include_bytes!("lamparray_descriptor.bin");
    let mut array = LampArray::new(Fake(Cell::new(0)), descriptor).unwrap();
    array.take_control().unwrap();
    let mut colors = [[0u8; 3]; 24];
    let before = COUNT.with(Cell::get);
    for n in 0..100 {
        colors.fill([n, 0, 255 - n]);
        array.set_all(&colors).unwrap();
        array.set_lamp(5, [n; 3]).unwrap();
        array.fill([n; 3]).unwrap();
    }
    assert_eq!(COUNT.with(Cell::get) - before, 0);
}
