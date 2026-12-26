//! Each connection adds two seconds of debt. A shot that never connected takes
//! back its own charge only: the debt of the others is counted again without it,
//! because debt that has run out in the meantime cannot be given back. Charges
//! too old for that are settled. Keys without debt are forgotten.
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub(crate) type Key = (IpAddr, u16);
const COST: Duration = Duration::from_secs(2);

struct Account {
    settled: Instant,
    charges: Vec<Instant>,
}
impl Account {
    fn debt(&self) -> Instant {
        self.charges.iter().fold(self.settled, |until, at| until.max(*at) + COST)
    }
}

#[derive(Default)]
pub(crate) struct Budget(HashMap<Key, Account>);

pub(crate) fn shared() -> &'static Mutex<Budget> {
    static BUDGET: LazyLock<Mutex<Budget>> = LazyLock::new(Mutex::default);
    &BUDGET
}

impl Budget {
    pub fn reserve(&mut self, key: Key, now: Instant) -> bool {
        self.0.retain(|_, account| account.debt() > now);
        if self.0.get(&key).is_some_and(|account| account.debt() > now + COST * 4) {
            return false;
        }
        self.charge(key, now);
        true
    }
    pub fn charge(&mut self, key: Key, now: Instant) {
        let account = self.0.entry(key).or_insert_with(|| Account {
            settled: now,
            charges: Vec::new(),
        });
        let old = account.charges.iter().take_while(|at| **at + COST * 5 < now).count();
        for at in account.charges.drain(..old) {
            account.settled = account.settled.max(at) + COST;
        }
        account.charges.push(now);
    }
    pub fn refund(&mut self, key: Key, at: Instant) {
        if let Some(account) = self.0.get_mut(&key)
            && let Some(i) = account.charges.iter().position(|charge| *charge == at)
        {
            account.charges.remove(i);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;
    use std::time::{Duration, Instant};
    fn key() -> (IpAddr, u16) {
        ([192, 0, 2, 1].into(), 22)
    }
    #[test]
    fn budget_allows_five_then_one_every_two_seconds() {
        let mut b = Budget::default();
        let t = Instant::now();
        for _ in 0..5 {
            assert!(b.reserve(key(), t));
        }
        for ms in [0, 1999, 2000, 2001, 3999, 4000] {
            assert_eq!(b.reserve(key(), t + Duration::from_millis(ms)), matches!(ms, 2000 | 4000));
        }
        assert!(b.reserve((key().0, 80), t + Duration::from_secs(4)));
    }
    #[test]
    fn budget_is_shared_by_runs_and_survives_a_restart() {
        let t = Instant::now();
        for i in 0..10 {
            assert_eq!(shared().lock().unwrap().reserve(key(), t), i < 5);
        }
    }
    #[test]
    fn budget_gives_back_what_never_connected() {
        let mut b = Budget::default();
        let t = Instant::now();
        for _ in 0..5 {
            assert!(b.reserve(key(), t));
        }
        for _ in 0..8 {
            b.refund(key(), t);
        }
        for i in 0..6 {
            assert_eq!(b.reserve(key(), t), i < 5);
        }
    }
    #[test]
    fn budget_gives_back_no_debt_that_has_run_out() {
        let mut b = Budget::default();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        assert!(b.reserve(key(), t));
        assert!(b.reserve(key(), at(1900)));
        b.refund(key(), t);
        for i in 0..5 {
            assert_eq!(b.reserve(key(), at(1900)), i < 4);
        }
    }
}
