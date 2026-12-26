use crate::app::{AppError, Core, app_error};
use crate::i18n::Text;
use crate::settings::{SortState, TableState, Written};

pub(crate) struct Columns<C: 'static, K>(pub &'static [C], pub fn(&C) -> (&'static str, Option<K>));

impl<C, K> Columns<C, K> {
    fn key(&self, column: &str) -> Option<K> {
        self.0.iter().map(self.1).find(|(id, _)| *id == column)?.1
    }

    pub fn saved(&self, table: Option<&TableState>) -> Option<(SortState, K)> {
        let sort = table?.sort.as_ref()?;
        Some((sort.clone(), self.key(&sort.column)?))
    }

    pub fn requested(&self, column: String, ascending: bool) -> Result<(SortState, K), AppError> {
        let key = self.key(&column).ok_or_else(|| app_error(&Text::new("hosts-column-not-sortable")))?;
        Ok((SortState { column, ascending }, key))
    }

    pub fn set(&self, core: &Core, table: &str, column: Option<String>, ascending: bool, default: Option<(&str, bool)>) -> Result<(bool, Written), AppError> {
        let sort = column.map(|id| self.requested(id, ascending).map(|(sort, _)| sort)).transpose()?;
        let mut changed = false;
        let written = core.settings.edit_table(table, |state| {
            let old = state.sort.as_ref().filter(|sort| self.key(&sort.column).is_some());
            changed = old.map(|s| (s.column.as_str(), s.ascending)).or(default) != sort.as_ref().map(|s| (s.column.as_str(), s.ascending)).or(default);
            state.sort = sort;
        })?;
        Ok((changed, written))
    }
}
