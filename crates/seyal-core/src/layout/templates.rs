//! Saved layout templates: save, load, cycle, delete and export.

use super::*;

impl Model {
    pub fn template_save(&mut self, name: &str, tab: &str) -> R<()> {
        if name.is_empty() || name.len() > 128 {
            return Err(LayoutError::Invalid(
                "template name must be 1..=128 bytes".into(),
            ));
        }
        let t = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        let mut root = t.root.clone();
        let mut ids = Vec::new();
        if let Some(r) = &root {
            r.panes(&mut ids);
        }
        fn slots(n: &mut Node, ids: &[String]) {
            match n {
                Node::Pane { pane } => {
                    if let Some(i) = ids.iter().position(|id| id == pane) {
                        *pane = format!("@{i}");
                    }
                }
                Node::Split { a, b, .. } => {
                    slots(a, ids);
                    slots(b, ids);
                }
            }
        }
        if let Some(r) = &mut root {
            slots(r, &ids);
        }
        self.templates.insert(name.into(), root);
        Ok(())
    }

    pub fn template_load(&mut self, name: &str, tab: &str) -> R<()> {
        let mut root = self
            .templates
            .get(name)
            .cloned()
            .ok_or_else(|| LayoutError::NotFound(format!("no template {name}")))?;
        let t = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        let mut target_ids = Vec::new();
        if let Some(r) = &t.root {
            r.panes(&mut target_ids);
        }
        let mut slot_ids = Vec::new();
        if let Some(r) = &root {
            r.panes(&mut slot_ids);
        }
        if target_ids.len() < slot_ids.len() {
            return Err(LayoutError::Invalid(format!(
                "template has {} slots but the tab has only {} tiled panes",
                slot_ids.len(),
                target_ids.len()
            )));
        }
        // Keep surplus panes tiled after the template slots.
        let surplus: Vec<String> = target_ids.split_off(slot_ids.len());
        fn remap(n: &mut Node, ids: &[String]) -> R<()> {
            match n {
                Node::Pane { pane } => {
                    let i = pane
                        .strip_prefix('@')
                        .and_then(|s| s.parse::<usize>().ok())
                        .ok_or_else(|| LayoutError::Invalid("invalid template pane slot".into()))?;
                    *pane = ids
                        .get(i)
                        .ok_or_else(|| {
                            LayoutError::Invalid("template pane slot is out of range".into())
                        })?
                        .clone();
                }
                Node::Split { a, b, .. } => {
                    remap(a, ids)?;
                    remap(b, ids)?;
                }
            }
            Ok(())
        }
        if let Some(r) = &mut root {
            remap(r, &target_ids)?;
        }
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        for pane in surplus {
            root = Some(Node::append(root, pane));
        }
        t.root = root;
        self.template_last.insert(tab.into(), name.into());
        // Closed tabs never come back under their id: keep no entry for them.
        let open: std::collections::HashSet<&str> = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .map(|t| t.id.as_str())
            .collect();
        self.template_last
            .retain(|tab, _| open.contains(tab.as_str()));
        Ok(())
    }

    /// Loads the next (`delta > 0`) or previous template, by name, into a tab. Returns its name.
    pub fn template_cycle(&mut self, tab: &str, delta: isize) -> R<String> {
        let names: Vec<String> = self.templates.keys().cloned().collect();
        if names.is_empty() {
            return Err(LayoutError::NotFound("no templates are saved".into()));
        }
        let at = self
            .template_last
            .get(tab)
            .and_then(|n| names.iter().position(|x| x == n));
        let n = names.len() as isize;
        let start = match (at, delta.signum()) {
            (Some(i), d) => i as isize + d,
            (None, d) if d < 0 => n - 1,
            (None, _) => 0,
        };
        // A template that cannot fit this tab is skipped; if none fits, say so.
        for k in 0..n {
            let i = (start + k * delta.signum()).rem_euclid(n) as usize;
            if self.template_load(&names[i], tab).is_ok() {
                return Ok(names[i].clone());
            }
        }
        Err(LayoutError::Invalid(
            "no saved template fits the panes of this tab".into(),
        ))
    }

    pub fn template_delete(&mut self, name: &str) -> R<()> {
        self.templates
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| LayoutError::NotFound(format!("no template {name}")))
    }

    pub fn template_export(&self, name: &str) -> R<serde_json::Value> {
        self.templates
            .get(name)
            .map(|root| serde_json::json!({"name":name,"root":root}))
            .ok_or_else(|| LayoutError::NotFound(format!("no template {name}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #390: the template last loaded is remembered per tab, only while the tab exists.
    #[test]
    fn closed_tabs_leave_no_last_template() {
        let mut m = Model::default();
        let ws = m.create_workspace("w").unwrap();
        let (keep, _) = m.create_tab(&ws, "keep", "s1").unwrap();
        m.template_save("t", &keep).unwrap();
        m.template_load("t", &keep).unwrap();
        for _ in 0..50 {
            let (tab, _) = m.create_tab(&ws, "gone", "s2").unwrap();
            m.template_load("t", &tab).unwrap();
            m.close_tab(&tab).unwrap();
        }
        assert!(m.template_last.len() <= 2, "{:?}", m.template_last);
        assert_eq!(m.template_last.get(&keep).map(String::as_str), Some("t"));
    }
}
