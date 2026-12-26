//! Mirrors RokanKit/PagedRows.swift. Never index a newer publication with an old row index.
const SIZE: u32 = 200;

pub struct PagedRows<T> {
    version: u64,
    count: u32,
    stamps: Vec<u64>,
    recent: Vec<(u32, Vec<T>)>,
}

impl<T> Default for PagedRows<T> {
    fn default() -> Self {
        Self {
            version: 0,
            count: 0,
            stamps: Vec::new(),
            recent: Vec::new(),
        }
    }
}
impl<T> PagedRows<T> {
    pub fn update(&mut self, version: u64, count: u32, stamps: Vec<u64>) {
        self.recent.retain(|(n, _)| {
            let i = *n as usize;
            stamps.get(i).is_some_and(|s| Some(s) == self.stamps.get(i))
        });
        self.stamps = stamps;
        self.version = version;
        self.count = count;
    }

    pub fn row(&mut self, index: u32, mut read: impl FnMut(u32, u32) -> (u64, Vec<T>)) -> Option<&T> {
        if index >= self.count {
            return None;
        }
        let number = index / SIZE;
        if let Some(i) = self.recent.iter().rposition(|(n, _)| *n == number) {
            self.recent[i..].rotate_left(1);
        } else {
            let mut page = read(number * SIZE, SIZE);
            if page.0 != self.version {
                page = read(number * SIZE, SIZE);
                if page.0 != self.version {
                    return None;
                }
            }
            if self.recent.len() == 8 {
                self.recent.remove(0);
            }
            self.recent.push((number, page.1));
        }
        self.recent.last()?.1.get((index % SIZE) as usize)
    }
}

#[test]
fn paged_refetches_changed_blocks() {
    let mut rows = PagedRows::default();
    rows.update(1, 401, vec![1, 1, 1]);
    for i in [0, 200, 400] {
        assert_eq!(
            rows.row(i, |offset, n| {
                assert_eq!(n, 200);
                (1, vec![offset])
            }),
            Some(&i)
        );
    }
    rows.update(2, 401, vec![1, 2, 1]);
    assert_eq!(rows.row(0, |_, _| panic!()), Some(&0));
    let mut attempts = 0;
    assert_eq!(
        rows.row(200, |_, _| {
            attempts += 1;
            (attempts, vec![42])
        }),
        Some(&42)
    );
    assert_eq!(attempts, 2);
    assert_eq!(rows.row(401, |_, _| panic!()), None);
    rows.update(3, 1_800, vec![3; 9]);
    let fetch = |offset, _| (3, vec![offset]);
    for offset in (0..1_600).step_by(200) {
        assert_eq!(rows.row(offset, fetch), Some(&offset));
    }
    assert_eq!(rows.row(0, |_, _| panic!()), Some(&0));
    assert_eq!(rows.row(1_600, fetch), Some(&1_600));
    assert_eq!(rows.row(200, |_, _| (4, vec![0])), None);
    assert_eq!(rows.row(200, fetch), Some(&200));
}
