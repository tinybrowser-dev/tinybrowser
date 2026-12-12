use std::collections::BTreeMap;

use ::extensions::{TabGroup, TabGroupColor, TabGroupQuery, TabGroupUpdate};

// https://developer.chrome.com/docs/extensions/reference/api/tabGroups — Chrome keys a group by id and lays groups out in tab-strip order within a window; a browser with no tab strip still owns that model.
#[derive(Default)]
pub(crate) struct TabGroups {
    groups: BTreeMap<i64, TabGroupRecord>,
    next: i64,
}

struct TabGroupRecord {
    collapsed: bool,
    color: TabGroupColor,
    title: Option<String>,
    window_id: i64,
    shared: bool,
    index: i64,
}

impl TabGroups {
    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-group — a group created from a tab starts with Chrome's default grey group.
    pub(crate) fn create(&mut self, window_id: i64, index: i64) -> TabGroup {
        self.next = self.next.saturating_add(1);
        let group_id = self.next;
        let record = TabGroupRecord {
            collapsed: false,
            color: TabGroupColor::Grey,
            title: None,
            window_id,
            shared: false,
            index,
        };
        let group = group(group_id, &record);
        self.groups.insert(group_id, record);
        group
    }

    pub(crate) fn remove(&mut self, group_id: i64) -> Option<TabGroup> {
        let record = self.groups.remove(&group_id)?;
        let group = group(group_id, &record);
        self.resequence(record.window_id);
        Some(group)
    }

    pub(crate) fn get(&self, group_id: i64) -> Option<TabGroup> {
        self.groups
            .get(&group_id)
            .map(|record| group(group_id, record))
    }

    pub(crate) fn query(&self, query: &TabGroupQuery) -> Vec<TabGroup> {
        let mut matched: Vec<(i64, &TabGroupRecord)> = self
            .groups
            .iter()
            .filter(|(_, record)| {
                query
                    .collapsed
                    .is_none_or(|collapsed| record.collapsed == collapsed)
                    && query.color.is_none_or(|color| record.color == color)
                    && query
                        .title
                        .as_ref()
                        .is_none_or(|title| record.title.as_deref() == Some(title.as_str()))
                    && query.shared.is_none_or(|shared| record.shared == shared)
                    && query
                        .window_id
                        .is_none_or(|window_id| record.window_id == window_id)
            })
            .map(|(id, record)| (*id, record))
            .collect();
        matched.sort_by_key(|(_, record)| (record.window_id, record.index));
        matched
            .into_iter()
            .map(|(id, record)| group(id, record))
            .collect()
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabGroups#method-update — an absent property keeps its value.
    pub(crate) fn update(&mut self, group_id: i64, update: &TabGroupUpdate) -> Option<TabGroup> {
        let record = self.groups.get_mut(&group_id)?;
        if let Some(collapsed) = update.collapsed {
            record.collapsed = collapsed;
        }
        if let Some(color) = update.color {
            record.color = color;
        }
        if let Some(title) = &update.title {
            record.title = if title.is_empty() {
                None
            } else {
                Some(title.clone())
            };
        }
        Some(group(group_id, record))
    }

    pub(crate) fn move_group(
        &mut self,
        group_id: i64,
        window_id: Option<i64>,
        index: i64,
    ) -> Option<TabGroup> {
        let old_window = self.groups.get(&group_id)?.window_id;
        let window_id = window_id.unwrap_or(old_window);
        let mut ids = self.ordered(window_id, Some(group_id));
        let position = usize::try_from(index.max(0))
            .unwrap_or(usize::MAX)
            .min(ids.len());
        ids.insert(position, group_id);
        if let Some(record) = self.groups.get_mut(&group_id) {
            record.window_id = window_id;
        }
        self.assign_indexes(&ids);
        if old_window != window_id {
            self.resequence(old_window);
        }
        self.groups
            .get(&group_id)
            .map(|record| group(group_id, record))
    }

    fn ordered(&self, window_id: i64, skip: Option<i64>) -> Vec<i64> {
        let mut ids: Vec<i64> = self
            .groups
            .iter()
            .filter(|(id, record)| record.window_id == window_id && skip != Some(**id))
            .map(|(id, _)| *id)
            .collect();
        ids.sort_by_key(|id| self.groups.get(id).map_or(i64::MAX, |record| record.index));
        ids
    }

    fn assign_indexes(&mut self, ids: &[i64]) {
        for (index, id) in ids.iter().enumerate() {
            if let Some(record) = self.groups.get_mut(id) {
                record.index = i64::try_from(index).unwrap_or(i64::MAX);
            }
        }
    }

    fn resequence(&mut self, window_id: i64) {
        let ids = self.ordered(window_id, None);
        self.assign_indexes(&ids);
    }

    #[cfg(test)]
    pub(crate) fn insert_for_test(&mut self, group_id: i64, window_id: i64, index: i64) {
        self.groups.insert(
            group_id,
            TabGroupRecord {
                collapsed: false,
                color: TabGroupColor::Grey,
                title: None,
                window_id,
                shared: false,
                index,
            },
        );
    }
}

fn group(id: i64, record: &TabGroupRecord) -> TabGroup {
    TabGroup {
        id,
        collapsed: record.collapsed,
        color: record.color,
        title: record.title.clone(),
        window_id: record.window_id,
        shared: record.shared,
    }
}

#[cfg(test)]
mod tests {
    use super::TabGroups;
    use ::extensions::{TabGroupColor, TabGroupQuery, TabGroupUpdate};

    #[test]
    fn update_keeps_absent_fields_and_moves_resequence_a_window() {
        let mut groups = TabGroups::default();
        groups.insert_for_test(1, 1, 0);
        groups.insert_for_test(2, 1, 1);
        let updated = groups
            .update(
                1,
                &TabGroupUpdate {
                    collapsed: None,
                    color: Some(TabGroupColor::Blue),
                    title: Some("work".to_owned()),
                },
            )
            .expect("group");
        assert_eq!(updated.color, TabGroupColor::Blue);
        assert_eq!(updated.title.as_deref(), Some("work"));
        let moved = groups.move_group(2, Some(1), 0).expect("group");
        assert_eq!(moved.id, 2);
        let listed = groups.query(&TabGroupQuery::default());
        assert_eq!(
            listed.iter().map(|group| group.id).collect::<Vec<_>>(),
            vec![2, 1]
        );
    }
}
