//! A small WMI client for calling ACPI-WMI *getter* methods of laptop firmware (see `oem`).
//!
//! Values cross WMI as VARIANTs with WMI's conventions: `uint32` is passed as `VT_I4`,
//! `uint64` as a `VT_BSTR` string, `uint8[]` as `VT_ARRAY | VT_UI1`, and an embedded object
//! (e.g. MSI's `Package_32`, HP's `hpqBDataIn`) as `VT_UNKNOWN` holding a spawned instance.

use std::mem::ManuallyDrop;

use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayCreateVector, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Variant::{VariantClear, VARENUM, VARIANT, VT_ARRAY, VT_BSTR, VT_I2, VT_I4, VT_UI1, VT_UI2, VT_UI4, VT_UNKNOWN};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_NONSYSTEM_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_FLAG_RETURN_WBEM_COMPLETE,
};

use crate::util::Wide;

pub const E_ACCESS_DENIED: i32 = 0x8004_1003u32 as i32;
pub const E_INVALID_CLASS: i32 = 0x8004_1010u32 as i32;
pub const E_INVALID_NAMESPACE: i32 = 0x8004_100Eu32 as i32;
pub const E_NOT_FOUND: i32 = 0x8004_1002u32 as i32;

/// Initializes COM on this thread (multithreaded) and process-wide security once; both
/// tolerate having been done already.
pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = CoInitializeSecurity(
            None,
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
    }
}

pub fn connect(namespace: &str) -> windows::core::Result<IWbemServices> {
    init_com();
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let svc = loc.ConnectServer(&BSTR::from(namespace), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
        CoSetProxyBlanket(
            &svc,
            10,
            0,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        Ok(svc)
    }
}

pub fn query(svc: &IWbemServices, q: &str, mut f: impl FnMut(&IWbemClassObject)) -> windows::core::Result<()> {
    let e: IEnumWbemClassObject = unsafe { svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)? };
    loop {
        let mut objs: [Option<IWbemClassObject>; 16] = Default::default();
        let mut n = 0u32;
        let hr = unsafe { e.Next(2000, &mut objs, &mut n) };
        for o in objs.iter().take(n as usize).flatten() {
            f(o);
        }
        if hr.is_err() || n == 0 {
            break;
        }
    }
    Ok(())
}

/// The object paths (`__RELPATH`) of a class's instances, e.g.
/// `MSI_ACPI.InstanceName="ACPI\\PNP0C14\\0_0"`.
pub fn instance_paths(svc: &IWbemServices, class: &str) -> windows::core::Result<Vec<String>> {
    let mut out = Vec::new();
    query(svc, &format!("SELECT * FROM {class}"), |o| {
        if let Some(p) = get_string(o, "__RELPATH") {
            out.push(p);
        }
    })?;
    Ok(out)
}

/// An input argument.
pub enum Arg {
    U32(u32),
    Str(String),
    Bytes(Vec<u8>),
    Object(IWbemClassObject),
}

fn variant_of(arg: &Arg) -> windows::core::Result<VARIANT> {
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        match arg {
            Arg::U32(x) => {
                inner.vt = VT_I4;
                inner.Anonymous.lVal = *x as i32;
            }
            Arg::Str(s) => {
                inner.vt = VT_BSTR;
                inner.Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s.as_str()));
            }
            Arg::Bytes(b) => {
                let psa = SafeArrayCreateVector(VT_UI1, 0, b.len() as u32);
                if psa.is_null() {
                    return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_OUTOFMEMORY));
                }
                let mut p = std::ptr::null_mut();
                SafeArrayAccessData(psa, &mut p)?;
                std::ptr::copy_nonoverlapping(b.as_ptr(), p as *mut u8, b.len());
                SafeArrayUnaccessData(psa)?;
                inner.vt = VARENUM(VT_ARRAY.0 | VT_UI1.0);
                inner.Anonymous.parray = psa;
            }
            Arg::Object(o) => {
                inner.vt = VT_UNKNOWN;
                inner.Anonymous.punkVal = ManuallyDrop::new(Some(o.cast()?));
            }
        }
    }
    Ok(v)
}

/// Sets a property of an object (an input-parameter or embedded instance).
pub fn put(obj: &IWbemClassObject, name: &str, arg: &Arg) -> windows::core::Result<()> {
    let mut v = variant_of(arg)?;
    let w = Wide::new(name);
    let r = unsafe { obj.Put(PCWSTR(w.0.as_ptr()), 0, &v, 0) };
    unsafe {
        let _ = VariantClear(&mut v);
    }
    r
}

