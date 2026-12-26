//! The selected row belongs to the list. It is chosen in the same update that brings a new
//! list or filter, always from the visible rows: the target, the row selected before, the first.
//! A target names a row by what stays the same across reads, because the list that holds
//! it may still be on its way. It waits for one list and clears a filter that hides it. A jump
//! that fits no row, or more than one, selects nothing.
use super::*;
use crate::text::TextQuery;
use display::{indices, names_match, visible_for_attention};

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SiteTarget {
    Saved { name: String },
    Named { name: String },
    Block { names: Vec<String>, listen: Vec<String> },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CertTarget {
    Saved(String),
    Renewed(String),
    Used { binding: Option<CertRef>, path: String },
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SitesPane {
    pub version: u64,
    /// Only when it differs from the version the client holds.
    pub list: Option<SitesView>,
    pub rows: Vec<u32>,
    pub handwritten: u32,
    pub manual: Option<bool>,
    pub query: String,
    pub selected: Option<u32>,
    /// Changes when a target was selected and has to be scrolled into view.
    pub reveal: u64,
    pub detail: Option<SiteDetail>,
    pub cert: Option<CertItem>,
    pub log: Option<String>,
    pub saved: Option<SavedSite>,
    /// The stopped service, for its start button.
    pub nginx: Option<Service>,
}
#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SavedSite {
    pub name: String,
    pub result: SiteResult,
}
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CertsPane {
    pub version: u64,
    /// Only when it differs from the version the client holds.
    pub list: Option<CertView>,
    pub rows: Vec<u32>,
    pub unreadable: Vec<u32>,
    pub attention: bool,
    pub query: String,
    pub selected: Option<u32>,
    /// The certificate of a jump is not in the list that was read for it.
    pub missing: bool,
    pub reveal: u64,
}

pub(super) struct Pick<T, F> {
    pub filter: F,
    pub query: String,
    pub rows: Vec<u32>,
    pub selected: Option<u32>,
    pub target: Option<T>,
    pub reveal: u64,
}
impl<T, F: Default> Default for Pick<T, F> {
    fn default() -> Self {
        Self {
            filter: F::default(),
            query: String::new(),
            rows: vec![],
            selected: None,
            target: None,
            reveal: 0,
        }
    }
}
impl<T, F: Default> Pick<T, F> {
    pub fn unfilter(&mut self) {
        self.filter = F::default();
        self.query.clear();
    }
    fn place(&mut self, arrived: bool, jump: bool, matches: Vec<u32>, kept: Option<u32>, visible: impl Fn(&Self) -> Vec<u32>) -> bool {
        let old = (std::mem::take(&mut self.rows), self.selected, self.reveal);
        self.rows = visible(self);
        let waiting = self.target.is_some();
        if waiting && let [row] = matches[..] {
            self.target = None;
            self.reveal += 1;
            if !self.rows.contains(&row) {
                self.unfilter();
                self.rows = visible(self);
            }
            self.selected = Some(row);
            return true;
        }
        if arrived {
            self.target = None;
        }
        self.selected = if waiting && jump {
            None
        } else {
            kept.filter(|i| self.rows.contains(i)).or_else(|| self.rows.first().copied())
        };
        old != (self.rows.clone(), self.selected, self.reveal)
    }
}

fn first<T>(rows: &[T], fits: impl Fn(&T) -> bool) -> Option<u32> {
    rows.iter().position(fits).map(|i| i as u32)
}

impl SiteTarget {
    fn fits(&self, site: &SiteItem) -> bool {
        match self {
            Self::Saved { name } | Self::Named { name } => site.name.as_ref() == Some(name),
            Self::Block { names, listen } => {
                site.listen == *listen && names.is_empty() == site.domains.is_empty() && names.iter().all(|n| site.domains.contains(n))
            }
        }
    }
}
impl CertTarget {
    fn fits(&self, cert: &CertItem) -> bool {
        match self {
            Self::Saved(saved) => matches!(&cert.binding, Some(CertRef::Rokan { id }) if id == saved),
            Self::Renewed(name) => cert.certbot.as_ref().is_some_and(|bot| bot.name == *name),
            Self::Used { binding: Some(binding), .. } => cert.binding.as_ref() == Some(binding),
            Self::Used { path, .. } => cert.paths.contains(path),
        }
    }
}
fn same_site(a: &SiteItem, b: &SiteItem) -> bool {
    a.file == b.file && a.line == b.line
}

impl State {
    pub(super) fn site(&self) -> Option<&SiteItem> {
        self.sites.as_ref()?.sites.get(self.site_pick.selected? as usize)
    }
    pub(super) fn cert(&self) -> Option<&CertItem> {
        self.certs.as_ref()?.certs.get(self.cert_pick.selected? as usize)
    }
    pub(super) fn place_sites(&mut self, list: Option<SitesView>) -> bool {
        let version = self.page.sites_version;
        let old = self.site().cloned();
        let arrived = list.is_some();
        if let Some(list) = list.filter(|v| self.sites.as_ref() != Some(v)) {
            self.page.sites_version += 1;
            self.page.invalidate_stats(&list.sites);
            self.sites = Some(list);
        }
        let Some(view) = &self.sites else { return false };
        let sites = &view.sites;
        let kept = old
            .as_ref()
            .and_then(|old| first(sites, |s| same_site(s, old)).or_else(|| first(sites, |s| s.name.is_some() && s.name == old.name)));
        let pick = &mut self.site_pick;
        let matches = pick.target.as_ref().map(|t| indices(sites, |s| t.fits(s))).unwrap_or_default();
        let jump = !matches!(pick.target, Some(SiteTarget::Saved { .. }));
        let changed = pick.place(arrived, jump, matches, kept, |p| {
            let query = TextQuery::new(&p.query);
            indices(sites, |s| {
                p.filter.is_none_or(|manual| manual == s.name.is_none()) && names_match(&s.domains, &p.query, &query)
            })
        });
        let site = self.site().map(|s| (s.name.clone(), s.revision));
        let stale = |d: &mut SiteDetail| site != Some((Some(d.settings.name.clone()), Some(d.revision)));
        let changed = self.page.editing.detail.take_if(stale).is_some() || changed || version != self.page.sites_version;
        self.page.site_version += u64::from(changed);
        changed
    }
    pub(super) fn place_certs(&mut self, list: Option<CertView>) -> bool {
        let version = self.page.certs_version;
        let old = self.cert().cloned();
        let arrived = list.is_some();
        if let Some(list) = list.filter(|v| self.certs.as_ref() != Some(v)) {
            self.page.certs_version += 1;
            self.certs = Some(list);
        }
        let Some(view) = &self.certs else { return false };
        let certs = &view.certs;
        let kept = old
            .as_ref()
            .and_then(|old| first(certs, |c| c.binding.is_some() && c.binding == old.binding).or_else(|| first(certs, |c| c.fingerprint == old.fingerprint)));
        let renewal = self.jobs.renewal.job.as_ref().map(|j| j.name.as_str());
        let pick = &mut self.cert_pick;
        let matches = pick.target.as_ref().map(|t| indices(certs, |c| t.fits(c))).unwrap_or_default();
        let jump = matches!(pick.target, Some(CertTarget::Used { .. }));
        let changed = pick.place(arrived, jump, matches, kept, |p| {
            let query = TextQuery::new(&p.query);
            indices(certs, |c| {
                (!p.filter || visible_for_attention(c, renewal)) && names_match(&c.names, &p.query, &query)
            })
        });
        let changed = changed || version != self.page.certs_version;
        self.page.cert_version += u64::from(changed);
        self.page.site_version += u64::from(version != self.page.certs_version);
        changed
    }
    pub(super) fn show_cert(&mut self, target: CertTarget) {
        self.cert_pick.target = Some(target);
        self.place_certs(None);
    }
    pub(super) fn site_link(&self, target: SiteTarget) -> Option<SiteTarget> {
        let known = self.sites.as_ref();
        known.is_none_or(|v| v.sites.iter().filter(|s| target.fits(s)).count() == 1).then_some(target)
    }
    pub(super) fn site_log(&self) -> Option<String> {
        self.page.logs.site_log(self.site()?.access_log.as_ref()?)
    }
    fn site_cert(&self) -> Option<&CertItem> {
        let tls = self.site()?.tls.as_ref()?;
        let certs = &self.certs.as_ref()?.certs;
        certs
            .iter()
            .find(|c| c.binding.is_some() && c.binding == tls.cert || c.paths.contains(&tls.path))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn sites_pane(&self, known: u64) -> SitesPane {
        self.visible(|s| {
            let (pick, list) = (&s.site_pick, s.sites.as_ref());
            SitesPane {
                version: s.page.sites_version,
                list: list.filter(|_| s.page.sites_version != known).cloned(),
                rows: pick.rows.clone(),
                handwritten: list.map_or(0, |v| v.sites.iter().filter(|s| s.name.is_none()).count() as u32),
                manual: pick.filter,
                query: pick.query.clone(),
                selected: pick.selected,
                reveal: pick.reveal,
                detail: s.page.editing.detail.clone(),
                cert: s.site_cert().cloned(),
                log: s.site_log(),
                saved: s.saved_site.clone(),
                nginx: list.filter(|v| !v.running).and_then(|_| s.page.unit("nginx")),
            }
        })
    }
    pub fn certs_pane(&self, known: u64) -> CertsPane {
        self.visible(|s| {
            let (pick, list) = (&s.cert_pick, s.certs.as_ref());
            let query = TextQuery::new(&pick.query);
            CertsPane {
                version: s.page.certs_version,
                list: list.filter(|_| s.page.certs_version != known).cloned(),
                rows: pick.rows.clone(),
                unreadable: list.map_or_else(Vec::new, |v| indices(&v.unreadable, |c| !pick.filter && query.matches(&c.path))),
                attention: pick.filter,
                query: pick.query.clone(),
                selected: pick.selected,
                missing: pick.target.is_none() && pick.selected.is_none() && !pick.rows.is_empty(),
                reveal: pick.reveal,
            }
        })
    }
    pub fn filter_sites(&self, manual: Option<bool>, query: String) -> Arc<ManageWork> {
        self.pick_site(|s| {
            let pick = &mut s.site_pick;
            let changed = pick.filter != manual || pick.query != query;
            pick.filter = manual;
            pick.query = query;
            changed
        })
    }
    pub fn select_site(&self, site: &SiteItem) -> Arc<ManageWork> {
        self.pick_site(|s| {
            let Some(row) = s.sites.as_ref().and_then(|v| first(&v.sites, |r| same_site(r, site))) else {
                return false;
            };
            s.site_pick.target = None;
            s.site_pick.selected = Some(row);
            true
        })
    }
    /// The section change makes the client refresh, which reads the list the target waits for.
    pub fn show_site(&self, target: SiteTarget) {
        self.select_section(ManageSection::Sites);
        self.pick_site(|s| {
            s.site_pick.target = Some(target);
            true
        });
    }
    pub fn dismiss_saved_site(&self) {
        self.change(|s| {
            let changed = s.saved_site.take().is_some();
            s.page.site_version += u64::from(changed);
            changed
        })
    }
    pub fn filter_certs(&self, attention: bool, query: String) {
        self.change(|s| {
            let pick = &mut s.cert_pick;
            if pick.filter == attention && pick.query == query {
                return false;
            }
            pick.filter = attention;
            pick.query = query;
            s.place_certs(None);
            s.page.cert_version += 1;
            true
        })
    }
    pub fn select_cert(&self, cert: &CertItem) {
        self.change(|s| {
            let Some(row) = s.certs.as_ref().and_then(|v| first(&v.certs, |c| c == cert)) else {
                return false;
            };
            s.cert_pick.target = None;
            s.cert_pick.selected = Some(row);
            s.place_certs(None);
            s.page.cert_version += 1;
            true
        })
    }
    /// Opens the certificate of the selected site.
    pub fn show_site_cert(&self) {
        let Some(tls) = self.visible(|s| s.site()?.tls.clone()) else { return };
        self.select_section(ManageSection::Certs);
        self.change(|s| {
            s.show_cert(CertTarget::Used {
                binding: tls.cert,
                path: tls.path,
            });
            true
        })
    }
}

impl ManageModel {
    fn pick_site(&self, pick: impl FnOnce(&mut State) -> bool) -> Arc<ManageWork> {
        self.read(
            Scope::Site,
            |s| {
                if s.page.section != ManageSection::Sites || !pick(s) {
                    return None;
                }
                s.place_sites(None);
                s.page.site_version += 1;
                Some(true)
            },
            |m| async move { m.read_site().await },
        )
    }
    pub(super) async fn load_site(&self) {
        if let Some(m) = self.begin(Scope::Site) {
            m.read_site().await
        }
    }
    async fn read_site(&self) {
        let Some(name) = self.inspect(|s| s.site().and_then(|r| r.name.clone())).flatten() else {
            return;
        };
        let result = self.site(name.clone()).await;
        self.change(|s| {
            if s.site().and_then(|r| r.name.as_ref()) != Some(&name) {
                return false;
            }
            match result {
                Ok(detail) => {
                    s.page.editing.detail = Some(detail);
                    s.page.site_version += 1;
                    true
                }
                Err(e) => s.page.error(e),
            }
        })
    }
}
