//! Lets go of the pages of the agent's own program. A sample uses few of them, but the kernel maps the 64 KB or more
//! around each one with it, so that an idle agent holds several megabytes.
//!
//! These pages are unchanged parts of the file. The next use maps them again, from the page cache as a rule. Segments that
//! can be written hold relocations and data and stay. The first segment holds the list of them and goes last. An update
//! puts a new file in place of the old one, whose contents never change while it is mapped. dl_iterate_phdr names the
//! program itself first, so the walk ends after one.

use std::ffi::{c_int, c_void};
use std::ptr;

pub(crate) fn release() {
    unsafe { libc::dl_iterate_phdr(Some(program), ptr::null_mut()) };
}

unsafe extern "C" fn program(info: *mut libc::dl_phdr_info, _: usize, _: *mut c_void) -> c_int {
    let info = unsafe { &*info };
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    let headers = unsafe { std::slice::from_raw_parts(info.dlpi_phdr, info.dlpi_phnum.into()) };
    let clean = headers
        .iter()
        .filter(|header| header.p_type == libc::PT_LOAD && header.p_flags & libc::PF_W == 0);
    for header in clean.rev() {
        let from = info.dlpi_addr as usize + header.p_vaddr as usize;
        let start = from & !(page - 1);
        unsafe { libc::madvise(start as *mut c_void, from + header.p_memsz as usize - start, libc::MADV_DONTNEED) };
    }
    1
}