/// A new instance of `class` (to fill and pass as an embedded-object argument).
pub fn spawn(svc: &IWbemServices, class: &str) -> windows::core::Result<IWbemClassObject> {
    let mut c = None;
    unsafe { svc.GetObject(&BSTR::from(class), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, Some(&mut c), None)? };
    let c = c.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(E_INVALID_CLASS)))?;
    unsafe { c.SpawnInstance(0) }
}

/// The input parameters of `class.method` as `(name, CIM type text)`, e.g.
/// `("Data", "object:Package_32")` or `("IDs", "uint32")`.
pub fn method_inputs(svc: &IWbemServices, class: &str, method: &str) -> windows::core::Result<Vec<(String, String)>> {
    let mut c = None;
    unsafe { svc.GetObject(&BSTR::from(class), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, Some(&mut c), None)? };
    let c = c.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(E_INVALID_CLASS)))?;
    let (mut input, mut output) = (None, None);
    let w = Wide::new(method);
    unsafe { c.GetMethod(PCWSTR(w.0.as_ptr()), 0, &mut input, &mut output)? };
    let mut out = Vec::new();
    let Some(sig) = input else { return Ok(out) };
    unsafe {
        sig.BeginEnumeration(WBEM_FLAG_NONSYSTEM_ONLY.0)?;
        loop {
            let mut name = BSTR::new();
            let mut v = VARIANT::default();
            let (mut ty, mut flavor) = (0i32, 0i32);
            if sig.Next(0, &mut name, &mut v, &mut ty, &mut flavor).is_err() || name.is_empty() {
                let _ = VariantClear(&mut v);
                break;
            }
            let _ = VariantClear(&mut v);
            let n = name.to_string();
            let cimtype = sig
                .GetPropertyQualifierSet(PCWSTR(Wide::new(&n).0.as_ptr()))
                .ok()
                .and_then(|q| {
                    let mut v = VARIANT::default();
                    let w = Wide::new("CIMTYPE");
                    q.Get(PCWSTR(w.0.as_ptr()), 0, &mut v, std::ptr::null_mut()).ok()?;
                    let s = variant_string(&v);
                    let _ = VariantClear(&mut v);
                    s
                })
                .unwrap_or_default();
            out.push((n, cimtype));
        }
        let _ = sig.EndEnumeration();
    }
    Ok(out)
}

/// Calls `method` on the object at `path` with named arguments; returns the out-parameters.
pub fn exec(svc: &IWbemServices, path: &str, class: &str, method: &str, args: &[(&str, Arg)]) -> windows::core::Result<IWbemClassObject> {
    let mut c = None;
    unsafe { svc.GetObject(&BSTR::from(class), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, Some(&mut c), None)? };
    let c = c.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(E_INVALID_CLASS)))?;
    let (mut input, mut output) = (None, None);
    let w = Wide::new(method);
    unsafe { c.GetMethod(PCWSTR(w.0.as_ptr()), 0, &mut input, &mut output)? };
    let inst = match input {
        Some(sig) => {
            let i = unsafe { sig.SpawnInstance(0)? };
            for (name, arg) in args {
                put(&i, name, arg)?;
            }
            Some(i)
        }
        None => None,
    };
    let mut out = None;
    unsafe {
        svc.ExecMethod(
            &BSTR::from(path),
            &BSTR::from(method),
            WBEM_FLAG_RETURN_WBEM_COMPLETE,
            None,
            inst.as_ref(),
            Some(&mut out),
            None,
        )?
    };
    out.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(E_NOT_FOUND)))
}

fn get(obj: &IWbemClassObject, name: &str) -> VARIANT {
    let w = Wide::new(name);
    let mut v = VARIANT::default();
    unsafe {
        let _ = obj.Get(PCWSTR(w.0.as_ptr()), 0, &mut v, None, None);
    }
    v
}

fn variant_string(v: &VARIANT) -> Option<String> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        (inner.vt == VT_BSTR).then(|| inner.Anonymous.bstrVal.to_string())
    }
}

pub fn get_string(obj: &IWbemClassObject, name: &str) -> Option<String> {
    let mut v = get(obj, name);
    let s = variant_string(&v);
    unsafe {
        let _ = VariantClear(&mut v);
    }
    s
}

