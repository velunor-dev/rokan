//! Graphics cards. Their names and memory come from the kernel (D3DKMT), which counts per card and answers in well under
//! a millisecond, also to the system account in session 0. They are listed at every reading, which leaves out one that
//! was removed and finds a new one.
//!
//! The kernel's times of the engines stand still where the card schedules itself (HAGS, the default on newer
//! computers). So the load comes from the performance counters, as in Task Manager. They have an instance for each
//! engine that a process uses. One query stays open and finds new processes by itself. An engine's load is the sum over
//! the processes, a card's that of its busiest engine. The counters measure from one reading to the next, so the first
//! one has no load. Everyone who reads shares them. A reading that comes less than SHORTEST after the last gets the
//! same load. Without the counters the cards have no load, and they are looked for again after RETRY.
//!
//! Memory is the card's own as Windows manages it, a few percent less than what is built in. A card without any reports
//! what it uses of the computer's, without a total.
//!
//! The bits of D3DKMT_ADAPTERTYPE are in d3dkmthk.h: 0 renders, 2 is a software device such as the Microsoft Basic
//! Render Driver, 6 is a display without a card. The basic display driver does not render. VIRTUAL are the vendors of
//! the cards that virtual machines make up: VMware, VirtualBox, Parallels, Red Hat and QEMU.

use std::collections::HashMap;

const VIRTUAL: [u32; 6] = [0x15ad, 0x80ee, 0x1ab8, 0x1af4, 0x1b36, 0x1234];

type Luid = [u32; 2];

fn listed_card(kind: u32, vendor: u32) -> bool {
    kind & 0b100_0101 == 1 && !VIRTUAL.contains(&vendor)
}

fn engine(instance: &str) -> Option<(Luid, &str)> {
    let engine = instance.split_once("_luid_")?.1.split_once("_engtype_")?.0;
    let mut words = engine.split('_').map(|word| u32::from_str_radix(word.strip_prefix("0x")?, 16).ok());
    Some(([words.next()??, words.next()??], engine))
}

fn loads<'a>(instances: impl Iterator<Item = (&'a str, f64)>) -> HashMap<Luid, f32> {
    let mut engines: HashMap<_, f64> = HashMap::new();
    for (engine, percent) in instances.filter_map(|(instance, percent)| Some((engine(instance)?, percent))) {
        *engines.entry(engine).or_default() += percent;
    }
    let mut loads: HashMap<_, f32> = HashMap::new();
    for ((card, _), percent) in engines {
        let load = loads.entry(card).or_default();
        *load = load.max((percent / 100.0).clamp(0.0, 1.0) as f32);
    }
    loads
}

#[cfg(windows)]
pub(super) mod native {
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use rokan_collect::Gpu;
    use windows_sys::Wdk::Graphics::Direct3D::*;
    use windows_sys::Win32::System::Performance::*;
    use windows_sys::core::w;

    use super::super::{lock, native::text};
    use super::*;

    const SHORTEST: Duration = Duration::from_millis(500);
    const RETRY: Duration = Duration::from_secs(60);

    struct Query {
        handle: isize,
        counter: isize,
    }

    impl Drop for Query {
        fn drop(&mut self) {
            unsafe { PdhCloseQuery(self.handle) };
        }
    }

    struct Counters {
        query: Option<Query>,
        asked: Option<Instant>,
        loads: Option<HashMap<Luid, f32>>,
    }

    static COUNTERS: Mutex<Counters> = Mutex::new(Counters {
        query: None,
        asked: None,
        loads: None,
    });

