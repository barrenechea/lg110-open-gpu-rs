//! The `dlsym` hook, and the `dlsym` of glibc behind it.

use std::arch::naked_asm;
use std::ffi::{CStr, c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::overrides;

#[cfg(not(any(target_arch = "x86_64", target_arch = "loongarch64")))]
compile_error!("the dlsym hook is written for x86_64 and loongarch64");

#[cfg(target_arch = "x86_64")]
const DLSYM_VERSION: &CStr = c"GLIBC_2.2.5";
#[cfg(target_arch = "loongarch64")]
const DLSYM_VERSION: &CStr = c"GLIBC_2.36";

static REAL_DLSYM: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

type Dlsym = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;

#[repr(C)]
struct Answer {
    ours: *mut c_void,
    real_dlsym: *mut c_void,
}

/// Casts a symbol address to the function pointer type `F`.
///
/// # Safety
///
/// `F` must be an `extern "C"` function pointer type with the signature of the function
/// at `address`.
pub(crate) unsafe fn cast_entry<F: Copy>(address: *mut c_void) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    if address.is_null() {
        return None;
    }
    // SAFETY: the caller promises that F is the type of the function here, and the
    // sizes are equal.
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, F>(&address) })
}

/// Returns the address of the `dlsym` of glibc, or null.
pub(crate) fn real_dlsym() -> *mut c_void {
    let known = REAL_DLSYM.load(Ordering::Acquire);
    if !known.is_null() {
        return known;
    }
    // SAFETY: both names are C strings.
    let address =
        unsafe { libc::dlvsym(libc::RTLD_NEXT, c"dlsym".as_ptr(), DLSYM_VERSION.as_ptr()) };
    REAL_DLSYM.store(address, Ordering::Release);
    address
}

/// Looks up a function without the hook.
///
/// # Safety
///
/// `handle` must be a handle that `dlsym` takes, and `F` an `extern "C"` function pointer
/// type with the signature of the function called `name`.
pub(crate) unsafe fn real_entry<F: Copy>(handle: *mut c_void, name: &CStr) -> Option<F> {
    // SAFETY: the address is that of dlsym, and the type is its declaration in dlfcn.h.
    let dlsym: Dlsym = unsafe { cast_entry(real_dlsym()) }?;
    // SAFETY: the caller vouches for the handle, and the name is a C string.
    let address = unsafe { dlsym(handle, name.as_ptr()) };
    // SAFETY: the caller promises that F is the type of this function.
    unsafe { cast_entry(address) }
}

/// Chooses between our function and the real `dlsym` for one lookup.
unsafe extern "C" fn answer(name: *const c_char) -> Answer {
    // SAFETY: the app passes null or a C string to dlsym.
    let ours = unsafe { overrides::find(name, "dlsym") };
    Answer {
        ours,
        real_dlsym: real_dlsym(),
    }
}

// glibc resolves RTLD_NEXT and RTLD_DEFAULT from the return address of dlsym (RETURN_ADDRESS (0)
// in its dlfcn/dlsym.c), so the hook must jump to the real function and leave the address of the
// app in place.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    naked_asm!(
        ".cfi_startproc",
        "push rdi",
        ".cfi_adjust_cfa_offset 8",
        "push rsi",
        ".cfi_adjust_cfa_offset 8",
        "sub rsp, 8",
        ".cfi_adjust_cfa_offset 8",
        "mov rdi, rsi",
        "call {answer}",
        "add rsp, 8",
        ".cfi_adjust_cfa_offset -8",
        "pop rsi",
        ".cfi_adjust_cfa_offset -8",
        "pop rdi",
        ".cfi_adjust_cfa_offset -8",
        "test rax, rax",
        "jne 2f",
        "test rdx, rdx",
        "je 2f",
        "jmp rdx",
        "2:",
        "ret",
        ".cfi_endproc",
        answer = sym answer,
    )
}

#[cfg(target_arch = "loongarch64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    naked_asm!(
        ".cfi_startproc",
        "addi.d $sp, $sp, -32",
        ".cfi_def_cfa_offset 32",
        "st.d $ra, $sp, 24",
        ".cfi_offset 1, -8",
        "st.d $a0, $sp, 16",
        "st.d $a1, $sp, 8",
        "move $a0, $a1",
        "bl {answer}",
        "move $t0, $a0",
        "move $t1, $a1",
        "ld.d $a1, $sp, 8",
        "ld.d $a0, $sp, 16",
        "ld.d $ra, $sp, 24",
        ".cfi_restore 1",
        "addi.d $sp, $sp, 32",
        ".cfi_def_cfa_offset 0",
        "bnez $t0, 2f",
        "beqz $t1, 2f",
        "jr $t1",
        "2:",
        "move $a0, $t0",
        "ret",
        ".cfi_endproc",
        answer = sym answer,
    )
}