/// An integer property (uint8/16/32 as their VARIANT types, uint64 as a decimal string).
pub fn get_u64(obj: &IWbemClassObject, name: &str) -> Option<u64> {
    let mut v = get(obj, name);
    let r = unsafe {
        let inner = &v.Anonymous.Anonymous;
        match inner.vt {
            VT_I4 => Some(inner.Anonymous.lVal as u32 as u64),
            VT_UI4 => Some(inner.Anonymous.ulVal as u64),
            VT_I2 => Some(inner.Anonymous.iVal as u16 as u64),
            VT_UI2 => Some(inner.Anonymous.uiVal as u64),
            VT_UI1 => Some(inner.Anonymous.bVal as u64),
            VT_BSTR => inner.Anonymous.bstrVal.to_string().trim().parse().ok(),
            _ => None,
        }
    };
    unsafe {
        let _ = VariantClear(&mut v);
    }
    r
}

/// A `uint8[]` property.
pub fn get_bytes(obj: &IWbemClassObject, name: &str) -> Option<Vec<u8>> {
    let mut v = get(obj, name);
    let r = unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt.0 & VT_ARRAY.0 != 0 && inner.vt.0 & 0xFFF == VT_UI1.0 && !inner.Anonymous.parray.is_null() {
            let psa = inner.Anonymous.parray;
            match (SafeArrayGetLBound(psa, 1), SafeArrayGetUBound(psa, 1)) {
                (Ok(lo), Ok(hi)) if hi >= lo => {
                    let n = (hi - lo + 1) as usize;
                    let mut p = std::ptr::null_mut();
                    if SafeArrayAccessData(psa, &mut p).is_ok() {
                        let out = std::slice::from_raw_parts(p as *const u8, n).to_vec();
                        let _ = SafeArrayUnaccessData(psa);
                        Some(out)
                    } else {
                        None
                    }
                }
                (Ok(_), Ok(_)) => Some(Vec::new()),
                _ => None,
            }
        } else {
            None
        }
    };
    unsafe {
        let _ = VariantClear(&mut v);
    }
    r
}

/// An embedded-object property.
pub fn get_object(obj: &IWbemClassObject, name: &str) -> Option<IWbemClassObject> {
    let mut v = get(obj, name);
    let r = unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt == VT_UNKNOWN {
            inner.Anonymous.punkVal.as_ref().and_then(|u| u.cast::<IWbemClassObject>().ok())
        } else {
            None
        }
    };
    unsafe {
        let _ = VariantClear(&mut v);
    }
    r
}

/// The HRESULT of a WMI error, for status messages.
pub fn code(e: &windows::core::Error) -> i32 {
    e.code().0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executes_a_read_only_method() {
        // StdRegProv.GetStringValue is a static, read-only method present on every Windows:
        // exercises method lookup, uint32 and string arguments, and reading out-parameters.
        let svc = connect("ROOT\\default").expect("connect");
        let out = exec(
            &svc,
            "StdRegProv",
            "StdRegProv",
            "GetStringValue",
            &[
                ("hDefKey", Arg::U32(0x8000_0002)),
                ("sSubKeyName", Arg::Str("HARDWARE\\DESCRIPTION\\System\\BIOS".into())),
                ("sValueName", Arg::Str("SystemManufacturer".into())),
            ],
        )
        .expect("exec");
        assert_eq!(get_u64(&out, "ReturnValue"), Some(0));
        let maker = get_string(&out, "sValue").unwrap_or_default();
        println!("SystemManufacturer via WMI: {maker:?}");
        assert!(!maker.is_empty());
        let ins = method_inputs(&svc, "StdRegProv", "GetStringValue").unwrap();
        assert!(ins.iter().any(|(n, t)| n == "hDefKey" && t == "uint32"), "{ins:?}");
    }

    #[test]
    fn round_trips_bytes_through_an_instance() {
        // Win32_SID has a uint8[] property: put bytes into a spawned instance and read them
        // back (the same path MSI's Package_32 and HP's hpqBDataIn arguments take).
        let svc = connect("ROOT\\cimv2").expect("connect");
        let o = spawn(&svc, "Win32_SID").expect("spawn");
        let data: Vec<u8> = (0..32).collect();
        put(&o, "BinaryRepresentation", &Arg::Bytes(data.clone())).expect("put");
        assert_eq!(get_bytes(&o, "BinaryRepresentation"), Some(data));
        put(&o, "SidLength", &Arg::U32(32)).expect("put u32");
        assert_eq!(get_u64(&o, "SidLength"), Some(32));
        // Embedded-object VARIANT round trip.
        let holder = spawn(&svc, "Win32_SID").expect("spawn");
        let v = variant_of(&Arg::Object(o)).expect("object variant");
        let mut v = v;
        unsafe {
            assert_eq!(v.Anonymous.Anonymous.vt, VT_UNKNOWN);
            let _ = VariantClear(&mut v);
        }
        drop(holder);
    }
}
