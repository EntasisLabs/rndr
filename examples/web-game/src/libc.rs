//! What the C library that reads FBX files wants from the system. There is none in
//! a browser, so `build.sh` has it call these.

use std::alloc::{alloc, dealloc, realloc, Layout};
use std::ffi::{c_char, c_int, c_void, CStr};

macro_rules! math {
    ($($name:ident($($arg:ident),*) = $value:expr;)*) => {$(
        #[no_mangle]
        extern "C" fn $name($($arg: f64),*) -> f64 {
            $value
        }
    )*};
}

math! {
    ufbx_sqrt(x) = x.sqrt();
    ufbx_sin(x) = x.sin();
    ufbx_cos(x) = x.cos();
    ufbx_tan(x) = x.tan();
    ufbx_asin(x) = x.asin();
    ufbx_acos(x) = x.acos();
    ufbx_atan(x) = x.atan();
    ufbx_atan2(y, x) = y.atan2(x);
    ufbx_pow(x, y) = x.powf(y);
    ufbx_fmin(a, b) = a.min(b);
    ufbx_fmax(a, b) = a.max(b);
    ufbx_fabs(x) = x.abs();
    ufbx_copysign(x, y) = x.copysign(y);
    ufbx_rint(x) = x.round_ties_even();
    ufbx_floor(x) = x.floor();
    ufbx_ceil(x) = x.ceil();
    ufbx_nextafter(x, y) = if x.is_nan() || y.is_nan() {
        f64::NAN
    } else if y > x {
        x.next_up()
    } else if y < x {
        x.next_down()
    } else {
        y
    };
}

#[no_mangle]
extern "C" fn ufbx_isnan(x: f64) -> c_int {
    x.is_nan().into()
}

/// # Safety
/// As in C, for this and all below.
#[no_mangle]
unsafe extern "C" fn ufbx_strlen(text: *const c_char) -> usize {
    CStr::from_ptr(text).count_bytes()
}

#[no_mangle]
unsafe extern "C" fn ufbx_memcpy(
    to: *mut c_void,
    from: *const c_void,
    count: usize,
) -> *mut c_void {
    ufbx_memmove(to, from, count)
}

#[no_mangle]
unsafe extern "C" fn ufbx_memmove(
    to: *mut c_void,
    from: *const c_void,
    count: usize,
) -> *mut c_void {
    if count > 0 {
        to.cast::<u8>().copy_from(from.cast(), count);
    }
    to
}

#[no_mangle]
unsafe extern "C" fn ufbx_memset(to: *mut c_void, byte: c_int, count: usize) -> *mut c_void {
    if count > 0 {
        to.cast::<u8>().write_bytes(byte as u8, count);
    }
    to
}

/// Empty when there is nothing, since C can have a null pointer for that.
unsafe fn bytes<'a>(at: *const c_void, count: usize) -> &'a [u8] {
    if count == 0 {
        return &[];
    }
    std::slice::from_raw_parts(at.cast(), count)
}

#[no_mangle]
unsafe extern "C" fn ufbx_memchr(at: *const c_void, byte: c_int, count: usize) -> *const c_void {
    let mut all = bytes(at, count).iter();
    let found = all.position(|b| *b == byte as u8);
    found.map_or(std::ptr::null(), |place| at.byte_add(place))
}

#[no_mangle]
unsafe extern "C" fn ufbx_memcmp(a: *const c_void, b: *const c_void, count: usize) -> c_int {
    bytes(a, count).cmp(bytes(b, count)) as c_int
}

#[no_mangle]
unsafe extern "C" fn ufbx_strcmp(a: *const c_char, b: *const c_char) -> c_int {
    CStr::from_ptr(a).cmp(CStr::from_ptr(b)) as c_int
}

#[no_mangle]
unsafe extern "C" fn ufbx_strncmp(a: *const c_char, b: *const c_char, count: usize) -> c_int {
    for place in 0..count {
        let [a, b] = [a, b].map(|text| *text.add(place) as u8);
        if a != b || a == 0 {
            return c_int::from(a) - c_int::from(b);
        }
    }
    0
}

/// Enough for anything in C.
const ALIGN: usize = 16;

fn layout(size: usize) -> Option<Layout> {
    Layout::from_size_align(size.max(1), ALIGN).ok()
}

#[no_mangle]
unsafe extern "C" fn ufbx_malloc(size: usize) -> *mut c_void {
    layout(size).map_or(std::ptr::null_mut(), |layout| alloc(layout).cast())
}

#[no_mangle]
unsafe extern "C" fn ufbx_realloc(old: *mut c_void, from: usize, to: usize) -> *mut c_void {
    if old.is_null() {
        return ufbx_malloc(to);
    }
    match (layout(from), layout(to)) {
        (Some(layout), Some(_)) => realloc(old.cast(), layout, to.max(1)).cast(),
        _ => std::ptr::null_mut(),
    }
}

#[no_mangle]
unsafe extern "C" fn ufbx_free(old: *mut c_void, size: usize) {
    if let Some(layout) = layout(size).filter(|_| !old.is_null()) {
        dealloc(old.cast(), layout);
    }
}
