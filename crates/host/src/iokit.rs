//! Matching consumes the dictionary even on failure. Registry properties are returned
//! retained. IOService parents connect whole media to their IOBlockStorageDriver
//! statistics and device characteristics, and accelerators to their model.
//! APFS containers also report Whole and Statistics. Counting them or file-backed
//! disk images would count the underlying drive's traffic twice.
//! Shared system memory has no fixed VRAM capacity.

use std::ffi::{CStr, c_char};
use std::ptr;

use core_foundation::ConcreteCFType;
use core_foundation::base::{CFAllocatorRef, CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::data::CFData;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef, CFMutableDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use libc::{KERN_SUCCESS, kern_return_t, mach_port_t};
use rokan_collect::{Disk, Gpu, InfoDisk};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(port: mach_port_t, matching: CFDictionaryRef, iterator: *mut mach_port_t) -> kern_return_t;
    fn IOIteratorNext(iterator: mach_port_t) -> mach_port_t;
    fn IORegistryEntryCreateCFProperties(entry: mach_port_t, properties: *mut CFMutableDictionaryRef, allocator: CFAllocatorRef, options: u32)
    -> kern_return_t;
    fn IORegistryEntryGetParentEntry(entry: mach_port_t, plane: *const c_char, parent: *mut mach_port_t) -> kern_return_t;
    fn IOObjectRelease(object: mach_port_t) -> kern_return_t;
}

fn with_object<T>(object: mach_port_t, read: impl FnOnce(mach_port_t) -> Option<T>) -> Option<T> {
    if object == 0 {
        return None;
    }
    let value = read(object);
    if unsafe { IOObjectRelease(object) } == KERN_SUCCESS { value } else { None }
}

fn services<T>(class: &CStr, read: impl Fn(mach_port_t, &CFDictionary) -> Option<T>) -> Option<Vec<T>> {
    let matching = unsafe { IOServiceMatching(class.as_ptr()) };
    let mut iterator = 0;
    if matching.is_null() || unsafe { IOServiceGetMatchingServices(0, matching, &mut iterator) } != KERN_SUCCESS {
        return None;
    }
    with_object(iterator, |iterator| {
        let mut found = Vec::new();
        loop {
            let entry = unsafe { IOIteratorNext(iterator) };
            if entry == 0 {
                break;
            }
            if let Some(item) = with_object(entry, |id| read(id, &properties(id)?)) {
                found.push(item);
            }
        }
        Some(found)
    })
}

fn properties(entry: mach_port_t) -> Option<CFDictionary> {
    let mut dict = ptr::null_mut();
    let result = unsafe { IORegistryEntryCreateCFProperties(entry, &mut dict, ptr::null(), 0) };
    (result == KERN_SUCCESS && !dict.is_null()).then(|| unsafe { CFDictionary::wrap_under_create_rule(dict) })
}

fn parent<T>(entry: mach_port_t, read: impl FnOnce(mach_port_t) -> Option<T>) -> Option<T> {
    let mut object = 0;
    if unsafe { IORegistryEntryGetParentEntry(entry, c"IOService".as_ptr(), &mut object) } != KERN_SUCCESS {
        return None;
    }
    with_object(object, read)
}

fn value<T: ConcreteCFType>(dict: &CFDictionary, key: &str) -> Option<T> {
    let raw = *dict.find(CFString::new(key).as_CFTypeRef())?;
    if raw.is_null() {
        return None;
    }
    unsafe { CFType::wrap_under_get_rule(raw) }.downcast_into()
}

fn number(dict: &CFDictionary, key: &str) -> Option<u64> {
    value::<CFNumber>(dict, key)?.to_i64()?.try_into().ok()
}

fn string(dict: &CFDictionary, key: &str) -> Option<String> {
    let text = if let Some(s) = value::<CFString>(dict, key) {
        s.to_string()
    } else {
        let data = value::<CFData>(dict, key)?;
        String::from_utf8_lossy(data.bytes()).trim_end_matches('\0').to_owned()
    };
    (!text.is_empty()).then_some(text)
}

pub(super) fn gpus() -> Vec<Gpu> {
    services(c"IOAccelerator", |entry, props| {
        let model = parent(entry, properties).and_then(|p| string(&p, "model")).or_else(|| string(props, "model"));
        let stats = value::<CFDictionary>(props, "PerformanceStatistics");
        let busy = stats
            .as_ref()
            .and_then(|s| value::<CFNumber>(s, "Device Utilization %"))
            .and_then(|n| n.to_f64())
            .filter(|n| (0.0..=100.0).contains(n))
            .map(|n| n as f32 / 100.0);
        if model.is_none() && busy.is_none() {
            return None;
        }
        Some(Gpu {
            name: model.unwrap_or_default(),
            busy,
            vram_used: stats.as_ref().and_then(|s| number(s, "In use system memory")),
            vram_total: number(props, "VRAM,totalMB").and_then(|mb| mb.checked_mul(1024 * 1024)),
        })
    })
    .unwrap_or_default()
}

fn drives<T>(read: impl Fn(String, &CFDictionary, &CFDictionary, Option<&CFDictionary>) -> Option<T>) -> Option<Vec<T>> {
    services(c"IOMedia", |entry, media| {
        if !bool::from(value::<CFBoolean>(media, "Whole")?) {
            return None;
        }
        let name = string(media, "BSD Name")?;
        parent(entry, |id| {
            let driver = properties(id)?;
            if string(&driver, "IOClass")? != "IOBlockStorageDriver" {
                return None;
            }
            let device = parent(id, properties);
            let protocol = device.as_ref().and_then(|d| value::<CFDictionary>(d, "Protocol Characteristics"));
            if protocol.as_ref().and_then(|p| string(p, "Physical Interconnect")).as_deref() == Some("Virtual Interface") {
                return None;
            }
            read(name, media, &driver, device.as_ref())
        })
    })
}

pub(super) fn io() -> Option<Vec<Disk>> {
    let disks = drives(|name, _, driver, _| {
        let stats = value::<CFDictionary>(driver, "Statistics")?;
        Some(Disk {
            name,
            read: number(&stats, "Bytes (Read)")?,
            written: number(&stats, "Bytes (Write)")?,
        })
    })?;
    (!disks.is_empty()).then_some(disks)
}

pub(super) fn disks() -> Vec<InfoDisk> {
    drives(|name, media, _, device| {
        let size = number(media, "Size")?;
        let details = device.and_then(|p| value::<CFDictionary>(p, "Device Characteristics"));
        let model = details.as_ref().and_then(|d| string(d, "Product Name"));
        let ssd = value::<CFBoolean>(media, "Solid State")
            .map(bool::from)
            .or_else(|| match string(details.as_ref()?, "Medium Type")?.as_str() {
                "Solid State" => Some(true),
                "Rotational" => Some(false),
                _ => None,
            });
        Some(InfoDisk { name, size, model, ssd })
    })
    .unwrap_or_default()
}
