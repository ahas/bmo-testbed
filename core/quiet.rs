//! Preloaded into the tests the testbed starts: answers a sync at once for a file in their scratch folder,
//! which is removed with its run, and passes every other sync to the kernel. Built by `build.rs`.
#![no_std]

use core::ffi::{c_char, c_int, c_long};

#[cfg(target_arch = "x86_64")]
const SYNCS: (c_long, c_long) = (74, 75);
#[cfg(target_arch = "aarch64")]
const SYNCS: (c_long, c_long) = (82, 83);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
  loop {}
}

unsafe extern "C" {
  fn getenv(name: *const c_char) -> *const c_char;
  fn readlink(path: *const c_char, to: *mut u8, size: usize) -> isize;
  fn syscall(number: c_long, ...) -> c_long;
}

// Whether the descriptor's file stands under the folder `BMO_TESTBED_SCRATCH` names.
unsafe fn scratch(fd: c_int) -> bool {
  // SAFETY: the variable's value is a terminated string, and both buffers are written within their length.
  unsafe {
    let root = getenv(c"BMO_TESTBED_SCRATCH".as_ptr());
    if root.is_null() || fd < 0 {
      return false;
    }
    let mut link = *b"/proc/self/fd/\0\0\0\0\0\0\0\0\0\0\0\0";
    let (mut left, mut digits) = (fd, 1);
    while left > 9 {
      left /= 10;
      digits += 1;
    }
    left = fd;
    for place in (0..digits).rev() {
      link[14 + place] = b'0' + (left % 10) as u8;
      left /= 10;
    }
    let mut path = [0u8; 4096];
    let length = readlink(link.as_ptr().cast(), path.as_mut_ptr(), path.len());
    let mut at = 0isize;
    while *root.offset(at) != 0 {
      if at >= length || path[at as usize] != *root.offset(at) as u8 {
        return false;
      }
      at += 1;
    }
    at > 0 && at < length && path[at as usize] == b'/'
  }
}

/// # Safety
/// As the C library's own `fsync`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fsync(fd: c_int) -> c_int {
  // SAFETY: the call takes the descriptor alone.
  unsafe { if scratch(fd) { 0 } else { syscall(SYNCS.0, fd) as c_int } }
}

/// # Safety
/// As the C library's own `fdatasync`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fdatasync(fd: c_int) -> c_int {
  // SAFETY: the call takes the descriptor alone.
  unsafe { if scratch(fd) { 0 } else { syscall(SYNCS.1, fd) as c_int } }
}
