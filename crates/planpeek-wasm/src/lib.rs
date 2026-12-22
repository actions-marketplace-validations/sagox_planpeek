use std::cell::RefCell;

thread_local! {
    static RESULT_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_result(bytes: Vec<u8>) {
    RESULT_BUF.with(|buf| {
        *buf.borrow_mut() = bytes;
    });
}

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// # Safety
/// `ptr` must have been allocated by `alloc(len)`.
#[no_mangle]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        drop(Vec::from_raw_parts(ptr, 0, len));
    }
}

#[no_mangle]
pub extern "C" fn result_ptr() -> *const u8 {
    RESULT_BUF.with(|buf| buf.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn result_len() -> usize {
    RESULT_BUF.with(|buf| buf.borrow().len())
}

/// Returns 0 on success (JSON stored in result buffer), 1 on error (UTF-8 error string stored).
/// # Safety
/// `ptr` must point to `len` valid UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn analyze_plan(ptr: *const u8, len: usize, threshold_x100: u32) -> u32 {
    let slice = std::slice::from_raw_parts(ptr, len);
    let Ok(input) = std::str::from_utf8(slice) else {
        set_result(b"invalid UTF-8 input".to_vec());
        return 1;
    };
    let threshold = (threshold_x100 as f64) / 100.0;
    match planpeek_core::analyze_str(input, threshold.max(1.0)) {
        Ok(rep) => {
            set_result(rep.to_json().into_bytes());
            0
        }
        Err(e) => {
            set_result(e.into_bytes());
            1
        }
    }
}

/// Returns 0 on success (DiffReport JSON stored in result buffer), 1 on error.
/// # Safety
/// `ptr_a`/`len_a` and `ptr_b`/`len_b` must point to valid UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn diff_plans(
    ptr_a: *const u8,
    len_a: usize,
    ptr_b: *const u8,
    len_b: usize,
) -> u32 {
    let slice_a = std::slice::from_raw_parts(ptr_a, len_a);
    let slice_b = std::slice::from_raw_parts(ptr_b, len_b);
    let (Ok(a), Ok(b)) = (std::str::from_utf8(slice_a), std::str::from_utf8(slice_b)) else {
        set_result(b"invalid UTF-8 input".to_vec());
        return 1;
    };
    match planpeek_core::diff_strs(a, b, 10.0, 10.0) {
        Ok(rep) => {
            set_result(rep.to_json().into_bytes());
            0
        }
        Err(e) => {
            set_result(e.into_bytes());
            1
        }
    }
}

/// Returns 0 on success (SVG bytes stored in result buffer), 1 on error.
/// # Safety
/// `ptr` must point to `len` valid UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn render_flamegraph(ptr: *const u8, len: usize, width: u32) -> u32 {
    let slice = std::slice::from_raw_parts(ptr, len);
    let Ok(input) = std::str::from_utf8(slice) else {
        set_result(b"invalid UTF-8 input".to_vec());
        return 1;
    };
    match planpeek_core::analyze_str(input, 10.0) {
        Ok(rep) => {
            let svg = planpeek_core::render_flamegraph_svg(&rep, width);
            set_result(svg.into_bytes());
            0
        }
        Err(e) => {
            set_result(e.into_bytes());
            1
        }
    }
}

/// Returns 0 on success (Diff SVG bytes stored in result buffer), 1 on error.
/// # Safety
/// `ptr_a`/`len_a` and `ptr_b`/`len_b` must point to valid UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn render_diff_svg(
    ptr_a: *const u8,
    len_a: usize,
    ptr_b: *const u8,
    len_b: usize,
    width: u32,
) -> u32 {
    let slice_a = std::slice::from_raw_parts(ptr_a, len_a);
    let slice_b = std::slice::from_raw_parts(ptr_b, len_b);
    let (Ok(a), Ok(b)) = (std::str::from_utf8(slice_a), std::str::from_utf8(slice_b)) else {
        set_result(b"invalid UTF-8 input".to_vec());
        return 1;
    };
    match planpeek_core::diff_strs(a, b, 10.0, 10.0) {
        Ok(rep) => {
            let svg = planpeek_core::render_diff_svg(&rep, width);
            set_result(svg.into_bytes());
            0
        }
        Err(e) => {
            set_result(e.into_bytes());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_abi_roundtrip_works() {
        let sample = r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"users","Plan Rows":1,"Actual Total Time":55.0,"Actual Rows":20000,"Actual Loops":1,"Filter":"(email = 'a@b.com'::text)"},"Execution Time":56.0}]"#;
        let ptr = alloc(sample.len());
        unsafe {
            std::ptr::copy_nonoverlapping(sample.as_ptr(), ptr, sample.len());
            let rc = analyze_plan(ptr, sample.len(), 1000);
            dealloc(ptr, sample.len());
            assert_eq!(rc, 0);
            let out_slice = std::slice::from_raw_parts(result_ptr(), result_len());
            let json_out = std::str::from_utf8(out_slice).unwrap();
            assert!(json_out.contains("CREATE INDEX CONCURRENTLY"));
            assert!(json_out.contains("20000.00"));
        }
    }

    #[test]
    fn wasm_diff_svg_roundtrip_works() {
        let before = r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"orders","Plan Rows":1,"Actual Total Time":120.0,"Actual Rows":50000,"Actual Loops":1},"Execution Time":121.0}]"#;
        let after = r#"[{"Plan":{"Node Type":"Index Scan","Index Name":"idx_orders","Relation Name":"orders","Plan Rows":50,"Actual Total Time":1.5,"Actual Rows":50,"Actual Loops":1},"Execution Time":1.6}]"#;
        let pa = alloc(before.len());
        let pb = alloc(after.len());
        unsafe {
            std::ptr::copy_nonoverlapping(before.as_ptr(), pa, before.len());
            std::ptr::copy_nonoverlapping(after.as_ptr(), pb, after.len());
            let rc = render_diff_svg(pa, before.len(), pb, after.len(), 1100);
            dealloc(pa, before.len());
            dealloc(pb, after.len());
            assert_eq!(rc, 0);
            let out_slice = std::slice::from_raw_parts(result_ptr(), result_len());
            let svg_out = std::str::from_utf8(out_slice).unwrap();
            assert!(svg_out.starts_with("<svg "));
            assert!(svg_out.contains("planpeek Plan Diff"));
        }
    }
}