    pub fn cards() -> Vec<Gpu> {
        let mut cards = Vec::new();
        for adapter in adapters() {
            let card = card(&adapter);
            unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: adapter.hAdapter }) };
            cards.extend(card);
        }
        if cards.is_empty() {
            return Vec::new();
        }
        let mut counters = lock(&COUNTERS);
        counters.read();
        let busy = |luid| Some(counters.loads.as_ref()?.get(&luid).copied().unwrap_or(0.0));
        cards.into_iter().map(|(luid, card)| Gpu { busy: busy(luid), ..card }).collect()
    }

    impl Counters {
        fn read(&mut self) {
            let pause = if self.query.is_some() { SHORTEST } else { RETRY };
            if self.asked.is_some_and(|asked| asked.elapsed() < pause) {
                return;
            }
            self.asked = Some(Instant::now());
            match &self.query {
                Some(query) => {
                    self.loads = percentages(query);
                    if self.loads.is_none() {
                        self.query = None;
                    }
                }
                None => self.query = open(),
            }
        }
    }

    fn open() -> Option<Query> {
        let mut handle = 0;
        if unsafe { PdhOpenQueryW(null(), 0, &mut handle) } != 0 {
            return None;
        }
        let mut query = Query { handle, counter: 0 };
        unsafe {
            if PdhAddEnglishCounterW(query.handle, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut query.counter) != 0 {
                return None;
            }
            PdhCollectQueryData(query.handle);
        }
        Some(query)
    }

    fn percentages(query: &Query) -> Option<HashMap<Luid, f32>> {
        let (mut size, mut count) = (0, 0);
        unsafe {
            if PdhCollectQueryData(query.handle) != 0
                || PdhGetFormattedCounterArrayW(query.counter, PDH_FMT_DOUBLE, &mut size, &mut count, null_mut()) != PDH_MORE_DATA
            {
                return None;
            }
            let mut data = vec![0u64; (size as usize).div_ceil(8)];
            let items = data.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(query.counter, PDH_FMT_DOUBLE, &mut size, &mut count, items) != 0 {
                return None;
            }
            let items = std::slice::from_raw_parts(items, count as usize);
            let valid = items
                .iter()
                .filter(|item| matches!(item.FmtValue.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA));
            let named: Vec<_> = valid.map(|item| (name(item.szName), item.FmtValue.Anonymous.doubleValue)).collect();
            Some(loads(named.iter().map(|(name, percent)| (name.as_str(), *percent))))
        }
    }

    fn name(text: *const u16) -> String {
        let length = (0..).take_while(|&at| unsafe { *text.add(at) } != 0).count();
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
    }

    fn adapters() -> Vec<D3DKMT_ADAPTERINFO> {
        let mut list = D3DKMT_ENUMADAPTERS2 {
            NumAdapters: 0,
            pAdapters: null_mut(),
        };
        if unsafe { D3DKMTEnumAdapters2(&mut list) } < 0 {
            return Vec::new();
        }
        let mut adapters = vec![unsafe { zeroed::<D3DKMT_ADAPTERINFO>() }; list.NumAdapters as usize];
        list.pAdapters = adapters.as_mut_ptr();
        let told = unsafe { D3DKMTEnumAdapters2(&mut list) } >= 0;
        adapters.truncate(if told { list.NumAdapters as usize } else { 0 });
        adapters
    }

    fn card(adapter: &D3DKMT_ADAPTERINFO) -> Option<(Luid, Gpu)> {
        let kind = unsafe { ask::<D3DKMT_ADAPTERTYPE>(adapter, KMTQAITYPE_ADAPTERTYPE)?.Anonymous.Value };
        let vendor = ask::<D3DKMT_QUERY_DEVICE_IDS>(adapter, KMTQAITYPE_PHYSICALADAPTERDEVICEIDS)?.DeviceIds.VendorID;
        if !listed_card(kind, vendor) {
            return None;
        }
        let name = text(&ask::<D3DKMT_ADAPTERREGISTRYINFO>(adapter, KMTQAITYPE_ADAPTERREGISTRYINFO)?.AdapterString);
        let segments = unsafe { count(adapter, D3DKMT_QUERYSTATISTICS_ADAPTER, 0)?.AdapterInformation.NbSegments };
        let (mut own, mut limit, mut shared) = (0, 0, 0);
        for id in 0..segments {
            let segment = unsafe { count(adapter, D3DKMT_QUERYSTATISTICS_SEGMENT, id)?.SegmentInformation };
            if segment.Aperture == 0 {
                own += segment.BytesResident;
                limit += segment.CommitLimit;
            } else {
                shared += segment.BytesResident;
            }
        }
        let luid = adapter.AdapterLuid;
        let card = Gpu {
            name,
            busy: None,
            vram_used: Some(if limit > 0 { own } else { shared }),
            vram_total: (limit > 0).then_some(limit),
        };
        Some(([luid.HighPart as u32, luid.LowPart], card))
    }

    fn ask<T>(adapter: &D3DKMT_ADAPTERINFO, what: KMTQUERYADAPTERINFOTYPE) -> Option<T> {
        let mut answer = unsafe { zeroed::<T>() };
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: adapter.hAdapter,
            Type: what,
            pPrivateDriverData: (&raw mut answer).cast(),
            PrivateDriverDataSize: size_of::<T>() as u32,
        };
        (unsafe { D3DKMTQueryAdapterInfo(&mut query) } >= 0).then_some(answer)
    }

    fn count(adapter: &D3DKMT_ADAPTERINFO, what: D3DKMT_QUERYSTATISTICS_TYPE, id: u32) -> Option<D3DKMT_QUERYSTATISTICS_RESULT> {
        let mut query = unsafe { zeroed::<D3DKMT_QUERYSTATISTICS>() };
        query.Type = what;
        query.AdapterLuid = adapter.AdapterLuid;
        query.Anonymous.QuerySegment.SegmentId = id;
        (unsafe { D3DKMTQueryStatistics(&raw mut query) } >= 0).then_some(query.QueryResult)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cards_that_exist_are_listed() {
        for (kind, vendor, listed) in [
            (0b11_0000_1011, 0x10de, true),
            (0b10_0011, 0x8086, true),
            (0b1_0001, 0x1002, true),
            (0b1000_0001, 0x10de, true),
            (0b1_0000_0101, 0x1414, false),
            (0b1010, 0x1414, false),
            (0b1010, 0x102b, false),
            (0b100_0011, 0x1414, false),
            (0b1011, 0x15ad, false),
            (0b1011, 0x80ee, false),
        ] {
            assert_eq!(listed_card(kind, vendor), listed, "{kind:b} {vendor:x}");
        }
    }

    #[test]
    fn the_busiest_engine_is_the_load() {
        let [first, second] = [[0, 0xddbe], [1, 0xfb29]];
        let instances = [
            ("pid_4_luid_0x00000000_0x0000DDBE_phys_0_eng_0_engtype_3D", 30.0),
            ("pid_1372_luid_0x00000000_0x0000DDBE_phys_0_eng_0_engtype_3D", 20.0),
            ("pid_1372_luid_0x00000000_0x0000DDBE_phys_0_eng_3_engtype_Copy", 25.0),
            ("pid_1372_luid_0x00000000_0x0000DDBE_phys_0_eng_4_engtype_Copy", 26.0),
            ("pid_4_luid_0x00000001_0x0000FB29_phys_0_eng_0_engtype_3D", 70.0),
            ("pid_9_luid_0x00000001_0x0000FB29_phys_0_eng_0_engtype_3D", 31.0),
            ("pid_9_luid_0x00000001_phys_0_eng_0_engtype_3D", 99.0),
            ("_Total", 99.0),
        ];
        assert_eq!(loads(instances.into_iter()), HashMap::from([(first, 0.5), (second, 1.0)]));
    }

    #[cfg(windows)]
    #[test]
    fn cards_have_a_load_from_the_second_reading_on() {
        use crate::windows::native::{info, reading};

        reading();
        std::thread::sleep(std::time::Duration::from_secs(1));
        let Some(cards) = reading().gpu else { return };
        for card in &cards {
            assert!(!card.name.is_empty());
            assert!(card.busy.is_some_and(|busy| (0.0..=1.0).contains(&busy)), "{card:?}");
            assert!(card.vram_total.is_none_or(|total| card.vram_used.unwrap() <= total), "{card:?}");
        }
        assert_eq!(reading().gpu.unwrap()[0].busy, cards[0].busy, "too soon for another");
        let names = |cards: &[rokan_collect::Gpu]| cards.iter().map(|card| card.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&info().gpus), names(&cards));
    }
}
